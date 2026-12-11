//! Plugin API 0.2 next to 0.1: both worlds load, events reach 0.2 plugins,
//! and the new permissions parse.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use hexa_plugin_runtime::{
    ApiVersion, Effect, Engine, Event, HostCtx, Instance, Level, LocalSource, LocalStats, Manifest,
    Permission, Risk, load_component,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}.wasm"))
}

fn instance(name: &str, api: ApiVersion, granted: &[Permission]) -> (Instance, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::shared().unwrap();
    let (component, _) = load_component(engine, &fixture(name), &dir.path().join("cache")).unwrap();
    let ctx = HostCtx {
        plugin_id: "test".into(),
        api,
        granted: granted.iter().copied().collect::<BTreeSet<_>>(),
        kv: Some(BTreeMap::new()),
        log_path: dir.path().join("plugin-test.log"),
        local: Some(Arc::new(Fixed)),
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
fn v01_hello_still_runs() {
    let (mut hello, _dir) = instance("hello", ApiVersion::V0_1, &[Permission::Commands]);
    hello.call_init().unwrap();
    let effects = hello.take_effects();
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Command(c) if c.id == "hello.greet"))
    );
    hello.call_event(Event::Timer(1)).unwrap();
    assert!(hello.take_effects().is_empty());
}

#[test]
fn v02_event_reaches_plugin() {
    let (mut plugin, _dir) = instance("events", ApiVersion::V0_2, &[]);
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
fn manifest_accepts_both_apis() {
    assert_eq!(
        Manifest::parse(&manifest("0.1")).unwrap().api,
        ApiVersion::V0_1
    );
    assert_eq!(
        Manifest::parse(&manifest("0.2")).unwrap().api,
        ApiVersion::V0_2
    );
    let err = Manifest::parse(&manifest("0.3")).unwrap_err();
    assert!(format!("{err:#}").contains("0.3"), "{err:#}");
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
    let (mut plugin, _dir) = instance("events", ApiVersion::V0_2, &[]);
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
    let (mut plugin, _dir) = instance("events", ApiVersion::V0_2, &[Permission::Ui]);
    plugin.call_init().unwrap();
    plugin.take_effects();
    plugin.call_event(Event::Click("status".into())).unwrap();
    let effects = plugin.take_effects();
    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::Status(0, Some(item)) if item.text == "hello" && item.opens_panel
        )),
        "{effects:?}"
    );
}

#[test]
fn slot_3_is_rejected() {
    let (mut plugin, _dir) = instance("events", ApiVersion::V0_2, &[Permission::Ui]);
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
    let (mut plugin, _dir) = instance("events", ApiVersion::V0_2, &[]);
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
    let (mut plugin, _dir) = instance("events", ApiVersion::V0_2, &[Permission::LocalStats]);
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
