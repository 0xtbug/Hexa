//! The 0.8 calls through a real host: sockets to local TCP, TLS and
//! WebSocket servers, saved hosts, sessions, tabs, menus and messages.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::{ID, Rig, reach_rig, web};
use futures::{SinkExt as _, StreamExt as _};
use gpui_kit::TestAppContext;
use hexa_plugin_host::{
    Approval, Capability, GrantKey, MenuPick, MenuPlace, PLAIN_PIN, PluginHostEvent,
    probe_from_certs, tls_probe,
};
use hexa_session::runtime;
use hexa_store::Host;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

const PEM: &str = include_str!("fixtures/test-server.pem");
const KEY: &str = include_str!("fixtures/test-server.key");
const OTHER_PEM: &str = include_str!("fixtures/test-other.pem");
const OTHER_KEY: &str = include_str!("fixtures/test-other.key");

async fn listen(port: u16) -> TcpListener {
    TcpListener::bind(("127.0.0.1", port)).await.unwrap()
}

/// Sends back what it gets, until it gets `bye`.
async fn echo(mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin) {
    let mut buffer = [0; 1024];
    while let Ok(n) = stream.read(&mut buffer).await {
        if n == 0 || &buffer[..n] == b"bye" {
            break;
        }
        stream.write_all(&buffer[..n]).await.unwrap();
        stream.flush().await.unwrap();
    }
    let _ = stream.shutdown().await;
}

fn tcp_echo() -> u16 {
    let listener = runtime().block_on(listen(0));
    let port = listener.local_addr().unwrap().port();
    runtime().spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(echo(stream));
        }
    });
    port
}

/// An echo server over TLS with this certificate; port 0 picks one. Drop
/// the sender to stop it.
fn tls_echo(port: u16, pem: &str, key: &str) -> (u16, tokio::sync::oneshot::Sender<()>) {
    let certs = vec![CertificateDer::from_pem_slice(pem.as_bytes()).unwrap()];
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).unwrap();
    #[allow(deprecated, reason = "the provider sockets.rs uses")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = runtime().block_on(listen(port));
    let port = listener.local_addr().unwrap().port();
    let (stop, mut stopped) = tokio::sync::oneshot::channel();
    runtime().spawn(async move {
        loop {
            let stream = tokio::select! {
                Ok((stream, _)) = listener.accept() => stream,
                _ = &mut stopped => return,
            };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    echo(stream).await;
                }
            });
        }
    });
    (port, stop)
}

/// A WebSocket server that echoes, and closes with code 1011 on `bye`.
fn ws_echo() -> u16 {
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    let listener = runtime().block_on(listen(0));
    let port = listener.local_addr().unwrap().port();
    runtime().spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut web = tokio_tungstenite::accept_async(stream).await.unwrap();
                while let Some(Ok(message)) = web.next().await {
                    if matches!(&message, Message::Text(text) if text.as_str() == "bye") {
                        let frame = CloseFrame {
                            code: CloseCode::Error,
                            reason: "going down".into(),
                        };
                        let _ = web.close(Some(frame)).await;
                    } else if message.is_text() || message.is_binary() {
                        web.send(message).await.unwrap();
                    }
                }
            });
        }
    });
    port
}

fn clear(rig: &Rig) {
    rig.events.borrow_mut().clear();
}

/// Clicks and waits for the notification that holds `want`.
fn ask(rig: &Rig, cx: &mut TestAppContext, widget: &str, want: &str) {
    clear(rig);
    rig.click(cx, widget);
    rig.wait_note(cx, want);
}

/// Connects and returns the socket's id, as the plugin was told.
fn connect(rig: &Rig, cx: &mut TestAppContext, url: &str) -> u32 {
    clear(rig);
    rig.click(cx, &format!("socket:connect:{url}"));
    let said = rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::Notify(_, text) if text.starts_with("socket Ok(")),
    );
    let PluginHostEvent::Notify(_, text) = said else {
        unreachable!()
    };
    text["socket Ok(".len()..]
        .trim_end_matches(')')
        .parse()
        .unwrap()
}

