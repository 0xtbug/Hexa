//! The harness's fakes for the 0.7 calls, against the `events` fixture.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::path::PathBuf;
use std::time::Duration;

use hexa_plugin_test::{ForwardState, Harness, SnippetInfo, ThemeColors, ssh};

/// The `events` fixture without a manifest: every permission, one session.
fn events() -> (Harness, u64) {
    let wasm =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/tests/fixtures/events.wasm");
    let mut h = Harness::load(wasm).unwrap();
    let web = ssh("web-1");
    let id = web.id;
    h.session_active(web);
    (h, id)
}

/// Clicks and lets the answer arrive; the newest notification is the event.
fn ask(h: &mut Harness, widget: &str) -> String {
    h.click(widget);
    h.advance(Duration::ZERO);
    h.notifications().last().unwrap().1.clone()
}

#[test]
fn files_on_a_server() {
    let (mut h, web) = events();
    h.remote_file(web, "/etc/motd", b"hi");
    assert!(ask(&mut h, &format!("sftp:list:{web}:/etc")).contains("motd"));
    assert!(ask(&mut h, &format!("sftp:stat:{web}:/etc/motd")).contains("size: 2"));
    assert!(ask(&mut h, &format!("sftp:read:{web}:/etc/motd")).contains("[104, 105]"));
    assert!(ask(&mut h, &format!("sftp:write:{web}:/etc/new:yo")).contains("Ok(())"));
    assert_eq!(
        h.remote_file_data(web, "/etc/new").as_deref(),
        Some(&b"yo"[..])
    );
    assert!(ask(&mut h, &format!("sftp:rename:{web}:/etc:/conf")).contains("Ok(())"));
    assert!(h.remote_file_data(web, "/conf/new").is_some());
    assert!(ask(&mut h, &format!("sftp:remove:{web}:/conf")).contains("isn't empty"));
    assert!(ask(&mut h, &format!("sftp:remove:{web}:/conf/new")).contains("Ok(())"));
    assert!(ask(&mut h, &format!("sftp:chmod:{web}:/conf/motd:600")).contains("Ok(())"));
    assert!(ask(&mut h, &format!("sftp:stat:{web}:/conf/motd")).contains("Some(384)"));
    assert!(ask(&mut h, &format!("sftp:mkdir:{web}:/conf/d")).contains("Ok(())"));
    h.approve_hosts(false);
    assert!(ask(&mut h, &format!("sftp:read:{web}:/conf/motd")).contains("denied"));
}

#[test]
fn forwards_are_made_started_and_stopped() {
    let (mut h, _) = events();
    assert!(ask(&mut h, "forward:create:1:5433").contains("Ok(1)"));
    assert_eq!(h.forwards()[0].state, ForwardState::Stopped);
    assert!(ask(&mut h, "forward:start:1").contains("Ok(())"));
    assert!(ask(&mut h, "forward:list").contains("127.0.0.1:5433"));
    assert!(ask(&mut h, "forward:stop:1").contains("Ok(())"));
    assert!(ask(&mut h, "forward:stop:1").contains("isn't running"));
    assert!(ask(&mut h, "forward:start:9").contains("no forwarding rule"));
}

#[test]
fn only_its_own_snippets_change() {
    let (mut h, _) = events();
    h.saved_snippets(vec![SnippetInfo {
        id: 1,
        name: "mine".into(),
        body: "ls".into(),
        tags: Vec::new(),
        folder: None,
        own: false,
    }]);
    assert!(ask(&mut h, "snippet:save:-:up:uptime").contains("Ok(2)"));
    assert!(ask(&mut h, "snippet:save:1:up:uptime").contains("isn't this plugin's"));
    assert!(ask(&mut h, "snippet:remove:1").contains("isn't this plugin's"));
    assert!(ask(&mut h, "snippet:list").contains("uptime"));
    assert!(ask(&mut h, "snippet:remove:2").contains("Ok(())"));
    assert_eq!(h.snippets().len(), 1);
}

#[test]
fn the_new_events_arrive() {
    let (mut h, web) = events();
    h.session_failed(web, "timed out");
    h.select_host(Some(3));
    h.set_theme(ThemeColors {
        dark: true,
        background: 0x101010,
        foreground: 0xffffff,
        accent: 0x3366ff,
    });
    let seen: Vec<String> = h.notifications().into_iter().map(|(_, n)| n).collect();
    for want in ["SessionFailed", "HostSelected", "ThemeChanged"] {
        assert!(seen.iter().any(|n| n.contains(want)), "{want}: {seen:?}");
    }
}
