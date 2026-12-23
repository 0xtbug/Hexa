//! The 0.8 calls at the sandbox's edge: permissions and what is refused
//! before the host hears of it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hexa_plugin_runtime::{
    Effect, Engine, HostCtx, HostEdit, Instance, MenuPick, MenuPlace, NetworkRules, Permission,
    SessionInfo, SessionKind, SocketData, Widget, load_component, menu_picked_event, message_event,
    socket_closed_event, socket_opened_event,
};

/// The `events` fixture with SSH session 5 and local session 6.
fn plugin(granted: &[Permission]) -> (Instance, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::shared().unwrap();
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/events.wasm");
    let (component, _) = load_component(engine, &wasm, &dir.path().join("cache")).unwrap();
    let ctx = HostCtx {
        plugin_id: "test".into(),
        granted: granted.iter().copied().collect::<BTreeSet<_>>(),
        kv: Some(BTreeMap::new()),
        log_path: dir.path().join("plugin-test.log"),
        local: None,
        network: NetworkRules {
            hosts: vec!["api.example.com".into()],
            ask: false,
        },
        programs: Vec::new(),
        files_dir: None,
        plugin_dir: None,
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

/// What the click made: the call's own result, and its other effects.
fn click(plugin: &mut Instance, widget: &str) -> (String, Vec<Effect>) {
    let event = hexa_plugin_runtime::Event::Click(widget.into());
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

#[test]
fn each_call_needs_its_permission() {
    let (mut plugin, _dir) = plugin(&[]);
    for (widget, permission) in [
        ("tab:set:main", "ui"),
        ("menu:host:1", "ui"),
        ("session:open:3", "sessions.control"),
        ("session:close:5", "sessions.control"),
        ("host:create:0:10.0.0.1", "hosts.edit"),
        ("host:update:3:10.0.0.1", "hosts.edit"),
        ("host:remove:3", "hosts.edit"),
        ("highlight:1:x", "terminal.highlight"),
        ("socket:connect:wss://api.example.com/", "network"),
        ("message:*:hi:there", "messages"),
        ("message:dev.other:hi:there", "messages"),
    ] {
        let (said, effects) = click(&mut plugin, widget);
        let want = format!("permission '{permission}' not granted");
        assert!(said.contains(&want), "{widget}: {said}");
        assert!(effects.is_empty(), "{widget}: {effects:?}");
    }
}

#[test]
fn tabs_open_once_set() {
    let (mut plugin, _dir) = plugin(&[Permission::Ui]);
    assert!(click(&mut plugin, "tab:open:main").0.contains("no tab"));
    assert!(click(&mut plugin, "tab:set:Bad Id").0.contains("Err"));
    for id in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        let (said, effects) = click(&mut plugin, &format!("tab:set:{id}"));
        assert!(said.contains("Ok"), "{said}");
        assert!(matches!(&effects[..], [Effect::Tab(tab, Some(_))] if tab == id));
    }
    assert!(click(&mut plugin, "tab:set:i").0.contains("at most 8"));
    let (_, effects) = click(&mut plugin, "tab:open:b");
    assert_eq!(effects, [Effect::OpenTab("b".into())]);
    let (_, effects) = click(&mut plugin, "tab:clear:b");
    assert_eq!(effects, [Effect::Tab("b".into(), None)]);
    assert!(click(&mut plugin, "tab:set:i").0.contains("Ok"));
}

#[test]
fn menus_and_widgets_reach_the_host() {
    let (mut plugin, _dir) = plugin(&[Permission::Ui]);
    let (_, effects) = click(&mut plugin, "menu:host:2");
    let [Effect::Menu(items)] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].place, MenuPlace::Host);
    assert!(click(&mut plugin, "menu:toolbar:3").0.contains("at most 2"));
    plugin
        .call_event(menu_picked_event(MenuPick {
            id: "item-1".into(),
            place: MenuPlace::Terminal,
            host: Some(3),
            session: Some(5),
            files: Vec::new(),
        }))
        .unwrap();
    let heard = plugin.take_effects();
    assert!(
        matches!(&heard[..], [Effect::Notify(_, text)]
            if text.contains("item-1") && text.contains("Terminal") && text.contains("Some(5)")),
        "{heard:?}"
    );

    let (_, effects) = click(&mut plugin, "widgets");
    let [Effect::Panel(_, Some(panel))] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(panel.widgets.len(), 5);
    assert!(
        matches!(&panel.widgets[1], Widget::Table { rows, .. } if rows[0].cells == ["1", ""]),
        "{panel:?}"
    );
    assert!(matches!(&panel.widgets[2], Widget::Select { selected: Some(s), .. } if s == "y"));
}

