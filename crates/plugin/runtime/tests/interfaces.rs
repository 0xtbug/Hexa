//! The interfaces beyond the sandbox itself: events, UI, sessions, local
//! stats, remote exec, terminal and hosts, against the `events` fixture.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use hexa_plugin_runtime::{
    ApiVersion, Backdrop, Effect, Engine, Event, HostCtx, IMAGE_MAX, Instance, Level, LocalSource,
    LocalStats, Manifest, NetworkRules, Panel, Permission, ROWS_MAX, RemoteOutput, Risk,
    SessionInfo, SessionKind, TraceKind, Widget, exec_done_event, load_component,
    terminal_output_event,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}.wasm"))
}

fn instance(name: &str, granted: &[Permission]) -> (Instance, tempfile::TempDir) {
    instance_with(name, granted, false)
}

/// With `ask`, the plugin has `network-ask` too.
fn instance_with(name: &str, granted: &[Permission], ask: bool) -> (Instance, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::shared().unwrap();
    let (component, _) = load_component(engine, &fixture(name), &dir.path().join("cache")).unwrap();
    let ctx = HostCtx {
        plugin_id: "test".into(),
        granted: granted.iter().copied().collect::<BTreeSet<_>>(),
        kv: Some(BTreeMap::new()),
        log_path: dir.path().join("plugin-test.log"),
        local: Some(Arc::new(Fixed)),
        network: NetworkRules {
            hosts: vec!["api.example.com".into(), "*.lab.example".into()],
            ask,
        },
        programs: Vec::new(),
        files_dir: Some(dir.path().join("files")),
        plugin_dir: Some(dir.path().join("plugin")),
    };
    let instance = Instance::new(engine, &component, ctx).unwrap();
    (instance, dir)
}

/// Local stats with 8 cores and nothing else.
struct Fixed;

impl LocalSource for Fixed {
    fn stats(&self) -> Result<LocalStats, String> {
        Ok(LocalStats {
            cores: 8,
            ..LocalStats::default()
        })
    }
}

fn manifest(api: &str) -> String {
    format!("id = \"dev.test.x\"\nname = \"X\"\nversion = \"1.0.0\"\napi = \"{api}\"\n")
}

#[test]
fn event_reaches_plugin() {
    let (mut plugin, _dir) = instance("events", &[]);
    plugin.call_init().unwrap();
    plugin.take_effects();
    plugin.call_event(Event::Click("go".into())).unwrap();
    let effects = plugin.take_effects();
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Notify(Level::Info, text) if text.contains("\"go\""))),
        "{effects:?}"
    );
}

#[test]
fn manifest_accepts_only_api_0_9() {
    assert_eq!(
        Manifest::parse(&manifest("0.9")).unwrap().api,
        ApiVersion::V0_9
    );
    for old_or_new in ["0.8", "0.10"] {
        let err = Manifest::parse(&manifest(old_or_new)).unwrap_err();
        assert!(format!("{err:#}").contains(old_or_new), "{err:#}");
    }
}

#[test]
fn remote_exec_is_high_risk() {
    assert_eq!(Permission::RemoteExec.risk(), Risk::High);
    assert_eq!(Permission::LocalStats.risk(), Risk::Normal);
    assert_eq!(
        Permission::parse("remote.exec"),
        Some(Permission::RemoteExec)
    );
    assert_eq!(
        Permission::parse("local.stats"),
        Some(Permission::LocalStats)
    );
    assert!(Permission::Ui.granted_by_default());
    assert!(Permission::Sessions.granted_by_default());
    assert!(!Permission::RemoteExec.granted_by_default());
}

fn notes(plugin: &mut Instance) -> Vec<String> {
    plugin
        .take_effects()
        .into_iter()
        .filter_map(|e| match e {
            Effect::Notify(_, text) => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn set_status_without_ui_permission_fails() {
    let (mut plugin, _dir) = instance("events", &[]);
    plugin.call_init().unwrap();
    plugin.call_event(Event::Click("status".into())).unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("status Err") && n.contains("'ui'")),
        "{notes:?}"
    );
}

#[test]
fn set_status_with_ui_permission_is_an_effect() {
    let (mut plugin, _dir) = instance("events", &[Permission::Ui]);
    plugin.call_init().unwrap();
    plugin.take_effects();
    plugin.call_event(Event::Click("status".into())).unwrap();
    let effects = plugin.take_effects();
    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::Status(0, Some(item)) if item.text == "hello"
                && item.opens_panel.as_deref() == Some("main")
        )),
        "{effects:?}"
    );
}