/// Waits for the server dialog and answers it; returns the fingerprint.
fn server(rig: &Rig, cx: &mut TestAppContext, origin: &str, allow: bool) -> String {
    let asked = rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::ApproveServer { origin: o, .. } if o == origin),
    );
    let PluginHostEvent::ApproveServer { fingerprint, .. } = asked else {
        unreachable!()
    };
    clear(rig);
    rig.host
        .update(cx, |host, _| host.answer_server(ID, origin, allow));
    fingerprint
}

#[gpui_kit::test]
fn a_plain_tcp_socket_is_asked_about_and_talks(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    let port = tcp_echo();
    let (url, origin) = (
        format!("tcp://127.0.0.1:{port}"),
        format!("tcp://127.0.0.1:{port}"),
    );
    let id = connect(&rig, cx, &url);
    assert_eq!(server(&rig, cx, &origin, true), "", "nothing to compare");
    rig.wait_note(cx, "SocketOpened");
    ask(
        &rig,
        cx,
        &format!("socket:binary:{id}:ab"),
        "Binary([97, 98])",
    );
    ask(&rig, cx, &format!("socket:binary:{id}:bye"), "SocketClosed");
    ask(&rig, cx, &format!("socket:binary:{id}:x"), "isn't open");

    // Remembered: no second question. Revoking closes what is open.
    let id = connect(&rig, cx, &url);
    rig.wait_note(cx, "SocketOpened");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveServer { .. })));
    let grants = rig.host.read_with(cx, |host, _| host.server_grants(ID));
    assert_eq!(grants[0].pin, PLAIN_PIN);
    clear(&rig);
    rig.host
        .update(cx, |host, cx| host.revoke_server(ID, grants[0].id, cx));
    rig.wait_note(cx, "no longer allows");
    ask(&rig, cx, &format!("socket:binary:{id}:x"), "isn't open");
}

#[gpui_kit::test]
fn a_denied_server_stays_denied(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    let url = format!("tcp://127.0.0.1:{}", tcp_echo());
    connect(&rig, cx, &url);
    server(&rig, cx, &url, false);
    rig.wait_note(cx, "denied access");
    clear(&rig);
    connect(&rig, cx, &url);
    rig.wait_note(cx, "denied access");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveServer { .. })));
}

#[gpui_kit::test]
fn a_tls_socket_is_pinned_to_the_key_the_user_saw(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    let (port, stop) = tls_echo(0, PEM, KEY);
    let (url, origin) = (
        format!("tls://127.0.0.1:{port}"),
        format!("127.0.0.1:{port}"),
    );
    let id = connect(&rig, cx, &url);
    let shown = server(&rig, cx, &origin, true);
    assert_eq!(shown, probe_from_certs(PEM).unwrap().fingerprint);
    rig.wait_note(cx, "SocketOpened");
    ask(
        &rig,
        cx,
        &format!("socket:text:{id}:hi"),
        "Binary([104, 105])",
    );
    ask(&rig, cx, &format!("socket:close:{id}"), "socket closed");

    // The same address with another key is refused without asking.
    drop(stop);
    std::thread::sleep(std::time::Duration::from_millis(200));
    let (_, _stop) = tls_echo(port, OTHER_PEM, OTHER_KEY);
    connect(&rig, cx, &url);
    rig.wait_note(cx, "changed since you allowed it");
}

#[gpui_kit::test]
fn a_certificate_without_its_key_is_not_enough(_: &mut TestAppContext) {
    let (port, _stop) = tls_echo(0, PEM, KEY);
    let probe = runtime().block_on(tls_probe("127.0.0.1", port)).unwrap();
    assert_eq!(probe, probe_from_certs(PEM).unwrap());
    let closed = runtime().block_on(async {
        let listener = listen(0).await;
        listener.local_addr().unwrap().port()
    });
    assert!(runtime().block_on(tls_probe("127.0.0.1", closed)).is_err());
}

