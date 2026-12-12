//! `hosts.sync` through a real host: the app gets the entries and the
//! plugin gets the summary back.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use gpui_kit::TestAppContext;
use hexa_plugin_host::{PluginHostEvent, SyncSummary};

#[gpui_kit::test]
fn sync_round_trip(cx: &mut TestAppContext) {
    let rig = common::rig(cx);
    rig.click(cx, "sync");
    let PluginHostEvent::SyncHosts {
        plugin_id,
        request,
        group,
        via,
        entries,
        ..
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::SyncHosts { .. }))
    else {
        unreachable!()
    };
    assert_eq!(plugin_id, common::ID);
    assert_eq!(group, "Lab");
    assert_eq!(via, Some(5));
    assert_eq!(entries.len(), 2);
    let summary = SyncSummary {
        added: 2,
        updated: 0,
        removed: 0,
    };
    rig.host.update(cx, |host, _| {
        host.answer_sync(common::ID, request, Ok(summary))
    });
    rig.wait_note(cx, "Synced((");
    rig.wait_note(cx, "added: 2");
}
