//! Servers a plugin's user approves (`network-ask`): Hexa reads the
//! server's certificate, asks, pins the key, and refuses a changed one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::sync::{Arc, Mutex};

use common::{ID, Rig, ask_rig};
use gpui_kit::TestAppContext;
use hexa_plugin_host::{FetchResponse, PluginHostEvent, Probe};

/// Fakes the network: every probe finds the key `sha256//p`, every request
/// answers 200, and both are recorded.
/// What the fakes saw, one line each.
type Seen = Arc<Mutex<Vec<String>>>;

fn fake(rig: &Rig, cx: &mut TestAppContext) -> (Seen, Seen) {
    let probes = Arc::new(Mutex::new(Vec::new()));
    let fetches = Arc::new(Mutex::new(Vec::new()));
    let (p, f) = (probes.clone(), fetches.clone());
    rig.host.update(cx, |host, _| {
        host.set_prober(Arc::new(move |origin: &str| {
            p.lock().unwrap().push(origin.to_string());
            if origin.starts_with("down") {
                return Err(format!("couldn't reach {origin}: timed out"));
            }
            Ok(Probe {
                pin: "sha256//p".into(),
                fingerprint: "AA:BB".into(),
            })
        }));
        host.set_fetcher(Arc::new(move |fetch| {
            f.lock()
                .unwrap()
                .push(format!("{} {:?}", fetch.url, fetch.pin));
            Ok(FetchResponse {
                status: 200,
                ..FetchResponse::default()
            })
        }));
    });
    (probes, fetches)
}

fn asked(rig: &Rig, cx: &mut TestAppContext) -> (String, String) {
    let PluginHostEvent::ApproveServer {
        plugin_id,
        origin,
        fingerprint,
        ..
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ApproveServer { .. }))
    else {
        unreachable!()
    };
    assert_eq!(plugin_id, ID);
    (origin, fingerprint)
}

#[gpui_kit::test]
fn an_allowed_server_is_pinned_and_remembered(cx: &mut TestAppContext) {
    let rig = ask_rig(cx);
    let (probes, fetches) = fake(&rig, cx);
    rig.click(cx, "fetch:GET:https://192.168.1.10:8006/a");
    let (origin, fingerprint) = asked(&rig, cx);
    assert_eq!(
        (origin.as_str(), fingerprint.as_str()),
        ("192.168.1.10:8006", "AA:BB")
    );
    assert!(fetches.lock().unwrap().is_empty(), "waits for the answer");
    rig.host
        .update(cx, |host, _| host.answer_server(ID, &origin, true));
    rig.wait_note(cx, "status: 200");
    let grants = rig.store.net_grants(ID).unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(
        (grants[0].origin.as_str(), grants[0].pin.as_str()),
        ("192.168.1.10:8006", "sha256//p")
    );

    rig.events.borrow_mut().clear();
    rig.click(cx, "fetch:GET:https://192.168.1.10:8006/b");
    rig.wait_note(cx, "status: 200");
    assert!(
        !rig.saw(|e| matches!(e, PluginHostEvent::ApproveServer { .. })),
        "asked once"
    );
    assert_eq!(*probes.lock().unwrap(), ["192.168.1.10:8006"]);
    assert_eq!(
        *fetches.lock().unwrap(),
        [
            "https://192.168.1.10:8006/a Some(\"sha256//p\")",
            "https://192.168.1.10:8006/b Some(\"sha256//p\")"
        ]
    );
}

#[gpui_kit::test]
fn a_denied_server_fails_until_restart(cx: &mut TestAppContext) {
    let rig = ask_rig(cx);
    let (probes, fetches) = fake(&rig, cx);
    rig.click(cx, "fetch:GET:https://pve.lan/a");
    let (origin, _) = asked(&rig, cx);
    rig.host
        .update(cx, |host, _| host.answer_server(ID, &origin, false));
    rig.wait_note(cx, "denied access to pve.lan:443");
    rig.events.borrow_mut().clear();
    rig.click(cx, "fetch:GET:https://pve.lan/b");
    rig.wait_note(cx, "denied access to pve.lan:443");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveServer { .. })));
    assert_eq!(probes.lock().unwrap().len(), 1);
    assert!(fetches.lock().unwrap().is_empty());
    assert!(rig.store.net_grants(ID).unwrap().is_empty());
}

#[gpui_kit::test]
fn an_unreachable_server_fails_without_asking(cx: &mut TestAppContext) {
    let rig = ask_rig(cx);
    let _ = fake(&rig, cx);
    rig.click(cx, "fetch:GET:https://down.lan/a");
    rig.wait_note(cx, "couldn't reach down.lan:443");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveServer { .. })));
}

#[gpui_kit::test]
fn a_revoked_server_asks_again(cx: &mut TestAppContext) {
    let rig = ask_rig(cx);
    let (probes, _) = fake(&rig, cx);
    rig.click(cx, "fetch:GET:https://pve.lan/a");
    let (origin, _) = asked(&rig, cx);
    rig.host
        .update(cx, |host, _| host.answer_server(ID, &origin, true));
    rig.wait_note(cx, "status: 200");
    let grants = rig.host.read_with(cx, |host, _| host.server_grants(ID));
    assert_eq!(grants.len(), 1);
    rig.host
        .update(cx, |host, cx| host.revoke_server(ID, grants[0].id, cx));
    rig.events.borrow_mut().clear();
    rig.click(cx, "fetch:GET:https://pve.lan/b");
    asked(&rig, cx);
    assert_eq!(probes.lock().unwrap().len(), 2);
}
