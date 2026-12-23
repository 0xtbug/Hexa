//! A plugin's `remote.exec` end to end: the runtime asks, the gate decides,
//! the command runs on a test-server connection, and the result comes back
//! as an event. Driven by hand instead of the GPUI host.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hexa_plugin_host::{
    Approval, Capability, Effect, Engine, Event, GateDecision, GrantKey, HostCtx, HostGate,
    Instance, Permission, SessionInfo, SessionKind, exec_done_event, load_component, run_exec,
};
use hexa_session::{Auth, Connection, Login, VerifyHostKey, WeakConnection, runtime, test_server};
use zeroize::Zeroizing;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/tests/fixtures/events.wasm")
}

fn plugin(granted: &[Permission]) -> (Instance, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::shared().unwrap();
    let (component, _) = load_component(engine, &fixture(), &dir.path().join("cache")).unwrap();
    let ctx = HostCtx {
        plugin_id: "test".into(),
        granted: granted.iter().copied().collect::<BTreeSet<_>>(),
        kv: Some(BTreeMap::new()),
        log_path: dir.path().join("plugin-test.log"),
        local: None,
        network: Default::default(),
        programs: Vec::new(),
        files_dir: None,
        plugin_dir: None,
    };
    let mut instance = Instance::new(engine, &component, ctx).unwrap();
    instance.call_init().unwrap();
    instance.take_effects();
    (instance, dir)
}

fn connection() -> Connection {
    runtime().block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        test_server::serve(
            listener,
            test_server::random_host_key(),
            std::env::temp_dir(),
        );
        let login = Login {
            host: "127.0.0.1".into(),
            port,
            username: "deploy".into(),
            auth: Auth::Password(Zeroizing::new(test_server::PASSWORD.into())),
            via: None,
            agent_forwarding: false,
            proxy: None,
        };
        let trust: VerifyHostKey = Box::new(|_, reply| {
            let _ = reply.send(true);
        });
        hexa_session::open(&login, trust, |_| {}).await.unwrap()
    })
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

const ALL: &[Permission] = &[Permission::Sessions, Permission::RemoteExec];

/// Clicks `exec:5:<command>`, lets the gate ask and approves Always, then
/// runs whatever it releases on the connection and hands back the results.
fn exec_approved(plugin: &mut Instance, weak: WeakConnection, command: &str) {
    let session = web1(SessionKind::Ssh);
    plugin.set_sessions(Some(5), vec![session.clone()]);
    plugin
        .call_event(Event::Click(format!("exec:5:{command}")))
        .unwrap();
    let Some(Effect::Exec {
        request,
        command,
        timeout_ms,
        ..
    }) = plugin
        .take_effects()
        .into_iter()
        .find(|e| matches!(e, Effect::Exec { .. }))
    else {
        panic!("no exec effect");
    };
    let mut gate = HostGate::default();
    assert!(matches!(
        gate.request("test", request, &session, &command, timeout_ms),
        GateDecision::Ask { .. }
    ));
    for pending in gate
        .answer(
            "test",
            Capability::RemoteExec,
            GrantKey::Host(7),
            Approval::Always,
        )
        .run
    {
        let result = runtime().block_on(run_exec(
            Some(weak.clone()),
            pending.command,
            pending.timeout_ms,
        ));
        plugin
            .call_event(exec_done_event(pending.request, result))
            .unwrap();
    }
}

#[test]
fn exec_result_reaches_plugin() {
    let (mut plugin, _dir) = plugin(ALL);
    let connection = connection();
    exec_approved(&mut plugin, connection.downgrade(), "echo hi");
    let notes = notes(&mut plugin);
    // "hi\n" as bytes.
    assert!(
        notes
            .iter()
            .any(|n| n.contains("ExecDone") && n.contains("stdout: [104, 105, 10]")),
        "{notes:?}"
    );
}

#[test]
fn closed_session_gives_error_event() {
    let (mut plugin, _dir) = plugin(ALL);
    let connection = connection();
    let weak = connection.downgrade();
    drop(connection);
    assert!(weak.upgrade().is_none());
    exec_approved(&mut plugin, weak, "echo hi");
    let notes = notes(&mut plugin);
    assert!(
        notes
            .iter()
            .any(|n| n.contains("ExecDone") && n.contains("session is closed")),
        "{notes:?}"
    );
}

#[test]
fn exec_is_logged() {
    let (mut plugin, dir) = plugin(ALL);
    let connection = connection();
    exec_approved(&mut plugin, connection.downgrade(), "echo hi");
    let log = std::fs::read_to_string(dir.path().join("plugin-test.log")).unwrap();
    assert!(log.contains("exec web-1: echo hi"), "{log}");
}

#[test]
fn local_session_cannot_exec() {
    let (mut plugin, _dir) = plugin(ALL);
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