#[test]
fn slot_3_is_rejected() {
    let (mut plugin, _dir) = instance("events", &[Permission::Ui]);
    plugin.call_init().unwrap();
    plugin.call_event(Event::Click("slot3".into())).unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes.iter().any(|n| n.contains("status slots are 0 to 2")),
        "{notes:?}"
    );
}

#[test]
fn local_stats_needs_permission() {
    let (mut plugin, _dir) = instance("events", &[]);
    plugin.call_init().unwrap();
    plugin.call_event(Event::Click("local".into())).unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("local Err") && n.contains("local.stats")),
        "{notes:?}"
    );
}

#[test]
fn local_stats_come_from_the_source() {
    let (mut plugin, _dir) = instance("events", &[Permission::LocalStats]);
    plugin.call_init().unwrap();
    plugin.call_event(Event::Click("local".into())).unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("local Ok") && n.contains("cores: 8")),
        "{notes:?}"
    );
}

fn web1(kind: SessionKind) -> SessionInfo {
    SessionInfo {
        id: 5,
        kind,
        host_id: Some(7),
        label: "web-1".into(),
        connected: true,
    }
}

#[test]
fn sessions_come_from_the_snapshot() {
    let (mut plugin, _dir) = instance("events", &[Permission::Sessions]);
    plugin.call_init().unwrap();
    plugin.set_sessions(Some(5), vec![web1(SessionKind::Ssh)]);
    plugin.call_event(Event::Click("sessions".into())).unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("sessions Some") && n.contains("web-1")),
        "{notes:?}"
    );
}

#[test]
fn exec_on_ssh_session_is_an_effect_and_logged() {
    let (mut plugin, dir) = instance("events", &[Permission::Sessions, Permission::RemoteExec]);
    plugin.call_init().unwrap();
    plugin.take_effects();
    plugin.set_sessions(Some(5), vec![web1(SessionKind::Ssh)]);
    plugin
        .call_event(Event::Click("exec:5:echo hi".into()))
        .unwrap();
    let effects = plugin.take_effects();
    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::Exec { request: 1, session: 5, command, timeout_ms: 5000 } if command == "echo hi"
        )),
        "{effects:?}"
    );
    let log = std::fs::read_to_string(dir.path().join("plugin-test.log")).unwrap();
    assert!(log.contains("exec web-1: echo hi"), "{log}");
}

#[test]
fn local_session_cannot_exec() {
    let (mut plugin, _dir) = instance("events", &[Permission::Sessions, Permission::RemoteExec]);
    plugin.call_init().unwrap();
    plugin.set_sessions(Some(5), vec![web1(SessionKind::Local)]);
    plugin
        .call_event(Event::Click("exec:5:echo hi".into()))
        .unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("exec Err") && n.contains("SSH")),
        "{notes:?}"
    );
}

#[test]
fn exec_without_permission_fails() {
    let (mut plugin, _dir) = instance("events", &[Permission::Sessions]);
    plugin.call_init().unwrap();
    plugin.set_sessions(Some(5), vec![web1(SessionKind::Ssh)]);
    plugin
        .call_event(Event::Click("exec:5:echo hi".into()))
        .unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("exec Err") && n.contains("remote.exec")),
        "{notes:?}"
    );
}

#[test]
fn exec_done_event_reaches_plugin() {
    let (mut plugin, _dir) = instance("events", &[]);
    plugin.call_init().unwrap();
    let output = RemoteOutput {
        exit_code: Some(0),
        stdout: b"hi".to_vec(),
        stderr: Vec::new(),
    };
    plugin.call_event(exec_done_event(1, Ok(output))).unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("Event::ExecDone((1, Ok")),
        "{notes:?}"
    );
}

