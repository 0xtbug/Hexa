//! The 0.7 calls at the sandbox's edge: permissions and what is refused
//! before the host hears of it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hexa_plugin_runtime::{
    Effect, Engine, HostCtx, Instance, NetworkRules, Permission, SessionInfo, SessionKind, SftpOp,
    load_component,
};

/// The `events` fixture with SSH session 5 and local session 6.
fn plugin(granted: &[Permission]) -> (Instance, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::shared().unwrap();
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/events.wasm");
    let (component, _) = load_component(engine, &wasm, &dir.path().join("cache")).unwrap();
    let ctx = HostCtx {
        plugin_id: "test".into(),
        granted: granted.iter().copied().collect::<BTreeSet<_>>(),
        kv: Some(BTreeMap::new()),
        log_path: dir.path().join("plugin-test.log"),
        local: None,
        network: NetworkRules::default(),
        programs: Vec::new(),
        files_dir: None,
        plugin_dir: None,
    };
    let mut instance = Instance::new(engine, &component, ctx).unwrap();
    let session = |id, kind| SessionInfo {
        id,
        kind,
        host_id: Some(3),
        label: "web".into(),
        connected: true,
    };
    instance.set_sessions(
        Some(5),
        vec![session(5, SessionKind::Ssh), session(6, SessionKind::Local)],
    );
    (instance, dir)
}

/// What the click made: the call's own result, and its other effects.
fn click(plugin: &mut Instance, widget: &str) -> (String, Vec<Effect>) {
    let event = hexa_plugin_runtime::Event::Click(widget.into());
    plugin.call_event(event).unwrap();
    let mut said = String::new();
    let mut rest = Vec::new();
    for effect in plugin.take_effects() {
        match effect {
            Effect::Notify(_, text) if text.starts_with("Event::") => {}
            Effect::Notify(_, text) => said = text,
            other => rest.push(other),
        }
    }
    (said, rest)
}

#[test]
fn each_call_needs_its_permission() {
    let (mut plugin, _dir) = plugin(&[Permission::Sessions]);
    for widget in [
        "sftp:list:5:/",
        "sftp:stat:5:/a",
        "sftp:read:5:/a",
        "sftp:write:5:/a:x",
        "sftp:mkdir:5:/a",
        "sftp:rename:5:/a:/b",
        "sftp:remove:5:/a",
        "sftp:chmod:5:/a:600",
        "forward:list",
        "forward:start:1",
        "forward:stop:1",
        "forward:create:3:80",
        "snippet:list",
        "snippet:save:-:a:b",
        "snippet:remove:1",
        "command:ctrl-alt-g",
    ] {
        let (said, effects) = click(&mut plugin, widget);
        assert!(said.contains("Err("), "{widget}: {said}");
        assert!(effects.is_empty(), "{widget}: {effects:?}");
    }
}

#[test]
fn reading_files_does_not_allow_changing_them() {
    let (mut plugin, _dir) = plugin(&[Permission::Sessions, Permission::SftpRead]);
    let (said, effects) = click(&mut plugin, "sftp:read:5:/etc/motd");
    assert!(said.contains("Ok("), "{said}");
    assert!(matches!(
        &effects[..],
        [Effect::Sftp { session: 5, op: SftpOp::Read { path }, .. }] if path == "/etc/motd"
    ));
    let (said, effects) = click(&mut plugin, "sftp:remove:5:/etc/motd");
    assert!(said.contains("Err(") && effects.is_empty(), "{said}");
}

#[test]
fn bad_input_stops_at_the_sandbox() {
    let (mut plugin, _dir) = plugin(&[
        Permission::Sessions,
        Permission::Commands,
        Permission::SftpRead,
        Permission::SftpWrite,
        Permission::Forwards,
        Permission::SnippetsWrite,
    ]);
    for (widget, why) in [
        ("sftp:read:6:/a", "only available on SSH"),
        ("sftp:read:99:/a", "Err("),
        ("sftp:read:5:", "path is empty"),
        ("sftp:write-big:5:/a", "at most 8 MB"),
        ("sftp:chmod:5:/a:77777", "permission bits"),
        ("forward:create:3:0", "bind port"),
        ("snippet:save:-::x", "name"),
        ("snippet:save:-:a:", "empty"),
        ("command:ctrl-c", "two different modifiers"),
    ] {
        let (said, effects) = click(&mut plugin, widget);
        assert!(said.contains(why), "{widget}: {said}");
        assert!(effects.is_empty(), "{widget}: {effects:?}");
    }
}

#[test]
fn a_shortcut_comes_through_in_one_spelling() {
    let (mut plugin, _dir) = plugin(&[Permission::Commands]);
    let (_, effects) = click(&mut plugin, "command:Alt-Ctrl-G");
    let Some(Effect::Command(spec)) = effects.first() else {
        panic!("{effects:?}")
    };
    assert_eq!(spec.shortcut.as_deref(), Some("ctrl-alt-g"));
}