#[gpui_kit::test]
fn a_websocket_carries_text_and_binary(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    let port = ws_echo();
    let id = connect(&rig, cx, &format!("ws://127.0.0.1:{port}/feed"));
    server(&rig, cx, &format!("tcp://127.0.0.1:{port}"), true);
    rig.wait_note(cx, "SocketOpened");
    ask(&rig, cx, &format!("socket:text:{id}:hi"), "Text(\"hi\")");
    ask(
        &rig,
        cx,
        &format!("socket:binary:{id}:hi"),
        "Binary([104, 105])",
    );
    ask(&rig, cx, &format!("socket:text:{id}:bye"), "going down");
}

fn save_host(rig: &Rig, label: &str) -> i64 {
    let mut host = Host {
        label: label.into(),
        address: "10.0.0.1".into(),
        username: Some("root".into()),
        color: "blue".into(),
        ..Default::default()
    };
    rig.store.save_host(&mut host).unwrap();
    host.id
}

/// Waits for the host dialog and answers it; returns whether it warned
/// about the login, and the number of fields shown.
fn host_edit(rig: &Rig, cx: &mut TestAppContext, allow: bool) -> (bool, usize) {
    let asked = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ConfirmHostEdit { .. }));
    let PluginHostEvent::ConfirmHostEdit {
        request,
        fields,
        sends_login,
        ..
    } = asked
    else {
        unreachable!()
    };
    clear(rig);
    rig.host
        .update(cx, |host, cx| host.answer_host_edit(ID, request, allow, cx));
    (sends_login, fields.len())
}

#[gpui_kit::test]
fn host_changes_wait_for_the_user(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    let id = save_host(&rig, "web");
    let address = |rig: &Rig| rig.store.host(id).unwrap().map(|h| h.address);

    rig.click(cx, &format!("host:update:{id}:10.0.0.2"));
    let (warned, shown) = host_edit(&rig, cx, false);
    assert!(warned && shown == 1, "the login would go elsewhere");
    rig.wait_note(cx, "denied");
    assert_eq!(address(&rig).as_deref(), Some("10.0.0.1"));

    rig.click(cx, &format!("host:update:{id}:10.0.0.2"));
    host_edit(&rig, cx, true);
    rig.wait_note(cx, &format!("Ok({id})"));
    let saved = rig.store.host(id).unwrap().unwrap();
    assert_eq!(saved.address, "10.0.0.2");
    assert_eq!(
        (saved.username.as_deref(), &*saved.color),
        (Some("root"), "blue")
    );
    ask(
        &rig,
        cx,
        &format!("host:update:{id}:10.0.0.2"),
        "nothing to change",
    );

    rig.click(cx, "host:create:0:10.0.0.5");
    let (warned, shown) = host_edit(&rig, cx, true);
    assert!(!warned && shown == 3, "label, address and group");
    rig.wait_note(cx, "HostEdited");
    let made = rig.store.hosts().unwrap();
    let made = made.iter().find(|h| h.address == "10.0.0.5").unwrap();
    let groups = rig.store.groups().unwrap();
    assert_eq!(groups[0].name, "Plugin group");
    assert_eq!((made.group_id, made.port), (Some(groups[0].id), 22));

    rig.click(cx, &format!("host:remove:{id}"));
    host_edit(&rig, cx, true);
    rig.wait_note(cx, "HostEdited");
    assert!(address(&rig).is_none());
    ask(&rig, cx, "host:remove:999", "no saved host");
}

fn sessions(rig: &Rig, cx: &mut TestAppContext, capability_answer: Approval, host: i64) {
    let asked = rig.wait_for(cx, |e| {
        matches!(
            e,
            PluginHostEvent::ApproveHost {
                capability: Capability::SessionsControl,
                ..
            }
        )
    });
    let PluginHostEvent::ApproveHost { key, .. } = asked else {
        unreachable!()
    };
    assert_eq!(key, GrantKey::Host(host));
    clear(rig);
    rig.host.update(cx, |host, _| {
        host.answer_host(ID, Capability::SessionsControl, key, capability_answer)
    });
}

