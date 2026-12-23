//! Plugins on their own threads: effects come back over a channel, and a
//! plugin that hangs or crashes never holds up the others.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hexa_plugin_host::{Effect, HostCtx, Level, Permission, Request, Status, Worker};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../runtime/tests/fixtures/{name}.wasm"))
}

fn spawn(name: &str, dir: &tempfile::TempDir, kv: Option<BTreeMap<String, Vec<u8>>>) -> Worker {
    let ctx = HostCtx {
        plugin_id: name.into(),
        granted: BTreeSet::from([Permission::Commands, Permission::Storage]),
        kv,
        log_path: dir.path().join(format!("plugin-{name}.log")),
        local: None,
        network: Default::default(),
        programs: Vec::new(),
        files_dir: None,
        plugin_dir: None,
    };
    Worker::spawn(
        name.into(),
        name.to_uppercase(),
        fixture(name),
        ctx,
        dir.path().join("cache"),
    )
}

/// Collects effects until one matches or two seconds pass.
fn wait_for(worker: &Worker, want: impl Fn(&Effect) -> bool) -> Vec<Effect> {
    let started = Instant::now();
    let mut seen = Vec::new();
    while started.elapsed() < Duration::from_secs(2) {
        seen.extend(worker.drain());
        if seen.iter().any(&want) {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("not seen in 2 s; got {seen:?}");
}

fn wait_status(worker: &Worker, want: impl Fn(&Status) -> bool) -> Status {
    let started = Instant::now();
    loop {
        let status = worker.status();
        if want(&status) || started.elapsed() > Duration::from_secs(3) {
            return status;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn worker_runs_hello_and_reports_effects() {
    let dir = tempfile::tempdir().unwrap();
    let hello = spawn("hello", &dir, Some(BTreeMap::new()));
    wait_for(
        &hello,
        |e| matches!(e, Effect::Command(c) if c.id == "hello.greet"),
    );
    assert_eq!(
        wait_status(&hello, |s| *s == Status::Running),
        Status::Running
    );
    hello.send(Request::RunCommand("hello.greet".into()));
    wait_for(&hello, |e| {
        *e == Effect::Notify(Level::Info, "hello".into())
    });
    assert!(hello.stats().memory > 0);
}

#[test]
fn init_timeout_marks_crashed_and_other_plugin_still_runs() {
    let dir = tempfile::tempdir().unwrap();
    let spin = spawn("spin", &dir, Some(BTreeMap::new()));
    let hello = spawn("hello", &dir, Some(BTreeMap::new()));
    hello.send(Request::RunCommand("hello.greet".into()));
    wait_for(&hello, |e| {
        *e == Effect::Notify(Level::Info, "hello".into())
    });
    match wait_status(&spin, |s| matches!(s, Status::Crashed(_))) {
        Status::Crashed(reason) => assert!(reason.contains("1000 ms"), "{reason}"),
        other => panic!("spin is {other:?}"),
    }
}

#[test]
fn call_after_crash_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let panics = spawn("panic", &dir, Some(BTreeMap::new()));
    panics.send(Request::RunCommand("x".into()));
    assert!(matches!(
        wait_status(&panics, |s| matches!(s, Status::Crashed(_))),
        Status::Crashed(_)
    ));
    panics.drain();
    panics.send(Request::RunCommand("x".into()));
    std::thread::sleep(Duration::from_millis(200));
    assert!(panics.drain().is_empty());
}

#[test]
fn plugin_error_becomes_an_error_notification() {
    let dir = tempfile::tempdir().unwrap();
    let hello = spawn("hello", &dir, Some(BTreeMap::new()));
    hello.send(Request::RunCommand("nope".into()));
    wait_for(
        &hello,
        |e| matches!(e, Effect::Notify(Level::Error, text) if text.starts_with("HELLO: ") && text.contains("nope")),
    );
    assert_eq!(hello.status(), Status::Running);
}

#[test]
fn storage_reloads_after_unlock() {
    let dir = tempfile::tempdir().unwrap();
    let hello = spawn("hello", &dir, None);
    hello.send(Request::RunCommand("hello.greet".into()));
    wait_for(
        &hello,
        |e| matches!(e, Effect::Notify(Level::Error, text) if text.contains("locked")),
    );
    hello.send(Request::KvUnlocked(BTreeMap::from([(
        "count".to_string(),
        b"4".to_vec(),
    )])));
    hello.send(Request::RunCommand("hello.greet".into()));
    wait_for(&hello, |e| {
        *e == Effect::KvSet("count".into(), Some(b"5".to_vec()))
    });
}

#[test]
fn interval_timer_delivers_events() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = HostCtx {
        plugin_id: "events".into(),
        granted: BTreeSet::new(),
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
        "EVENTS".into(),
        fixture("events"),
        ctx,
        dir.path().join("cache"),
    );
    // Count from when init has run: compiling the plugin first can take
    // most of a second on a busy machine.
    assert_eq!(
        wait_status(&worker, |s| *s == Status::Running),
        Status::Running
    );
    std::thread::sleep(Duration::from_millis(1200));
    let timers = worker
        .drain()
        .into_iter()
        .filter(|e| matches!(e, Effect::Notify(Level::Info, text) if text.contains("Timer")))
        .count();
    assert!(timers >= 3, "only {timers} timer events");
}