#[test]
fn sessions_and_hosts_are_checked() {
    let (mut plugin, _dir) = plugin(&[Permission::SessionsControl, Permission::HostsEdit]);
    let (_, effects) = click(&mut plugin, "session:open:3");
    assert!(matches!(
        &effects[..],
        [Effect::OpenSession { host: 3, .. }]
    ));
    let (_, effects) = click(&mut plugin, "session:close:5");
    assert!(matches!(
        &effects[..],
        [Effect::CloseSession { session: 5, .. }]
    ));
    assert!(
        click(&mut plugin, "session:close:99")
            .0
            .contains("no open session")
    );
    assert!(
        click(&mut plugin, "host:create:0")
            .0
            .contains("needs an address")
    );
    assert!(
        click(&mut plugin, "host:update:3")
            .0
            .contains("nothing to change")
    );
    let (_, effects) = click(&mut plugin, "host:update:3:10.0.0.9");
    assert!(
        matches!(&effects[..], [Effect::EditHost { edit: HostEdit::Update(3, change), .. }]
            if change.address.as_deref() == Some("10.0.0.9") && change.label.is_none()),
        "{effects:?}"
    );
}

#[test]
fn highlights_are_compiled_and_limited() {
    let (mut plugin, _dir) = plugin(&[Permission::TerminalHighlight]);
    let (_, effects) = click(&mut plugin, r"highlight:2:\bERROR\b");
    assert!(matches!(&effects[..], [Effect::Highlights(rules)] if rules.len() == 2));
    assert!(
        click(&mut plugin, "highlight:33:x")
            .0
            .contains("at most 32")
    );
    assert!(click(&mut plugin, "highlight:1:(").0.contains("Err"));
    let (_, effects) = click(&mut plugin, "highlight:0:x");
    assert_eq!(effects, [Effect::Highlights(Vec::new())]);
}

#[test]
fn sockets_are_limited_and_forgotten_once_closed() {
    let (mut plugin, _dir) = plugin(&[Permission::Network]);
    let connect = "socket:connect:wss://api.example.com/feed";
    assert!(
        click(&mut plugin, "socket:connect:wss://evil.org/")
            .0
            .contains("Err")
    );
    assert!(
        click(&mut plugin, "socket:connect:tcp://api.example.com:80")
            .0
            .contains("network-ask")
    );
    let mut ids = Vec::new();
    for _ in 0..4 {
        let (_, effects) = click(&mut plugin, connect);
        let [Effect::SocketConnect { socket, .. }] = &effects[..] else {
            panic!("{effects:?}");
        };
        ids.push(*socket);
    }
    assert!(click(&mut plugin, connect).0.contains("at most 4"));
    let (_, effects) = click(&mut plugin, &format!("socket:text:{}:hi", ids[0]));
    assert_eq!(
        effects,
        [Effect::SocketSend {
            socket: ids[0],
            data: SocketData::Text("hi".into())
        }]
    );
    assert!(
        click(&mut plugin, &format!("socket:big:{}", ids[0]))
            .0
            .contains("1 MB")
    );

    // Failing to open, being closed and closing each free a place.
    plugin
        .call_event(socket_opened_event(ids[1], Err("refused".into())))
        .unwrap();
    plugin
        .call_event(socket_closed_event(ids[2], None))
        .unwrap();
    plugin.take_effects();
    for id in [ids[1], ids[2]] {
        let (said, _) = click(&mut plugin, &format!("socket:text:{id}:hi"));
        assert!(said.contains("isn't open"), "{said}");
    }
    let (_, effects) = click(&mut plugin, &format!("socket:close:{}", ids[0]));
    assert_eq!(effects, [Effect::SocketClose { socket: ids[0] }]);
    for _ in 0..3 {
        assert!(click(&mut plugin, connect).0.contains("Ok"));
    }
    assert!(click(&mut plugin, connect).0.contains("at most 4"));
}

#[test]
fn messages_have_a_size_and_a_sender() {
    let (mut plugin, _dir) = plugin(&[Permission::Messages]);
    let (_, effects) = click(&mut plugin, "message:dev.other:hi:there");
    assert_eq!(
        effects,
        [Effect::Message {
            to: Some("dev.other".into()),
            topic: "hi".into(),
            data: b"there".to_vec()
        }]
    );
    let (_, effects) = click(&mut plugin, "message:*:hi:there");
    assert!(matches!(&effects[..], [Effect::Message { to: None, .. }]));
    assert!(click(&mut plugin, "message:*:hi:BIG").0.contains("64 KB"));
    assert!(click(&mut plugin, "message:*::x").0.contains("topics"));
    plugin
        .call_event(message_event("dev.me".into(), "t".into(), b"x".to_vec()))
        .unwrap();
    let heard = plugin.take_effects();
    assert!(matches!(&heard[..], [Effect::Notify(_, text)] if text.contains("dev.me")));
}
