//! The harness against the `mini-monitor` and `spin-click` fixtures.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::path::PathBuf;
use std::time::Duration;

use hexa_plugin_test::{Harness, LocalStats, local_shell, ssh};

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
