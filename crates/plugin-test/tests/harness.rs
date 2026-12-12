//! The harness against the `mini-monitor` and `spin-click` fixtures.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::path::PathBuf;
use std::time::Duration;

use hexa_plugin_test::{Backdrop, Harness, LocalStats, local_shell, ssh};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../plugin-runtime/tests/fixtures")
        .join(format!("{name}.wasm"))
}

fn monitor() -> Harness {
    let mut h = Harness::load(fixture("mini-monitor")).unwrap();
    h.grant_all();
    h
}

#[test]
fn status_shows_remote_after_two_seconds() {
    let mut h = monitor();
    h.session_active(ssh("web-1"));
    h.on_exec("cat /proc/stat", "abc\n");
    h.advance(Duration::from_secs(1));
    assert_eq!(h.status_text(0), None, "not before the timer");
    h.advance(Duration::from_secs(1));
    h.advance(Duration::ZERO);
    assert_eq!(h.status_text(0).as_deref(), Some("cpu 3"));
    assert_eq!(
        h.execs(),
        vec![("web-1".to_string(), "cat /proc/stat".to_string())]
    );
}

#[test]
fn local_session_uses_local_stats() {
    let mut h = monitor();
    h.session_active(local_shell());
    h.set_local(LocalStats {
        cores: 8,
        ..LocalStats::default()
    });
    h.advance(Duration::from_secs(2));
    assert_eq!(h.status_text(0).as_deref(), Some("local 8"));
    assert!(h.execs().is_empty());
}

#[test]
fn denied_host_gives_error_event() {
    let mut h = monitor();
    h.session_active(ssh("web-1"));
    h.approve_hosts(false);
    h.on_exec("cat /proc/stat", "abc\n");
    h.advance(Duration::from_secs(2));
    h.advance(Duration::ZERO);
    assert!(
        h.notifications()
            .iter()
            .any(|(_, text)| text.contains("denied by the user")),
        "{:?}",
        h.notifications()
    );
    assert_eq!(h.status_text(0), None);
}

#[test]
fn panel_json_is_stable() {
    let mut h = monitor();
    h.session_active(local_shell());
    h.set_local(LocalStats {
        cores: 2,
        ..LocalStats::default()
    });
    h.advance(Duration::from_secs(2));
    let json = h.panel_json();
    assert_eq!(json, h.panel_json());
    assert!(json.contains("\"stat\""), "{json}");
    assert!(json.contains("local 2"), "{json}");
}

#[test]
fn missing_fake_output_is_an_error_not_a_panic() {
    let mut h = monitor();
    h.session_active(ssh("web-1"));
    h.advance(Duration::from_secs(2));
    h.advance(Duration::ZERO);
    assert!(
        h.notifications()
            .iter()
            .any(|(_, text)| text.contains("cat /proc/stat")),
        "{:?}",
        h.notifications()
    );
}

#[test]
fn budget_overrun_stops_plugin() {
    let mut h = Harness::load(fixture("spin-click")).unwrap();
    assert_eq!(h.stopped(), None);
    h.click("x");
    let reason = h.stopped().unwrap();
    assert!(reason.contains("200 ms"), "{reason}");
}

#[test]
fn newest_exec_rule_wins() {
    let mut h = monitor();
    h.session_active(ssh("web-1"));
    h.on_exec("cat /proc/stat", "ab\n");
    h.advance(Duration::from_secs(2));
    h.advance(Duration::ZERO);
    assert_eq!(h.status_text(0).as_deref(), Some("cpu 2"));
    h.on_exec("cat /proc/stat", "abcd\n");
    h.advance(Duration::from_secs(2));
    h.advance(Duration::ZERO);
    assert_eq!(h.status_text(0).as_deref(), Some("cpu 4"));
}

#[test]
fn load_grants_what_the_plugin_asks_for() {
    // Hexa grants the permissions a plugin asks for when it is installed,
    // so a plugin starts with them; mini-monitor has no plugin.toml, so it
    // asks for everything.
    let mut h = Harness::load(fixture("mini-monitor")).unwrap();
    h.session_active(local_shell());
    h.set_local(LocalStats {
        cores: 2,
        ..LocalStats::default()
    });
    h.advance(Duration::from_secs(2));
    assert_eq!(
        h.status_text(0).as_deref(),
        Some("local 2"),
        "{:?}",
        h.notifications()
    );
}

