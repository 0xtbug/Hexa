//! The 0.5 calls through a real host: typing into terminals, listing hosts,
//! HTTP, files and password requests.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::sync::{Arc, Mutex, mpsc};

use common::{ID, full_rig};
use gpui_kit::TestAppContext;
use hexa_plugin_host::{Approval, Capability, FetchResponse, GrantKey, PluginHostEvent};

fn approve_input(rig: &common::Rig, cx: &mut TestAppContext, approval: Approval) {
    let PluginHostEvent::ApproveHost {
        capability, key, ..
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ApproveHost { .. }))
    else {
        unreachable!()
    };
    assert_eq!(capability, Capability::TerminalWrite);
    assert_eq!(key, GrantKey::Host(3));
    rig.host.update(cx, |host, _| {
        host.answer_host(ID, capability, key, approval)
    });
}

#[gpui_kit::test]
fn input_asks_then_goes_to_the_app(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    rig.click(cx, "input:7:uptime\r");
    approve_input(&rig, cx, Approval::Once);
    let PluginHostEvent::SendInput {
        plugin_id,
        request,
        session,
        text,
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::SendInput { .. }))
    else {
        unreachable!()
    };
    assert_eq!(
        (plugin_id.as_str(), session, text.as_str()),
        (ID, 7, "uptime\r")
    );
    rig.host
        .update(cx, |host, _| host.answer_input(ID, request, Ok(())));
    rig.wait_note(cx, &format!("InputSent(({request}, Ok(())))"));
}

#[gpui_kit::test]
fn input_denied_never_reaches_the_app(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    rig.click(cx, "input:7:rm -rf /\r");
    approve_input(&rig, cx, Approval::Deny);
    rig.wait_note(cx, "denied by the user");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::SendInput { .. })));
}

#[gpui_kit::test]
fn hosts_list_gives_saved_hosts_without_credentials(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    let mut web = hexa_store::Host {
        label: "web-1".into(),
        address: "10.1.1.1".into(),
        port: 2222,
        username: Some("deploy".into()),
        tags: vec!["prod".into()],
        ..hexa_store::Host::default()
    };
    rig.store.save_host(&mut web).unwrap();
    rig.click(cx, "hosts-list");
    rig.wait_note(cx, "label: \"web-1\", address: \"10.1.1.1\", port: 2222");
    rig.wait_note(cx, "username: Some(\"deploy\")");
}

#[gpui_kit::test]
fn fetch_runs_on_the_fetcher_and_answers(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    rig.host.update(cx, |host, _| {
        host.set_fetcher(Arc::new(move |fetch| {
            log.lock().unwrap().push(fetch.url.clone());
            Ok(FetchResponse {
                status: 200,
                headers: vec![("content-type".into(), "text/plain".into())],
                body: b"pong".to_vec(),
            })
        }));
    });
    rig.click(cx, "fetch:GET:https://api.example.com/ping");
    rig.wait_note(cx, "status: 200");
    rig.wait_note(cx, "body: [112, 111, 110, 103]");
    assert_eq!(*seen.lock().unwrap(), ["https://api.example.com/ping"]);
}

#[gpui_kit::test]
fn fetch_keeps_four_in_flight(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    let (release, wait) = mpsc::channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    rig.host.update(cx, |host, _| {
        host.set_fetcher(Arc::new(move |_| {
            let _ = wait.lock().unwrap().recv();
            Ok(FetchResponse::default())
        }));
    });
    for _ in 0..5 {
        rig.click(cx, "fetch:GET:https://api.example.com/slow");
    }
    rig.wait_note(cx, "4 requests at a time");
    for _ in 0..4 {
        release.send(()).unwrap();
    }
    rig.wait_note(cx, "status: 0");
}

#[gpui_kit::test]
fn pickers_go_to_the_app_and_answer(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    rig.click(cx, "pick-open");
    let PluginHostEvent::PickOpen { request, title, .. } =
        rig.wait_for(cx, |e| matches!(e, PluginHostEvent::PickOpen { .. }))
    else {
        unreachable!()
    };
    assert_eq!(title, "Pick one");
    rig.host.update(cx, |host, _| {
        host.answer_pick_open(ID, request, Ok(("a.txt".into(), b"hi".to_vec())));
    });
    rig.wait_note(cx, "name: \"a.txt\"");

    rig.click(cx, "pick-save");
    let PluginHostEvent::PickSave {
        request,
        name,
        data,
        ..
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::PickSave { .. }))
    else {
        unreachable!()
    };
    assert_eq!((name.as_str(), data.as_slice()), ("out.txt", &b"hello"[..]));
    rig.host.update(cx, |host, _| {
        host.answer_pick_save(ID, request, Err("cancelled".into()));
    });
    rig.wait_note(cx, "FileSaved");
}

#[gpui_kit::test]
fn password_request_names_the_host(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    let mut db = hexa_store::Host {
        label: "db-1".into(),
        address: "10.2.2.2".into(),
        ..hexa_store::Host::default()
    };
    rig.store.save_host(&mut db).unwrap();
    rig.click(cx, &format!("secret:{}:backup the database", db.id));
    let PluginHostEvent::RequestPassword {
        plugin_name,
        request,
        host_id,
        host_label,
        reason,
        ..
    } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::RequestPassword { .. }))
    else {
        unreachable!()
    };
    assert_eq!(plugin_name, "Events");
    assert_eq!((host_id, host_label.as_str()), (db.id, "db-1"));
    assert_eq!(reason, "backup the database");
    rig.host.update(cx, |host, _| {
        host.answer_credential(ID, request, Ok(("root".into(), "s3cret")));
    });
    rig.wait_note(cx, "username: \"root\"");

    rig.click(cx, "secret:999:nothing");
    rig.wait_note(cx, "no saved host 999");
}

#[gpui_kit::test]
fn plugin_files_go_with_the_plugin(cx: &mut TestAppContext) {
    let rig = full_rig(cx);
    rig.click(cx, "file-write:keep.txt:data");
    rig.wait_note(cx, "file-write Ok(())");
    let file = rig.data.join("plugin-data").join(ID).join("keep.txt");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "data");
    rig.host.update(cx, |host, cx| host.remove(ID, cx)).unwrap();
    assert!(!file.exists());
}