#[test]
fn trace_records_calls_both_ways() {
    let (mut plugin, _dir) = instance("events", &[]);
    plugin.call_init().unwrap();
    plugin.call_event(Event::Click("local".into())).unwrap();
    let trace = plugin.trace().lock().unwrap().entries();
    let names: Vec<(&str, TraceKind)> = trace.iter().map(|e| (e.name.as_str(), e.kind)).collect();
    assert!(names.contains(&("init", TraceKind::Event)), "{names:?}");
    assert!(
        names.contains(&("timers.set-interval", TraceKind::Call)),
        "{names:?}"
    );
    assert!(
        names.contains(&("on-event:click", TraceKind::Event)),
        "{names:?}"
    );
    let stats = trace.iter().find(|e| e.name == "local.stats").unwrap();
    assert!(stats.result.as_ref().unwrap_err().contains("local.stats"));
}

/// The events fixture with these permissions, sessions 5 (of `kind`) open.
fn with_session(kind: SessionKind, granted: &[Permission]) -> (Instance, tempfile::TempDir) {
    let mut all = vec![Permission::Sessions];
    all.extend_from_slice(granted);
    let (mut plugin, dir) = instance("events", &all);
    plugin.call_init().unwrap();
    plugin.set_sessions(Some(5), vec![web1(kind)]);
    plugin.take_effects();
    (plugin, dir)
}

fn click(plugin: &mut Instance, id: &str) -> (Vec<String>, Vec<Effect>) {
    plugin.call_event(Event::Click(id.into())).unwrap();
    let effects = plugin.take_effects();
    let notes = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Notify(_, text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    (notes, effects)
}

#[test]
fn terminal_and_hosts_permissions() {
    for p in [Permission::TerminalRead, Permission::TerminalPassword] {
        assert_eq!(p.risk(), Risk::High);
        assert!(!p.granted_by_default());
    }
    assert_eq!(Permission::HostsWrite.risk(), Risk::Normal);
    assert!(!Permission::HostsWrite.granted_by_default());
    assert_eq!(
        Permission::parse("terminal.read"),
        Some(Permission::TerminalRead)
    );
    assert_eq!(
        Permission::parse("terminal.password"),
        Some(Permission::TerminalPassword)
    );
    assert_eq!(
        Permission::parse("hosts.write"),
        Some(Permission::HostsWrite)
    );
}

#[test]
fn watch_needs_permission() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[]);
    let (notes, effects) = click(&mut plugin, "watch:5");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("watch Err") && n.contains("terminal.read")),
        "{notes:?}"
    );
    assert!(!effects.iter().any(|e| matches!(e, Effect::Watch { .. })));
}

#[test]
fn local_and_serial_terminals_can_be_watched_and_typed_into() {
    for kind in [SessionKind::Local, SessionKind::Serial] {
        let (mut plugin, _dir) = with_session(
            kind,
            &[
                Permission::TerminalRead,
                Permission::TerminalWrite,
                Permission::TerminalPassword,
            ],
        );
        let (notes, effects) = click(&mut plugin, "watch:5");
        assert!(notes.iter().any(|n| n == "watch Ok(1)"), "{notes:?}");
        assert!(effects.iter().any(|e| matches!(e, Effect::Watch { .. })));
        let (notes, effects) = click(&mut plugin, "input:5:ls\r");
        assert!(notes.iter().any(|n| n == "input Ok(2)"), "{notes:?}");
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::SendInput { .. }))
        );
        // A local login has no saved password to type.
        let (notes, _) = click(&mut plugin, "password:5");
        assert!(
            notes.iter().any(|n| n.starts_with("password Err")
                && n.contains("only available for SSH and Telnet sessions")),
            "{notes:?}"
        );
    }
}

#[test]
fn watch_emits_effect() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::TerminalRead]);
    let (notes, effects) = click(&mut plugin, "watch:5");
    assert!(notes.iter().any(|n| n == "watch Ok(1)"), "{notes:?}");
    assert!(
        effects.contains(&Effect::Watch {
            request: 1,
            session: 5
        }),
        "{effects:?}"
    );
    let (_, effects) = click(&mut plugin, "unwatch:5");
    assert!(
        effects.contains(&Effect::Unwatch { session: 5 }),
        "{effects:?}"
    );
}

#[test]
fn send_password_needs_permission() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::TerminalRead]);
    let (notes, effects) = click(&mut plugin, "password:5");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("password Err") && n.contains("terminal.password")),
        "{notes:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::SendPassword { .. }))
    );
}