#[gpui_kit::test]
fn sessions_open_and_close_with_approval(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    let host = save_host(&rig, "web");
    rig.click(cx, &format!("session:open:{host}"));
    sessions(&rig, cx, Approval::Once, host);
    let opens = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::OpenSession { .. }));
    let PluginHostEvent::OpenSession { request, .. } = opens else {
        unreachable!()
    };
    // No window took it in the poll it was sent, so the host answers.
    rig.wait_note(cx, "no Hexa window");
    assert!(!rig.host.update(cx, |h, _| h.take_open(ID, request)));

    // As the window does: take it, open the tab, answer.
    clear(&rig);
    rig.host
        .update(cx, |h, _| h.answer_open(ID, request, Ok(50)));
    rig.wait_note(cx, "SessionOpenDone");
    rig.host.update(cx, |h, _| {
        h.set_sessions(Some(50), vec![web(7), web(50)], HashMap::new());
    });
    clear(&rig);
    rig.click(cx, "session:close:50");
    rig.wait_for(cx, |e| {
        matches!(e, PluginHostEvent::CloseSession { session: 50 })
    });
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveHost { .. })));

    // Someone else's session is asked about, each time after "this time".
    for how in [Approval::Once, Approval::Deny] {
        clear(&rig);
        rig.click(cx, "session:close:7");
        sessions(&rig, cx, how, 3);
        let want = if how == Approval::Deny {
            "denied"
        } else {
            "Ok(())"
        };
        rig.wait_note(cx, want);
    }
}

#[gpui_kit::test]
fn tabs_and_menus_reach_the_window_and_back(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    ask(&rig, cx, "tab:set:board", "tab Ok(())");
    clear(&rig);
    rig.click(cx, "tab:open:board");
    rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::OpenTab { tab, .. } if tab == "board"),
    );
    rig.host.update(cx, |host, _| {
        assert_eq!(host.ui().tab(ID, "board").unwrap().title, "Tab");
        host.tab_closed(ID, "board");
    });
    rig.wait_note(cx, "TabClosed(\"board\")");
    ask(&rig, cx, "menu:toolbar:2", "menu Ok(())");
    rig.host.update(cx, |host, _| {
        assert_eq!(host.ui().menu_items(MenuPlace::Toolbar).len(), 2);
        let pick = MenuPick {
            id: "item-1".into(),
            place: MenuPlace::Toolbar,
            host: None,
            session: Some(7),
            files: Vec::new(),
        };
        host.menu_picked(ID, pick);
    });
    rig.wait_note(cx, "MenuPicked");
    rig.host
        .update(cx, |host, cx| host.set_enabled(ID, false, cx).unwrap());
    rig.host.update(cx, |host, _| {
        assert!(host.ui().menu_items(MenuPlace::Toolbar).is_empty());
        assert!(host.ui().tab(ID, "board").is_none());
    });
}

#[gpui_kit::test]
fn messages_reach_only_plugins_that_may_have_them(cx: &mut TestAppContext) {
    let rig = reach_rig(cx);
    rig.install_other(cx, "dev.test.other", true);
    rig.install_other(cx, "dev.test.deaf", false);
    ask(
        &rig,
        cx,
        "message:dev.test.other:hi:there",
        "MessageReceived",
    );
    assert!(rig.saw(|e| matches!(e, PluginHostEvent::Notify(_, text)
        if text.contains("MessageReceived") && text.contains(ID) && text.contains("\"hi\""))));
    ask(&rig, cx, "message:*:all:x", "MessageReceived");
    rig.settle(cx);
    let heard = rig
        .events
        .borrow()
        .iter()
        .filter(|e| matches!(e, PluginHostEvent::Notify(_, t) if t.contains("MessageReceived")))
        .count();
    assert_eq!(heard, 1, "not the sender, nor the one without permission");
    clear(&rig);
    rig.click(cx, "message:dev.test.deaf:hi:x");
    rig.settle(cx);
    assert!(
        !rig.saw(|e| matches!(e, PluginHostEvent::Notify(_, t) if t.contains("MessageReceived")))
    );
}
