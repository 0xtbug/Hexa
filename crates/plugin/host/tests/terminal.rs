//! Watching a terminal: the approval, the routing of a session's output and
//! the plugin receiving it, with the same parts `PluginHost` joins.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use hexa_plugin_host::{
    Approval, Capability, Effect, GateDecision, GrantKey, HostCtx, HostGate, Level, Permission,
    PluginHostEvent, Request, SessionInfo, SessionKind, Watchers, Worker, terminal_output_event,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../runtime/tests/fixtures/{name}.wasm"))
}

fn events_worker(dir: &tempfile::TempDir) -> Worker {
    let ctx = HostCtx {
        plugin_id: "events".into(),
        granted: BTreeSet::from([Permission::Sessions, Permission::TerminalRead]),
        kv: None,
        log_path: dir.path().join("plugin-events.log"),
        local: None,
        network: Default::default(),
        programs: Vec::new(),
        files_dir: None,
        plugin_dir: None,
    };
    let worker = Worker::spawn(
        "events".into(),
        "Events".into(),
        fixture("events"),
        ctx,
        dir.path().join("cache"),
    );
    worker.send(Request::Init);
    worker
}

fn web(id: u64) -> SessionInfo {
    SessionInfo {
        id,
        kind: SessionKind::Ssh,
        host_id: Some(3),
        label: "web".into(),
        connected: true,
    }
}

/// Collects notifications until one matches or two seconds pass.
fn notified(worker: &Worker, want: &str) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        for effect in worker.drain() {
            if let Effect::Notify(Level::Info, text) = effect
                && text.contains(want)
            {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Sends every ready batch to its plugin, as the host's pump does.
fn pump(watchers: &mut Watchers, worker: &Worker) -> usize {
    let ready = watchers.take_ready(Instant::now() + Duration::from_millis(100));
    for (_, session, text) in &ready {
        worker.send(Request::Event(terminal_output_event(
            *session,
            text.clone(),
        )));
    }
    ready.len()
}

#[test]
fn watched_output_reaches_plugin() {
    let dir = tempfile::tempdir().unwrap();
    let worker = events_worker(&dir);
    let mut gate = HostGate::default();
    let mut watchers = Watchers::default();
    assert!(matches!(
        gate.request_watch("events", 1, &web(7)),
        GateDecision::Ask { .. }
    ));
    let answered = gate.answer(
        "events",
        Capability::TerminalRead,
        GrantKey::Host(3),
        Approval::Once,
    );
    for (_, session) in answered.watch_allowed {
        watchers.watch("events", session);
    }
    (watchers.tap(7))(b"\x1b[1mhi\x1b[0m\r\n");
    assert_eq!(pump(&mut watchers, &worker), 1);
    assert!(notified(&worker, r#"TerminalOutput((7, "hi\n"))"#));
}

#[test]
fn revoke_stops_output_at_once() {
    let mut gate = HostGate::default();
    gate.set_saved("events", Capability::TerminalRead, vec![3]);
    let mut watchers = Watchers::default();
    assert_eq!(gate.request_watch("events", 1, &web(7)), GateDecision::Run);
    watchers.watch("events", 7);
    (watchers.tap(7))(b"password: hunter2\n");
    // Revoking host 3 ends the plugin's watches on its sessions.
    gate.revoke("events", Capability::TerminalRead, 3);
    watchers.unwatch("events", 7);
    assert!(
        watchers
            .take_ready(Instant::now() + Duration::from_secs(1))
            .is_empty()
    );
    assert!(!gate.watch_allowed("events", &web(7)));
}

#[test]
fn unwatch_stops_output() {
    let dir = tempfile::tempdir().unwrap();
    let worker = events_worker(&dir);
    let mut watchers = Watchers::default();
    watchers.watch("events", 7);
    (watchers.tap(7))(b"one\n");
    assert_eq!(pump(&mut watchers, &worker), 1);
    assert!(notified(&worker, "one"));
    watchers.unwatch("events", 7);
    (watchers.tap(7))(b"two\n");
    assert_eq!(pump(&mut watchers, &worker), 0);
}

#[gpui_kit::test]
fn send_password_requires_watch(cx: &mut TestAppContext) {
    let rig = common::rig(cx);
    rig.click(cx, "password:7");
    rig.wait_note(cx, "the session isn't watched");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::SendPassword { .. })));
}

#[gpui_kit::test]
fn send_password_emits_event_when_watched(cx: &mut TestAppContext) {
    let rig = common::rig(cx);
    rig.click(cx, "watch:7");
    rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ApproveHost { .. }));
    rig.host.update(cx, |host, _| {
        host.answer_host(
            common::ID,
            Capability::TerminalRead,
            GrantKey::Host(3),
            Approval::Once,
        )
    });
    rig.wait_note(cx, "WatchDone((1, Ok(())))");
    assert!(
        rig.host
            .read_with(cx, |host, _| host.watched_sessions().contains(&7))
    );
    rig.click(cx, "password:7");
    let PluginHostEvent::SendPassword {
        plugin_id,
        request,
        session,
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::SendPassword { .. }))
    else {
        unreachable!()
    };
    assert_eq!((plugin_id.as_str(), session), (common::ID, 7));
    rig.host.update(cx, |host, _| {
        host.answer_password(common::ID, request, Ok(()))
    });
    rig.wait_note(cx, &format!("PasswordSent(({request}, Ok(())))"));
}