#[test]
fn send_password_is_an_effect_without_a_secret() {
    let (mut plugin, _dir) = with_session(
        SessionKind::Ssh,
        &[Permission::TerminalRead, Permission::TerminalPassword],
    );
    let (notes, effects) = click(&mut plugin, "password:5");
    assert!(notes.iter().any(|n| n == "password Ok(1)"), "{notes:?}");
    assert!(
        effects.contains(&Effect::SendPassword {
            request: 1,
            session: 5
        }),
        "{effects:?}"
    );
    // The trace names the session only.
    let trace = plugin.trace().lock().unwrap().entries();
    assert!(
        trace
            .iter()
            .any(|e| e.name == "terminal.send-password" && e.detail == "session 5"),
        "{trace:?}"
    );
}

#[test]
fn backdrop_needs_appearance_permission() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[]);
    let (notes, effects) = click(&mut plugin, "backdrop:mica:0.8");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("backdrop Err") && n.contains("appearance")),
        "{notes:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::SetBackdrop { .. }))
    );
}

#[test]
fn backdrop_is_an_effect_with_opacity_raised_to_half() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::Appearance]);
    let (notes, effects) = click(&mut plugin, "backdrop:transparent:0.2");
    assert!(notes.iter().any(|n| n == "backdrop Ok(())"), "{notes:?}");
    assert!(
        effects.contains(&Effect::SetBackdrop {
            backdrop: Backdrop::Transparent,
            opacity: 0.5,
        }),
        "{effects:?}"
    );
    let (_, effects) = click(&mut plugin, "backdrop:mica-alt:0.9");
    assert!(
        effects.contains(&Effect::SetBackdrop {
            backdrop: Backdrop::MicaAlt,
            opacity: 0.9,
        }),
        "{effects:?}"
    );
}

#[test]
fn backdrop_rejects_opacity_outside_zero_to_one() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::Appearance]);
    for bad in ["1.5", "-0.1", "NaN"] {
        let (notes, effects) = click(&mut plugin, &format!("backdrop:blurred:{bad}"));
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with("backdrop Err") && n.contains("opacity")),
            "{bad}: {notes:?}"
        );
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, Effect::SetBackdrop { .. })),
            "{bad}"
        );
    }
}

#[test]
fn appearance_is_normal_risk_and_asked_for() {
    assert_eq!(
        Permission::parse("appearance"),
        Some(Permission::Appearance)
    );
    assert_eq!(Permission::Appearance.risk(), Risk::Normal);
    assert!(!Permission::Appearance.granted_by_default());
}

#[test]
fn sync_validates_entries() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::HostsWrite]);
    let (notes, effects) = click(&mut plugin, "sync-many:2001");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("sync Err") && n.contains("2000")),
        "{notes:?}"
    );
    let (notes, _) = click(&mut plugin, "sync-blank-key");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("sync Err") && n.contains("key")),
        "{notes:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::SyncHosts { .. }))
    );
}

#[test]
fn sync_needs_permission() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[]);
    let (notes, _) = click(&mut plugin, "sync");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("sync Err") && n.contains("hosts.write")),
        "{notes:?}"
    );
}

#[test]
fn sync_emits_effect_and_cuts_long_fields() {
    let (mut plugin, dir) = with_session(SessionKind::Ssh, &[Permission::HostsWrite]);
    let (notes, effects) = click(&mut plugin, "sync");
    assert!(notes.iter().any(|n| n == "sync Ok(1)"), "{notes:?}");
    let synced = effects.iter().find_map(|e| match e {
        Effect::SyncHosts {
            request: 1,
            group,
            via: Some(5),
            entries,
        } => Some((group.clone(), entries.clone())),
        _ => None,
    });
    let (group, entries) = synced.expect("a SyncHosts effect");
    assert_eq!(group, "Lab");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].key, "a");
    assert_eq!(entries[0].address, "10.0.0.1");
    assert_eq!(entries[0].port, 22);
    // The fixture's second label is 300 characters; the host form takes 200.
    assert_eq!(entries[1].label.chars().count(), 200);
    let log = std::fs::read_to_string(dir.path().join("plugin-test.log")).unwrap();
    assert!(log.contains("warning"), "{log}");
}

#[test]
fn new_events_reach_plugin() {
    let (mut plugin, _dir) = instance("events", &[]);
    plugin.call_init().unwrap();
    plugin.take_effects();
    plugin
        .call_event(terminal_output_event(7, "hi".into()))
        .unwrap();
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.contains("TerminalOutput") && n.contains("hi")),
        "{notes:?}"
    );
}

