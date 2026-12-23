//! The 0.9 calls at the sandbox's edge: permissions and what is refused
//! before the host hears of it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use hexa_plugin_runtime::{
    Effect, Engine, Event, FilePick, HostCtx, Instance, Layout, Line, LineAnswer, Manifest,
    MenuPick, MenuPlace, Permission, SessionInfo, SessionKind, TerminalSource, Widget, WidgetColor,
    line_entered_event, load_component, menu_picked_event, program_exited_event,
    terminal_opened_event,
};

/// The `events` fixture with SSH session 5 and local session 6, allowed to
/// run `git`.
fn plugin(granted: &[Permission]) -> (Instance, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("plugin/assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("server.svg"), "<svg/>").unwrap();
    let engine = Engine::shared().unwrap();
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/events.wasm");
    let (component, _) = load_component(engine, &wasm, &dir.path().join("cache")).unwrap();
    let ctx = HostCtx {
        plugin_id: "test".into(),
        granted: granted.iter().copied().collect::<BTreeSet<_>>(),
        kv: None,
        log_path: dir.path().join("plugin-test.log"),
        local: None,
        network: Default::default(),
        programs: vec!["git".into()],
        files_dir: Some(dir.path().join("files")),
        plugin_dir: Some(dir.path().join("plugin")),
    };
    let mut instance = Instance::new(engine, &component, ctx).unwrap();
    let session = |id, kind| SessionInfo {
        id,
        kind,
        host_id: Some(3),
        label: "web".into(),
        connected: true,
    };
    instance.set_sessions(
        Some(5),
        vec![session(5, SessionKind::Ssh), session(6, SessionKind::Local)],
    );
    (instance, dir)
}

/// What the event made: the call's own result, and its other effects.
fn give(plugin: &mut Instance, event: Event) -> (String, Vec<Effect>) {
    plugin.call_event(event).unwrap();
    let mut said = String::new();
    let mut rest = Vec::new();
    for effect in plugin.take_effects() {
        match effect {
            Effect::Notify(_, text) if text.starts_with("Event::") => {}
            Effect::Notify(_, text) => said = text,
            other => rest.push(other),
        }
    }
    (said, rest)
}

fn click(plugin: &mut Instance, widget: &str) -> (String, Vec<Effect>) {
    give(plugin, Event::Click(widget.into()))
}

#[test]
fn each_call_needs_its_permission() {
    let (mut plugin, _dir) = plugin(&[]);
    for (widget, permission) in [
        ("line:watch:5", "terminal.intercept"),
        ("line:send:1", "terminal.intercept"),
        ("line:suggest:5:x", "terminal.intercept"),
        ("clip:read", "clipboard.read"),
        ("clip:write:x", "clipboard.write"),
        ("run:git:status", "programs"),
        ("start:git:status", "programs"),
        ("program:write:1:x", "programs"),
        ("term:plugin", "terminals"),
        ("term:write:1:x", "terminals"),
        ("look:101010:eeeeee", "appearance"),
        ("icon:server:assets/server.svg", "appearance"),
        ("page:hide", "pages"),
        ("folder", "files"),
    ] {
        let (said, effects) = click(&mut plugin, widget);
        let want = format!("permission '{permission}' not granted");
        assert!(said.contains(&want), "{widget}: {said}");
        assert!(effects.is_empty(), "{widget}: {effects:?}");
    }
    assert!(click(&mut plugin, "reload").1.is_empty());
}

#[test]
fn a_line_is_answered_once() {
    let (mut plugin, _dir) = plugin(&[Permission::TerminalIntercept]);
    let (_, effects) = click(&mut plugin, "line:watch:5");
    assert!(matches!(
        effects[..],
        [Effect::Intercept { session: 5, .. }]
    ));
    assert!(
        click(&mut plugin, "line:watch:9")
            .0
            .contains("no open session")
    );
    assert!(
        click(&mut plugin, "line:send:4")
            .0
            .contains("already answered")
    );

    // The fixture's own answer to the event is to wait.
    let line = Line {
        session: 5,
        text: "$ ls".into(),
        input: Some("ls".into()),
    };
    let (_, effects) = give(&mut plugin, line_entered_event(4, line));
    assert_eq!(
        effects,
        [Effect::AnswerLine {
            id: 4,
            answer: LineAnswer::Hold
        }]
    );
    // A replacement can't press keys.
    assert!(
        click(&mut plugin, "line:replace:4:a\\nb")
            .0
            .contains("one line")
    );
    let (_, effects) = click(&mut plugin, "line:replace:4:ls -l");
    assert_eq!(
        effects,
        [Effect::AnswerLine {
            id: 4,
            answer: LineAnswer::Replace("ls -l".into())
        }]
    );
    assert!(
        click(&mut plugin, "line:drop:4")
            .0
            .contains("already answered")
    );
}

#[test]
fn programs_come_from_the_list_and_have_a_limit() {
    let (mut plugin, _dir) = plugin(&[Permission::Programs]);
    assert!(click(&mut plugin, "run:rm:-rf").0.contains("programs list"));
    let (_, effects) = click(&mut plugin, "start:git:status,-s");
    let [Effect::StartProgram { id, command }] = &effects[..] else {
        panic!("{effects:?}");
    };
    let first = *id;
    assert_eq!(command.args, ["status", "-s"]);
    assert_eq!(command.env, [("HEXA_TEST".into(), "from plugin".into())]);
    for _ in 0..7 {
        click(&mut plugin, "run:git:status");
    }
    assert!(click(&mut plugin, "run:git:status").0.contains("at most 8"));
    // One that ended makes room, and can't be written to.
    give(&mut plugin, program_exited_event(first, Ok(Some(0))));
    let write = format!("program:write:{first}:x");
    assert!(click(&mut plugin, &write).0.contains("isn't running"));
    assert!(click(&mut plugin, "run:git:status").0.contains("Ok("));
}

#[test]
fn only_the_plugins_own_terminals_take_output() {
    let (mut plugin, _dir) = plugin(&[Permission::Terminals]);
    assert!(click(&mut plugin, "term:plugin:BAD").0.contains("one line"));
    // The other sources need the permission for what they run.
    assert!(
        click(&mut plugin, "term:local:git")
            .0
            .contains("'programs'")
    );
    assert!(
        click(&mut plugin, "term:remote:5:top")
            .0
            .contains("'remote.exec'")
    );
    let (_, effects) = click(&mut plugin, "term:plugin");
    let [
        Effect::OpenTerminal {
            request, source, ..
        },
    ] = &effects[..]
    else {
        panic!("{effects:?}");
    };
    assert_eq!(*source, TerminalSource::Plugin);
    assert!(
        click(&mut plugin, "term:write:40:hi")
            .0
            .contains("not an open terminal")
    );
    give(&mut plugin, terminal_opened_event(*request, Ok(40)));
    let (_, effects) = click(&mut plugin, "term:write:40:hi");
    assert!(matches!(
        effects[..],
        [Effect::TerminalWrite { session: 40, .. }]
    ));
    give(&mut plugin, Event::TerminalClosed(40));
    assert!(
        click(&mut plugin, "term:write:40:hi")
            .0
            .contains("not an open terminal")
    );
}

#[test]
fn a_program_in_a_terminal_is_not_written_to_as_output() {
    let (mut plugin, _dir) = plugin(&[Permission::Terminals, Permission::Programs]);
    let (_, effects) = click(&mut plugin, "term:local:git:log");
    let [Effect::OpenTerminal { request, .. }] = &effects[..] else {
        panic!("{effects:?}");
    };
    give(&mut plugin, terminal_opened_event(*request, Ok(41)));
    assert!(
        click(&mut plugin, "term:write:41:hi")
            .0
            .contains("not an open terminal")
    );
}

#[test]
fn looks_icons_and_pages_are_checked() {
    let (mut plugin, _dir) = plugin(&[Permission::Appearance, Permission::Pages, Permission::Ui]);
    let (_, effects) = click(&mut plugin, "look:101010:eeeeee");
    let [Effect::Look(Some(look))] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(look.dark.unwrap().background, Some(0x101010));
    assert!(
        click(&mut plugin, "look:101010:202020")
            .0
            .contains("too hard to read")
    );
    assert_eq!(click(&mut plugin, "look:off").1, [Effect::Look(None)]);

    let (_, effects) = click(&mut plugin, "icon:server:assets/server.svg");
    assert!(matches!(&effects[..], [Effect::Icons(icons)] if icons.len() == 1));
    assert!(
        click(&mut plugin, "icon:server:../x.svg")
            .0
            .contains("assets/")
    );

    // A page shows a tab that is there.
    assert!(
        click(&mut plugin, "page:replace:notes")
            .0
            .contains("no tab")
    );
    click(&mut plugin, "tab:set:notes");
    let (_, effects) = click(&mut plugin, "page:replace:notes");
    assert!(matches!(&effects[..], [Effect::Pages(p)] if p.changes.len() == 1));
    let (_, effects) = click(&mut plugin, "page:new:notes");
    assert!(matches!(&effects[..], [Effect::Pages(p)] if p.new_pages.len() == 1));
}

#[test]
fn groups_become_a_tree() {
    let (mut plugin, _dir) = plugin(&[Permission::Ui]);
    let (_, effects) = click(&mut plugin, "layout:2");
    let [Effect::Panel(_, Some(panel))] = &effects[..] else {
        panic!("{effects:?}");
    };
    let [Widget::Group(outer, inside)] = &panel.widgets[..] else {
        panic!("{panel:?}");
    };
    assert_eq!(outer.layout, Layout::Row);
    let [Widget::Group(_, inside)] = &inside[..] else {
        panic!("{inside:?}");
    };
    assert!(matches!(
        inside[..],
        [Widget::Label {
            color: WidgetColor::Danger,
            ..
        }]
    ));
    assert!(click(&mut plugin, "layout:1:open").0.contains("group-end"));
    assert!(click(&mut plugin, "layout:7").0.contains("deep"));
}

#[test]
fn clipboard_folder_and_picked_files_pass() {
    let (mut plugin, dir) = plugin(&[
        Permission::ClipboardRead,
        Permission::ClipboardWrite,
        Permission::Files,
        Permission::Ui,
    ]);
    assert_eq!(
        click(&mut plugin, "clip:write:hello").1,
        [Effect::ClipboardWrite("hello".into())]
    );
    assert!(click(&mut plugin, "clip:write:BIG").0.contains("1 MB"));
    assert!(matches!(
        click(&mut plugin, "clip:read").1[..],
        [Effect::ClipboardRead { .. }]
    ));
    let (said, _) = click(&mut plugin, "folder");
    assert!(
        said.contains("files") && dir.path().join("files").is_dir(),
        "{said}"
    );
    assert_eq!(click(&mut plugin, "reload").1, [Effect::ReloadFiles]);

    let pick = MenuPick {
        id: "item-1".into(),
        place: MenuPlace::Sftp,
        host: Some(3),
        session: None,
        files: vec![FilePick {
            path: "/etc/hosts".into(),
            is_folder: false,
            on_this_pc: false,
        }],
    };
    plugin.call_event(menu_picked_event(pick)).unwrap();
    let heard = plugin.take_effects();
    assert!(
        heard
            .iter()
            .any(|e| matches!(e, Effect::Notify(_, t) if t.contains("/etc/hosts"))),
        "{heard:?}"
    );
}

#[test]
fn the_programs_list_goes_with_its_permission() {
    let manifest = |list: &str, on: bool| {
        Manifest::parse(&format!(
            "id = \"a\"\nname = \"A\"\nversion = \"1.0.0\"\napi = \"0.9\"\nprograms = [{list}]\n[permissions]\nprograms = {on}\n"
        ))
    };
    assert_eq!(manifest("\"git\"", true).unwrap().programs, ["git"]);
    assert!(manifest("", true).is_err());
    assert!(manifest("\"git\"", false).is_err());
    assert!(manifest("\"C:/git.exe\"", true).is_err());
}
