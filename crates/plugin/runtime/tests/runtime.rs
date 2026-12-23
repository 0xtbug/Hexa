//! The sandbox against the fixture plugins in `tests/fixtures` (rebuilt
//! with `scripts/build-plugin-fixtures`): permissions, storage, time and
//! memory limits, panics, and the compile cache.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hexa_plugin_runtime::{
    CallError, Effect, Engine, HostCtx, Instance, Level, Permission, load_component,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}.wasm"))
}

fn ctx(
    dir: &tempfile::TempDir,
    granted: &[Permission],
    kv: Option<BTreeMap<String, Vec<u8>>>,
) -> HostCtx {
    HostCtx {
        plugin_id: "test".into(),
        granted: granted.iter().copied().collect::<BTreeSet<_>>(),
        kv,
        log_path: dir.path().join("plugin-test.log"),
        local: None,
        network: Default::default(),
        programs: Vec::new(),
        files_dir: None,
        plugin_dir: None,
    }
}

fn instance(
    name: &str,
    granted: &[Permission],
    kv: Option<BTreeMap<String, Vec<u8>>>,
) -> (Instance, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::shared().unwrap();
    let (component, _) = load_component(engine, &fixture(name), &dir.path().join("cache")).unwrap();
    let instance = Instance::new(engine, &component, ctx(&dir, granted, kv)).unwrap();
    (instance, dir)
}

const ALL: &[Permission] = &[
    Permission::Commands,
    Permission::Storage,
    Permission::Decorations,
];

#[test]
fn hello_registers_and_runs_command() {
    let (mut hello, _dir) = instance("hello", ALL, Some(BTreeMap::new()));
    hello.call_init().unwrap();
    let effects = hello.take_effects();
    assert!(
        effects.iter().any(
            |e| matches!(e, Effect::Command(c) if c.id == "hello.greet" && c.title == "Say hello")
        ),
        "{effects:?}"
    );

    hello.call_run_command("hello.greet").unwrap();
    let effects = hello.take_effects();
    assert!(
        effects.contains(&Effect::Notify(Level::Info, "hello".into())),
        "{effects:?}"
    );
    assert!(
        effects.contains(&Effect::KvSet("count".into(), Some(b"1".to_vec()))),
        "{effects:?}"
    );

    hello.call_run_command("hello.greet").unwrap();
    assert!(
        hello
            .take_effects()
            .contains(&Effect::KvSet("count".into(), Some(b"2".to_vec())))
    );
}

#[test]
fn denied_permission_returns_error() {
    let (mut hello, _dir) = instance("hello", &[], Some(BTreeMap::new()));
    match hello.call_init() {
        Err(CallError::Plugin(msg)) => assert!(msg.contains("commands"), "{msg}"),
        other => panic!("expected a plugin error, got {other:?}"),
    }
}

#[test]
fn locked_storage_get_none_set_errors() {
    let (mut hello, _dir) = instance("hello", ALL, None);
    hello.call_init().unwrap();
    match hello.call_run_command("hello.greet") {
        Err(CallError::Plugin(msg)) => assert!(msg.contains("locked"), "{msg}"),
        other => panic!("expected a plugin error, got {other:?}"),
    }
}

#[test]
fn kv_cap_is_one_megabyte() {
    let (mut hello, _dir) = instance("hello", ALL, Some(BTreeMap::new()));
    hello.call_init().unwrap();
    hello.call_run_command("hello.fill-a").unwrap();
    // 2 x 600 000 bytes is over 1 048 576.
    assert!(matches!(
        hello.call_run_command("hello.fill-b"),
        Err(CallError::Plugin(_))
    ));
    // Replacing a key counts only its new size.
    hello.call_run_command("hello.fill-a").unwrap();
}

#[test]
fn spin_init_is_stopped_within_budget() {
    let (mut spin, _dir) = instance("spin", ALL, Some(BTreeMap::new()));
    let started = Instant::now();
    let result = spin.call_init();
    assert!(matches!(result, Err(CallError::Trap(_))), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn hog_is_stopped_by_memory_cap() {
    let (mut hog, _dir) = instance("hog", ALL, Some(BTreeMap::new()));
    assert!(matches!(hog.call_init(), Err(CallError::Trap(_))));
    assert!(
        hog.memory_bytes() <= 64 * 1024 * 1024,
        "{}",
        hog.memory_bytes()
    );
}

#[test]
fn panic_is_an_error_not_a_crash() {
    let (mut panics, _dir) = instance("panic", ALL, Some(BTreeMap::new()));
    panics.call_init().unwrap();
    assert!(matches!(
        panics.call_run_command("x"),
        Err(CallError::Trap(_))
    ));
}

#[test]
fn plugin_log_lines_reach_the_log_file() {
    let (mut panics, dir) = instance("panic", ALL, Some(BTreeMap::new()));
    panics.call_init().unwrap();
    let _ = panics.call_run_command("x");
    let log = std::fs::read_to_string(dir.path().join("plugin-test.log")).unwrap();
    assert!(log.contains("boom in x"), "{log}");
}

#[test]
fn cache_is_reused() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let engine = Engine::shared().unwrap();
    let (_, hash) = load_component(engine, &fixture("hello"), &cache).unwrap();
    assert_eq!(hash.len(), 64);
    let files = || {
        std::fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>()
    };
    let first = files();
    assert_eq!(first.len(), 1);
    let modified = std::fs::metadata(&first[0]).unwrap().modified().unwrap();
    load_component(engine, &fixture("hello"), &cache).unwrap();
    assert_eq!(files(), first);
    assert_eq!(
        std::fs::metadata(&first[0]).unwrap().modified().unwrap(),
        modified
    );
}

#[test]
fn corrupt_cache_recompiles() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let engine = Engine::shared().unwrap();
    load_component(engine, &fixture("hello"), &cache).unwrap();
    let file = std::fs::read_dir(&cache)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(&file, b"0123456789").unwrap();
    let (component, _) = load_component(engine, &fixture("hello"), &cache).unwrap();
    let mut hello =
        Instance::new(engine, &component, ctx(&dir, ALL, Some(BTreeMap::new()))).unwrap();
    hello.call_init().unwrap();
    assert!(std::fs::metadata(&file).unwrap().len() > 10);
}