/// Whether a note starts with `prefix` and mentions `text`.
fn noted(notes: &[String], prefix: &str, text: &str) -> bool {
    notes
        .iter()
        .any(|n| n.starts_with(prefix) && n.contains(text))
}

#[test]
fn new_calls_need_their_permissions() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[]);
    for (click_id, prefix, permission) in [
        ("input:5:ls\r", "input Err", "terminal.write"),
        ("hosts-list", "hosts-list Err", "hosts.read"),
        (
            "fetch:GET:https://api.example.com/x",
            "fetch Err",
            "network",
        ),
        ("file-write:a.txt:hi", "file-write Err", "files"),
        ("pick-open", "pick-open Err", "files"),
        ("secret:3:deploy", "secret Err", "secrets.request"),
    ] {
        let (notes, effects) = click(&mut plugin, click_id);
        assert!(noted(&notes, prefix, permission), "{click_id}: {notes:?}");
        assert!(
            effects.iter().all(|e| matches!(e, Effect::Notify(..))),
            "{click_id}: {effects:?}"
        );
    }
}

#[test]
fn new_permissions_and_their_risk() {
    for (name, permission, risk) in [
        ("hosts.read", Permission::HostsRead, Risk::Normal),
        ("terminal.write", Permission::TerminalWrite, Risk::High),
        ("network", Permission::Network, Risk::High),
        ("files", Permission::Files, Risk::Normal),
        ("secrets.request", Permission::SecretsRequest, Risk::High),
    ] {
        assert_eq!(Permission::parse(name), Some(permission));
        assert_eq!(permission.risk(), risk, "{name}");
        assert!(!permission.granted_by_default(), "{name}");
    }
}

#[test]
fn send_input_is_an_effect() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::TerminalWrite]);
    let (notes, effects) = click(&mut plugin, "input:5:uptime\r");
    assert!(notes.iter().any(|n| n == "input Ok(1)"), "{notes:?}");
    assert!(
        effects.contains(&Effect::SendInput {
            request: 1,
            session: 5,
            text: "uptime\r".into(),
        }),
        "{effects:?}"
    );
}

#[test]
fn send_input_checks_size_and_session() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::TerminalWrite]);
    let (notes, _) = click(&mut plugin, "big-input");
    assert!(noted(&notes, "input Err", "64 KB"), "{notes:?}");
    let (notes, _) = click(&mut plugin, "input:99:ls");
    assert!(noted(&notes, "input Err", "no open session"), "{notes:?}");
}

#[test]
fn hosts_list_is_an_effect() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::HostsRead]);
    let (notes, effects) = click(&mut plugin, "hosts-list");
    assert!(notes.iter().any(|n| n == "hosts-list Ok(1)"), "{notes:?}");
    assert!(
        effects.contains(&Effect::ListHosts { request: 1 }),
        "{effects:?}"
    );
}

#[test]
fn fetch_goes_only_to_listed_https_hosts() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::Network]);
    let (notes, effects) = click(&mut plugin, "fetch:GET:https://api.example.com/v1/x?y=1");
    assert!(notes.iter().any(|n| n == "fetch Ok(1)"), "{notes:?}");
    let fetch = effects.iter().find_map(|e| match e {
        Effect::Fetch { request: 1, fetch } => Some(fetch.clone()),
        _ => None,
    });
    let fetch = fetch.expect("a Fetch effect");
    assert_eq!(fetch.method, "GET");
    assert_eq!(fetch.url, "https://api.example.com/v1/x?y=1");
    assert_eq!(
        fetch.headers,
        [("Accept".to_string(), "application/json".to_string())]
    );
    assert_eq!(fetch.body, b"ping");

    let (notes, _) = click(&mut plugin, "fetch:POST:https://db.lab.example/q");
    assert!(notes.iter().any(|n| n == "fetch Ok(2)"), "{notes:?}");

    for (url, why) in [
        ("http://api.example.com/x", "https"),
        ("https://evil.example.org/x", "evil.example.org"),
        ("https://lab.example/x", "lab.example"),
        (
            "https://api.example.com.evil.org/x",
            "api.example.com.evil.org",
        ),
        ("https://user@evil.org/x", "evil.org"),
        ("not a url", "https"),
    ] {
        let (notes, effects) = click(&mut plugin, &format!("fetch:GET:{url}"));
        assert!(noted(&notes, "fetch Err", why), "{url}: {notes:?}");
        assert!(
            !effects.iter().any(|e| matches!(e, Effect::Fetch { .. })),
            "{url}"
        );
    }
    let (notes, _) = click(&mut plugin, "fetch:TRACE:https://api.example.com/x");
    assert!(noted(&notes, "fetch Err", "TRACE"), "{notes:?}");
    let (notes, _) = click(&mut plugin, "fetch:BIG:https://api.example.com/x");
    assert!(noted(&notes, "fetch Err", "1 MB"), "{notes:?}");
}

