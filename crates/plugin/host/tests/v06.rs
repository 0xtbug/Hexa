//! The 0.6 changes through a real host: local shells and serial ports ask
//! per session, and a plugin keeps several panels.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::{ID, full_rig, rig, ui_rig, web};
use gpui_kit::TestAppContext;
use hexa_plugin_host::{Capability, GrantKey, PluginHostEvent, SessionInfo, SessionKind};

fn local(id: u64) -> SessionInfo {
    SessionInfo {
        id,
        kind: SessionKind::Local,
        host_id: None,
        label: "PowerShell".into(),
        connected: true,
    }
}

#[gpui_kit::test]
fn a_local_shell_asks_per_session(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.host.update(cx, |host, _| {
        host.set_sessions(Some(9), vec![web(7), local(9)], HashMap::new());
    });
    rig.click(cx, "watch:9");
    let PluginHostEvent::ApproveHost {
        capability,
        key,
        kind,
        host_label,
        ..
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ApproveHost { .. }))
    else {
        unreachable!()
    };
    assert_eq!(capability, Capability::TerminalRead);
    assert_eq!(key, GrantKey::Session(9));
    assert_eq!(kind, SessionKind::Local);
    assert_eq!(host_label, "PowerShell");
}

#[gpui_kit::test]
fn typing_into_a_serial_port_asks_too(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    let serial = SessionInfo {
        kind: SessionKind::Serial,
        label: "COM3".into(),
        ..local(11)
    };
    rig.host.update(cx, |host, _| {
        host.set_sessions(Some(11), vec![web(7), serial], HashMap::new());
    });
    rig.click(cx, "input:11:AT\r");
    let PluginHostEvent::ApproveHost { kind, key, .. } =
        rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ApproveHost { .. }))
    else {
        unreachable!()
    };
    assert_eq!((kind, key), (SessionKind::Serial, GrantKey::Session(11)));
}

fn panel_ids(rig: &common::Rig, cx: &mut TestAppContext) -> Vec<String> {
    rig.host.read_with(cx, |host, _| {
        host.ui()
            .panels()
            .into_iter()
            .filter(|(plugin, _)| plugin == ID)
            .map(|(_, p)| p.id)
            .collect()
    })
}

#[gpui_kit::test]
fn a_plugin_keeps_several_panels(cx: &mut TestAppContext) {
    let rig = ui_rig(cx);
    rig.click(cx, "panel-id:disks");
    rig.click(cx, "panel-id:logs");
    rig.wait_note(cx, "panel-id Ok(())");
    for _ in 0..100 {
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        if panel_ids(&rig, cx).len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(panel_ids(&rig, cx), ["disks", "logs"]);
    rig.click(cx, "panel-clear:disks");
    for _ in 0..100 {
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        if panel_ids(&rig, cx).len() == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(panel_ids(&rig, cx), ["logs"]);
}
