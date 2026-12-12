//! The harness's fakes for the 0.5 calls, against the `events` fixture.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::path::PathBuf;
use std::time::Duration;

use hexa_plugin_test::{Harness, SavedHostInfo, ssh};

/// The `events` fixture under a `plugin.toml` that asks for every 0.5
/// permission and may reach `api.example.com`.
fn events() -> (Harness, u64, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("plugin.toml"),
        "id = \"dev.hexa.test.events\"\nname = \"Events\"\nversion = \"1.0.0\"\napi = \"0.5\"\n\
         network = [\"api.example.com\"]\n\n[permissions]\nsessions = true\n\
         \"hosts.read\" = true\n\"terminal.write\" = true\nnetwork = true\nfiles = true\n\
         \"secrets.request\" = true\n",
    )
    .unwrap();
    let wasm = dir.path().join("plugin.wasm");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../plugin-runtime/tests/fixtures/events.wasm"),
        &wasm,
    )
    .unwrap();
    let mut h = Harness::load(&wasm).unwrap();
    let web = ssh("web-1");
    let id = web.id;
    h.session_active(web);
    (h, id, dir)
}

fn noted(h: &Harness, text: &str) -> bool {
    h.notifications().iter().any(|(_, n)| n.contains(text))
}

#[test]
fn typing_into_a_session() {
    let (mut h, web, _dir) = events();
    h.click(&format!("input:{web}:ls\r"));
    h.advance(Duration::ZERO);
    assert_eq!(h.typed(), vec![(web, "ls\r".to_string())]);
    assert!(noted(&h, "InputSent"), "{:?}", h.notifications());
    h.approve_hosts(false);
    h.click(&format!("input:{web}:rm\r"));
    h.advance(Duration::ZERO);
    assert!(noted(&h, "denied by the user"));
    assert_eq!(h.typed().len(), 1);
}

#[test]
fn listing_hosts_and_a_locked_vault() {
    let (mut h, _, _dir) = events();
    h.saved_hosts(vec![SavedHostInfo {
        id: 4,
        label: "db-1".into(),
        address: "10.0.0.4".into(),
        port: 22,
        username: None,
        group: Some("lab".into()),
        tags: Vec::new(),
    }]);
    h.click("hosts-list");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "label: \"db-1\""), "{:?}", h.notifications());
    h.set_vault_locked(true);
    h.click("hosts-list");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "the vault is locked"));
}

#[test]
fn fake_servers_answer_by_prefix() {
    let (mut h, _, _dir) = events();
    h.on_http("https://api.example.com/", 200, b"ok");
    h.on_http_error("https://api.example.com/down", "timed out");
    h.click("fetch:GET:https://api.example.com/ping");
    h.click("fetch:GET:https://api.example.com/down");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "status: 200"), "{:?}", h.notifications());
    assert!(noted(&h, "timed out"));
    let urls: Vec<String> = h.fetches().into_iter().map(|f| f.url).collect();
    assert_eq!(
        urls,
        [
            "https://api.example.com/ping",
            "https://api.example.com/down"
        ]
    );
    // Outside the manifest's list, the sandbox refuses before any fake.
    h.click("fetch:GET:https://evil.example.org/");
    assert_eq!(h.fetches().len(), 2);
}

#[test]
fn dialogs_files_and_passwords() {
    let (mut h, _, _dir) = events();
    h.click("pick-open");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "cancelled"));
    h.pick_file("in.txt", b"x");
    h.click("pick-open");
    h.click("pick-save");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "name: \"in.txt\""), "{:?}", h.notifications());
    assert_eq!(
        h.saved_files(),
        [("out.txt".to_string(), b"hello".to_vec())]
    );

    h.click("file-write:notes/a.txt:hi");
    assert_eq!(
        std::fs::read_to_string(h.files_dir().join("notes/a.txt")).unwrap(),
        "hi"
    );

    h.set_credential(4, "root", "pw");
    h.click("secret:4:backup");
    h.click("secret:9:nothing");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "username: \"root\""), "{:?}", h.notifications());
    assert!(noted(&h, "no saved host 9"));
}
