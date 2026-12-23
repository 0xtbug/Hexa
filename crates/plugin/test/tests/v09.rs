//! The harness's fakes for the 0.9 calls, against the `events` fixture.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::path::PathBuf;
use std::time::Duration;

use hexa_plugin_test::{
    FilePick, Harness, LineAnswer, MenuPlace, Page, SessionKind, TerminalSource, ssh,
};

/// The fixture as a plugin that may run `git`; keep the folder.
fn events() -> (Harness, u64, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/tests/fixtures/events.wasm");
    std::fs::copy(fixture, dir.path().join("plugin.wasm")).unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/mine.svg"), "<svg/>").unwrap();
    std::fs::write(
        dir.path().join("plugin.toml"),
        "id = \"dev.test.c\"\nname = \"C\"\nversion = \"1.0.0\"\napi = \"0.9\"\n\
         programs = [\"git\"]\n\n[permissions]\nui = true\nsessions = true\n\
         \"terminal.intercept\" = true\nprograms = true\nterminals = true\n\
         \"clipboard.read\" = true\n\"clipboard.write\" = true\nappearance = true\n\
         pages = true\n\"remote.exec\" = true\n",
    )
    .unwrap();
    let mut h = Harness::load(dir.path().join("plugin.wasm")).unwrap();
    let web = ssh("web-1");
    let id = web.id;
    h.session_active(web);
    (h, id, dir)
}

fn last(h: &Harness) -> String {
    h.notifications().last().unwrap().1.clone()
}

/// Clicks and lets the answer arrive; the newest notification is the event.
fn ask(h: &mut Harness, widget: &str) -> String {
    h.click(widget);
    h.advance(Duration::ZERO);
    last(h)
}

#[test]
fn lines_are_looked_at_and_completed() {
    let (mut h, web, _dir) = events();
    assert_eq!(h.enter_line(web, "ls"), None);
    assert!(ask(&mut h, &format!("line:watch:{web}")).contains("Ok(())"));
    assert_eq!(h.enter_line(web, "rm -rf /"), Some(LineAnswer::Hold));
    assert!(last(&h).contains("rm -rf /"));
    h.click("line:replace:1:ls");
    assert_eq!(h.line_answer(), Some(LineAnswer::Replace("ls".into())));
    h.click(&format!("line:suggest:{web}: -la"));
    assert_eq!(h.suggestion(web).as_deref(), Some(" -la"));
    h.type_line(web, "ls -");
    assert!(last(&h).contains("LineChanged"));
    assert_eq!(h.suggestion(web), None);
    h.click(&format!("line:stop:{web}"));
    assert_eq!(h.enter_line(web, "ls"), None);
    h.approve_hosts(false);
    assert!(ask(&mut h, &format!("line:watch:{web}")).contains("denied"));
}

#[test]
fn programs_run_and_talk() {
    let (mut h, _, _dir) = events();
    assert!(ask(&mut h, "run:git:status").contains("on_program"));
    h.on_program("git status", "A");
    assert!(ask(&mut h, "run:git:status,-s").contains("65"));
    assert_eq!(h.programs().len(), 2);
    h.click("start:git:log");
    let (id, line) = h.running_programs()[0].clone();
    assert_eq!(line, "git log");
    h.click(&format!("program:write:{id}:hi"));
    assert_eq!(h.program_input(id), b"hi");
    h.program_prints(id, "B");
    assert!(last(&h).contains("66"));
    h.program_exits(id, 2);
    assert!(last(&h).contains("ProgramExited") && last(&h).contains("Some(2)"));
    h.click("start:git:log");
    let id = h.running_programs()[0].0;
    assert!(ask(&mut h, &format!("program:stop:{id}")).contains("Ok(None)"));
    assert!(h.running_programs().is_empty());
    h.approve_hosts(false);
    assert!(ask(&mut h, "run:git:status").contains("denied"));
}

#[test]
fn terminals_open_and_close() {
    let (mut h, web, _dir) = events();
    ask(&mut h, "term:plugin");
    let (id, source) = h.terminals()[0].clone();
    assert_eq!(source, TerminalSource::Plugin);
    assert_eq!(h.open_sessions()[1].kind, SessionKind::Plugin);
    h.click(&format!("term:write:{id}:hello"));
    assert_eq!(h.terminal_text(id), "hello");
    h.type_into_terminal(id, "x");
    assert!(last(&h).contains("TerminalInput") && last(&h).contains("120"));
    h.resize_terminal(id, 80, 24);
    assert!(last(&h).contains("TerminalResized"));
    h.click(&format!("term:finish:{id}:bye"));
    assert!(h.terminal_finished(id));
    h.close_terminal(id);
    assert!(last(&h).contains("TerminalClosed"));
    assert_eq!(h.open_sessions().len(), 1);

    assert!(ask(&mut h, &format!("term:remote:{web}:sh")).contains("Ok("));
    let (id, _) = h.terminals()[0];
    h.click(&format!("session:close:{id}"));
    h.advance(Duration::ZERO);
    assert!(h.terminals().is_empty());
}

#[test]
fn clipboard_look_pages_and_files() {
    let (mut h, _, _dir) = events();
    assert!(ask(&mut h, "clip:read").contains("no text"));
    h.click("clip:write:mine");
    assert_eq!(h.clipboard().as_deref(), Some("mine"));
    h.copy("yours");
    assert!(last(&h).contains("Copied"));
    assert!(ask(&mut h, "clip:read").contains("yours"));

    h.click("look:101820:f0f0f0");
    let look = h.look().unwrap();
    assert_eq!(look.dark.unwrap().background, Some(0x101820));
    h.click("look:off");
    assert!(h.look().is_none());
    h.click("icon:server:assets/mine.svg");
    assert!(h.icons()["server"].ends_with("mine.svg"));
    h.click("page:hide");
    assert_eq!(h.pages().changes[0].page, Page::Snippets);

    h.click("layout:2");
    let json = h.panel_json();
    assert!(json.contains("\"group\"") && json.contains("red"), "{json}");

    h.click("menu:sftp:1");
    let file = FilePick {
        path: "/srv/a.log".into(),
        is_folder: false,
        on_this_pc: false,
    };
    h.pick_file_menu("item-0", Some(3), vec![file]);
    assert!(last(&h).contains("/srv/a.log"));
    assert_eq!(h.menu()[0].place, MenuPlace::Sftp);
    h.click("reload");
    assert_eq!(h.file_reloads(), 1);
}