#[test]
fn files_live_in_the_plugin_folder() {
    let (mut plugin, dir) = with_session(SessionKind::Ssh, &[Permission::Files]);
    let (notes, _) = click(&mut plugin, "file-write:notes/today.txt:hello");
    assert!(notes.iter().any(|n| n == "file-write Ok(())"), "{notes:?}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("files/notes/today.txt")).unwrap(),
        "hello"
    );
    let (notes, _) = click(&mut plugin, "file-read:notes/today.txt");
    assert!(
        notes.iter().any(|n| n == "file-read Ok(\"hello\")"),
        "{notes:?}"
    );
    click(&mut plugin, "file-write:top.txt:x");
    let (notes, _) = click(&mut plugin, "file-list:");
    assert!(
        notes
            .iter()
            .any(|n| n == "file-list Ok([\"notes/\", \"top.txt\"])"),
        "{notes:?}"
    );
    let (notes, _) = click(&mut plugin, "file-remove:notes/today.txt");
    assert!(notes.iter().any(|n| n == "file-remove Ok(())"), "{notes:?}");
    let (notes, _) = click(&mut plugin, "file-read:notes/today.txt");
    assert!(noted(&notes, "file-read Err", ""), "{notes:?}");
}

#[test]
fn file_paths_and_sizes_are_checked() {
    let (mut plugin, dir) = with_session(SessionKind::Ssh, &[Permission::Files]);
    for bad in [
        "../x",
        "a/../../x",
        "/etc/passwd",
        "a//b",
        "C:/x",
        "a\\b",
        ".",
    ] {
        let (notes, _) = click(&mut plugin, &format!("file-write:{bad}:x"));
        assert!(
            noted(&notes, "file-write Err", "path"),
            "{bad:?}: {notes:?}"
        );
    }
    let (notes, _) = click(&mut plugin, "file-big:big.bin");
    assert!(noted(&notes, "file-write Err", "8 MB"), "{notes:?}");
    assert!(!dir.path().join("files/big.bin").exists());
}

#[test]
fn pickers_and_secrets_are_effects() {
    let (mut plugin, _dir) = with_session(
        SessionKind::Ssh,
        &[Permission::Files, Permission::SecretsRequest],
    );
    let (_, effects) = click(&mut plugin, "pick-open");
    assert!(
        effects.contains(&Effect::PickOpen {
            request: 1,
            title: "Pick one".into(),
        }),
        "{effects:?}"
    );
    let (_, effects) = click(&mut plugin, "pick-save");
    assert!(
        effects.contains(&Effect::PickSave {
            request: 2,
            name: "out.txt".into(),
            data: b"hello".to_vec(),
        }),
        "{effects:?}"
    );
    let (_, effects) = click(&mut plugin, "secret:3:deploy the site");
    assert!(
        effects.contains(&Effect::RequestPassword {
            request: 3,
            host: 3,
            reason: "deploy the site".into(),
        }),
        "{effects:?}"
    );
}

fn panel_effects(effects: &[Effect]) -> Vec<(String, Option<Panel>)> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Panel(id, panel) => Some((id.clone(), panel.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn up_to_four_panels_by_id() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::Ui]);
    for id in ["a", "b", "c", "d"] {
        let (notes, effects) = click(&mut plugin, &format!("panel-id:{id}"));
        assert!(notes.iter().any(|n| n == "panel-id Ok(())"), "{notes:?}");
        let panels = panel_effects(&effects);
        assert_eq!(panels.len(), 1);
        assert_eq!(panels[0].0, id);
        assert_eq!(panels[0].1.as_ref().unwrap().title, id);
    }
    let (notes, _) = click(&mut plugin, "panel-id:e");
    assert!(
        noted(&notes, "panel-id Err", "at most 4 panels"),
        "{notes:?}"
    );
    let (notes, _) = click(&mut plugin, "panel-id:a");
    assert!(notes.iter().any(|n| n == "panel-id Ok(())"), "{notes:?}");
    let (_, effects) = click(&mut plugin, "panel-clear:a");
    assert_eq!(panel_effects(&effects), [("a".to_string(), None)]);
    let (notes, _) = click(&mut plugin, "panel-id:e");
    assert!(notes.iter().any(|n| n == "panel-id Ok(())"), "{notes:?}");
    for bad in ["Bad", "", "a_b", &"x".repeat(33)] {
        let (notes, _) = click(&mut plugin, &format!("panel-id:{bad}"));
        assert!(
            noted(&notes, "panel-id Err", "ids are"),
            "{bad:?} {notes:?}"
        );
    }
}

