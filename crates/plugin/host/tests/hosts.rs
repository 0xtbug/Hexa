//! `hosts.sync` through a real host: the host writes the plugin's group to
//! the store itself, so the answer never waits on a window.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use gpui_kit::TestAppContext;
use hexa_plugin_host::PluginHostEvent;

#[gpui_kit::test]
fn sync_writes_hosts_and_answers(cx: &mut TestAppContext) {
    let rig = common::rig(cx);
    rig.click(cx, "sync");
    // No window answers anything here.
    rig.wait_note(cx, "added: 2, updated: 0, removed: 0");
    let PluginHostEvent::HostsSynced {
        plugin_name,
        summary,
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::HostsSynced { .. }))
    else {
        unreachable!()
    };
    assert_eq!(plugin_name, "Events");
    assert_eq!(summary.added, 2);
    let group = rig
        .store
        .groups()
        .unwrap()
        .into_iter()
        .find(|g| g.name == "Lab")
        .unwrap();
    let hosts: Vec<_> = rig
        .store
        .hosts()
        .unwrap()
        .into_iter()
        .filter(|h| h.group_id == Some(group.id))
        .collect();
    assert_eq!(hosts.len(), 2);
    // Session 5 isn't open, so no jump host.
    assert!(hosts.iter().all(|h| h.jump_host_id.is_none()));
    assert!(hosts.iter().any(|h| h.label.chars().count() == 200));
}

#[gpui_kit::test]
fn sync_through_session_uses_its_host_as_jump(cx: &mut TestAppContext) {
    let rig = common::rig(cx);
    let mut node = hexa_store::Host {
        label: "pve".into(),
        address: "10.0.0.2".into(),
        ..hexa_store::Host::default()
    };
    rig.store.save_host(&mut node).unwrap();
    let mut session = common::web(5);
    session.host_id = Some(node.id);
    rig.host.update(cx, |host, _| {
        host.set_sessions(Some(5), vec![session], Default::default());
    });
    rig.click(cx, "sync");
    rig.wait_note(cx, "added: 2");
    let synced: Vec<_> = rig
        .store
        .hosts()
        .unwrap()
        .into_iter()
        .filter(|h| h.id != node.id)
        .collect();
    assert_eq!(synced.len(), 2);
    assert!(synced.iter().all(|h| h.jump_host_id == Some(node.id)));
}
