//! The harness's fakes for the 0.8 calls, against the `events` fixture.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::path::PathBuf;
use std::time::Duration;

use hexa_plugin_test::{Harness, MenuPlace, SavedHostInfo, SocketData, ssh};

fn events() -> (Harness, u64) {
    let wasm =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/tests/fixtures/events.wasm");
    let mut h = Harness::load(wasm).unwrap();
    let web = ssh("web-1");
    let id = web.id;
    h.session_active(web);
    h.saved_hosts(vec![SavedHostInfo {
        id: 3,
        label: "web".into(),
        address: "10.0.0.1".into(),
        port: 22,
        username: Some("root".into()),
        group: None,
        tags: Vec::new(),
    }]);
    (h, id)
}

/// Clicks and lets the answer arrive; the newest notification is the event.
fn ask(h: &mut Harness, widget: &str) -> String {
    h.click(widget);
    h.advance(Duration::ZERO);
    h.notifications().last().unwrap().1.clone()
}

#[test]
fn tabs_menus_and_widgets() {
    let (mut h, web) = events();
    h.click("tab:set:board");
    assert_eq!(h.tab("board").unwrap().title, "Tab");
    assert!(h.open_tabs().is_empty());
    h.click("tab:open:board");
    assert_eq!(h.open_tabs(), ["board"]);
    h.close_tab("board");
    assert!(h.notifications().last().unwrap().1.contains("TabClosed"));
    h.click("tab:clear:board");
    assert!(h.tab("board").is_none());

    h.click("menu:terminal:2");
    assert_eq!(h.menu().len(), 2);
    h.pick_menu("item-1", MenuPlace::Terminal, None, Some(web));
    let said = h.notifications().last().unwrap().1.clone();
    assert!(said.contains("item-1"), "{said}");
    let before = h.notifications().len();
    h.pick_menu("item-1", MenuPlace::Host, Some(3), None);
    assert_eq!(h.notifications().len(), before, "no such item there");

    h.click("widgets");
    let json = h.panel_json();
    for kind in ["markdown", "table", "select", "password", "text_area"] {
        assert!(json.contains(&format!("\"{kind}\"")), "{kind}: {json}");
    }
    h.click("highlight:1:ERROR");
    assert_eq!(h.highlights()[0].regex.as_str(), "ERROR");
}

#[test]
fn sessions_and_hosts() {
    let (mut h, web) = events();
    assert!(ask(&mut h, "session:open:3").contains("Ok("));
    let opened = h.open_sessions().last().unwrap().clone();
    assert_eq!(opened.label, "web");
    assert!(ask(&mut h, "session:open:9").contains("no saved host"));
    h.approve_hosts(false);
    let close = format!("session:close:{}", opened.id);
    assert!(ask(&mut h, &close).contains("Ok(())"), "its own");
    assert!(ask(&mut h, &format!("session:close:{web}")).contains("denied"));
    assert!(ask(&mut h, "host:update:3:10.0.0.2").contains("denied"));
    h.approve_hosts(true);
    assert!(ask(&mut h, "host:update:3:10.0.0.2").contains("Ok(3)"));
    assert_eq!(h.hosts()[0].address, "10.0.0.2");
    assert_eq!(h.hosts()[0].username.as_deref(), Some("root"));
    assert!(ask(&mut h, "host:create:0:10.0.0.5").contains("Ok(4)"));
    assert_eq!(h.hosts()[1].group.as_deref(), Some("Plugin group"));
    assert!(ask(&mut h, "host:remove:3").contains("Ok(3)"));
    assert_eq!(h.hosts().len(), 1);
}

#[test]
fn messages_go_both_ways() {
    let (mut h, _) = events();
    h.click("message:dev.other:hi:there");
    assert_eq!(
        h.messages(),
        [(
            Some("dev.other".to_string()),
            "hi".to_string(),
            b"there".to_vec()
        )]
    );
    h.receive_message("dev.other", "re", b"ok");
    let said = h.notifications().last().unwrap().1.clone();
    assert!(said.contains("dev.other") && said.contains("re"), "{said}");
}

#[test]
fn sockets_open_talk_and_close() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/tests/fixtures/events.wasm");
    std::fs::copy(fixture, dir.path().join("plugin.wasm")).unwrap();
    std::fs::write(
        dir.path().join("plugin.toml"),
        "id = \"dev.test.s\"\nname = \"S\"\nversion = \"1.0.0\"\napi = \"0.9\"\n\
         network = [\"api.example.com\"]\n\n[permissions]\nnetwork = true\n",
    )
    .unwrap();
    let mut h = Harness::load(dir.path().join("plugin.wasm")).unwrap();
    let connect = "socket:connect:wss://api.example.com/feed";
    assert!(ask(&mut h, connect).contains("no fake server"));
    h.on_socket("wss://api.example.com/");
    assert!(ask(&mut h, connect).contains("Ok(())"));
    let (id, url) = h.sockets()[0].clone();
    assert_eq!(url, "wss://api.example.com/feed");
    h.click(&format!("socket:text:{id}:hello"));
    assert_eq!(h.socket_sent(id), [SocketData::Text("hello".into())]);
    h.socket_receive(id, SocketData::Text("welcome".into()));
    assert!(h.notifications().last().unwrap().1.contains("welcome"));
    h.socket_close(id, Some("reset"));
    assert!(h.notifications().last().unwrap().1.contains("reset"));
    assert!(ask(&mut h, &format!("socket:text:{id}:x")).contains("isn't open"));
}