#[test]
fn rows_are_cut_to_100() {
    let (mut plugin, _dir) = with_session(SessionKind::Ssh, &[Permission::Ui]);
    let (notes, effects) = click(&mut plugin, "rows:150");
    assert!(notes.iter().any(|n| n == "rows Ok(())"), "{notes:?}");
    let panel = panel_effects(&effects).remove(0).1.unwrap();
    let Widget::Rows(rows) = &panel.widgets[0] else {
        panic!("{panel:?}")
    };
    assert_eq!(rows.len(), ROWS_MAX);
    assert_eq!(rows[0].detail.as_deref(), Some("first"));
    assert_eq!(rows[99].trailing.as_deref(), Some("99 GB"));
}

#[test]
fn images_come_from_the_plugins_assets() {
    let (mut plugin, dir) = with_session(SessionKind::Ssh, &[Permission::Ui]);
    let assets = dir.path().join("plugin/assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("logo.png"), b"\x89PNG").unwrap();
    std::fs::write(assets.join("notes.txt"), b"x").unwrap();
    std::fs::write(assets.join("big.png"), vec![0; IMAGE_MAX + 1]).unwrap();
    std::fs::write(dir.path().join("plugin/outside.png"), b"x").unwrap();
    let (notes, effects) = click(&mut plugin, "image:assets/logo.png:64:32");
    assert!(notes.iter().any(|n| n == "image Ok(())"), "{notes:?}");
    let panel = panel_effects(&effects).remove(0).1.unwrap();
    assert!(
        matches!(&panel.widgets[0], Widget::Image(i) if i.path == "assets/logo.png" && i.width == 64 && i.height == 32),
        "{panel:?}"
    );
    for (click_id, why) in [
        ("image:assets/missing.png:64:64", "no file"),
        ("image:outside.png:64:64", "assets/"),
        ("image:assets/../outside.png:64:64", "assets/"),
        ("image:assets/notes.txt:64:64", "PNG"),
        ("image:assets/big.png:64:64", "1 MB"),
        ("image:assets/logo.png:0:64", "1 to 512"),
        ("image:assets/logo.png:64:513", "1 to 512"),
    ] {
        let (notes, _) = click(&mut plugin, click_id);
        assert!(noted(&notes, "image Err", why), "{click_id}: {notes:?}");
    }
}

#[test]
fn with_network_ask_other_servers_carry_their_origin() {
    let (mut plugin, _dir) = instance_with("events", &[Permission::Network], true);
    plugin.call_init().unwrap();
    plugin.take_effects();
    let fetch_of = |effects: &[Effect]| {
        effects.iter().find_map(|e| match e {
            Effect::Fetch { fetch, .. } => Some(fetch.clone()),
            _ => None,
        })
    };
    let (notes, effects) = click(&mut plugin, "fetch:GET:https://192.168.1.10:8006/api2/json");
    assert!(notes.iter().any(|n| n == "fetch Ok(1)"), "{notes:?}");
    let fetch = fetch_of(&effects).expect("a Fetch effect");
    assert_eq!(fetch.origin.as_deref(), Some("192.168.1.10:8006"));
    assert_eq!(fetch.pin, None, "Hexa sets the pin, never the plugin");
    let (_, effects) = click(&mut plugin, "fetch:GET:https://api.example.com/x");
    assert_eq!(fetch_of(&effects).expect("a Fetch effect").origin, None);
    let (notes, _) = click(&mut plugin, "fetch:GET:http://192.168.1.10:8006/");
    assert!(noted(&notes, "fetch Err", "https"), "{notes:?}");
}