/// The `events` fixture with every permission, one SSH session in front.
fn events() -> (Harness, u64) {
    let mut h = Harness::load(fixture("events")).unwrap();
    h.grant_all();
    let web = ssh("web-1");
    let id = web.id;
    h.session_active(web);
    (h, id)
}

fn noted(h: &Harness, text: &str) -> bool {
    h.notifications().iter().any(|(_, n)| n.contains(text))
}

#[test]
fn watch_and_output() {
    let (mut h, web) = events();
    h.terminal_output(web, "too early\n");
    h.click(&format!("watch:{web}"));
    h.advance(Duration::ZERO);
    assert!(
        noted(&h, "WatchDone((1, Ok(())))"),
        "{:?}",
        h.notifications()
    );
    assert_eq!(h.watched(), vec![web]);
    h.terminal_output(web, "hi\n");
    h.advance(Duration::ZERO);
    assert!(noted(&h, &format!("TerminalOutput(({web}, \"hi\\n\"))")));
    assert!(!noted(&h, "too early"));
    h.click(&format!("unwatch:{web}"));
    assert!(h.watched().is_empty());
}

#[test]
fn watch_denied() {
    let (mut h, web) = events();
    h.approve_hosts(false);
    h.click(&format!("watch:{web}"));
    h.advance(Duration::ZERO);
    assert!(noted(&h, "denied by the user"));
    assert!(h.watched().is_empty());
}

#[test]
fn password_sent_only_at_prompt() {
    let (mut h, web) = events();
    h.set_login(web, "budi", true);
    h.click(&format!("watch:{web}"));
    h.advance(Duration::ZERO);
    h.set_cursor_line(web, "$ ");
    h.click(&format!("password:{web}"));
    h.advance(Duration::ZERO);
    assert!(noted(&h, "the cursor line isn't a password prompt"));
    assert!(h.passwords_sent().is_empty());
    h.set_cursor_line(web, "[sudo] password for budi: ");
    h.click(&format!("password:{web}"));
    h.advance(Duration::ZERO);
    assert!(
        noted(&h, "PasswordSent((3, Ok(())))"),
        "{:?}",
        h.notifications()
    );
    assert_eq!(h.passwords_sent(), vec![web]);
}

#[test]
fn password_refused_without_login() {
    let (mut h, web) = events();
    h.set_cursor_line(web, "Password:");
    h.click(&format!("password:{web}"));
    h.advance(Duration::ZERO);
    assert!(noted(&h, "the session isn't watched"));
    h.click(&format!("watch:{web}"));
    h.click(&format!("password:{web}"));
    h.advance(Duration::ZERO);
    assert!(noted(&h, "no saved login for this session"));
    h.set_login(web, "budi", false);
    h.click(&format!("password:{web}"));
    h.advance(Duration::ZERO);
    assert!(noted(&h, "the login uses a key, not a password"));
    h.set_login(web, "budi", true);
    h.set_vault_locked(true);
    h.click(&format!("password:{web}"));
    h.advance(Duration::ZERO);
    assert!(noted(&h, "the vault is locked"));
    assert!(h.passwords_sent().is_empty());
}

#[test]
fn sync_records_entries() {
    let (mut h, _) = events();
    h.click("sync");
    h.advance(Duration::ZERO);
    let synced = h.synced();
    assert_eq!(synced.len(), 1);
    let (group, via, entries) = &synced[0];
    assert_eq!((group.as_str(), *via), ("Lab", Some(5)));
    assert_eq!(entries.len(), 2);
    assert!(
        noted(&h, "added: 2, updated: 0, removed: 0"),
        "{:?}",
        h.notifications()
    );
    // The same entries again change nothing.
    h.click("sync");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "added: 0, updated: 0, removed: 0"));
    h.sync_result(Err("the vault is locked".into()));
    h.click("sync");
    h.advance(Duration::ZERO);
    assert!(noted(&h, "Err(\"the vault is locked\")"));
}

#[test]
fn backdrop_is_recorded() {
    let (mut h, _) = events();
    assert_eq!(h.backdrop(), None);
    h.click("backdrop:blurred:0.6");
    h.advance(Duration::ZERO);
    assert_eq!(h.backdrop(), Some((Backdrop::Blurred, 0.6)));
    h.click("backdrop:mica:7");
    h.advance(Duration::ZERO);
    assert_eq!(h.backdrop(), Some((Backdrop::Blurred, 0.6)));
    assert!(noted(&h, "backdrop Err"), "{:?}", h.notifications());
}
