//! End-to-end: the session crate against the in-process test server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use hexa_session::{Auth, ConnectParams, Login, SessionEvent, SessionHandle, connect, test_server};
use zeroize::Zeroizing;

fn start_server() -> u16 {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let key = test_server::random_host_key();
    std::thread::spawn(move || {
        rt.block_on(async {
            test_server::serve(listener, key, std::env::temp_dir())
                .await
                .ok();
        })
    });
    port
}

fn params(port: u16, password: &str) -> ConnectParams {
    ConnectParams {
        login: Login {
            host: "127.0.0.1".into(),
            port,
            username: "deploy".into(),
            auth: Auth::Password(Zeroizing::new(password.into())),
            via: None,
            agent_forwarding: false,
            proxy: None,
        },
        cols: 80,
        rows: 24,
        env: vec![],
    }
}

/// Drives the session, trusting host keys, until `until` sees what it wants
/// in the accumulated output (or the session closes). Returns the output and
/// the close error, if any.
fn drive(
    handle: &SessionHandle,
    events: &mut UnboundedReceiver<SessionEvent>,
    mut on_connected: impl FnMut(&SessionHandle),
    until: impl Fn(&str) -> bool,
) -> (
    String,
    Option<Option<String>>,
    Option<hexa_session::HostKey>,
) {
    futures::executor::block_on(async {
        let mut output = String::new();
        let mut key = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            let Some(event) = events.next().await else {
                break;
            };
            match event {
                SessionEvent::VerifyHostKey { key: k, reply } => {
                    key = Some(k);
                    reply.send(true).unwrap();
                }
                SessionEvent::Connected(_) => on_connected(handle),
                SessionEvent::Data(bytes) => {
                    output.push_str(&String::from_utf8_lossy(&bytes));
                    if until(&output) {
                        return (output, None, key);
                    }
                }
                SessionEvent::Closed { error } => return (output, Some(error), key),
                SessionEvent::Status(_) | SessionEvent::Opened | SessionEvent::LoginRejected => {}
            }
        }
        panic!("timed out; output so far: {output:?}");
    })
}

#[test]
fn password_login_runs_commands_and_resizes() {
    let port = start_server();
    let (handle, mut events) = connect(params(port, test_server::PASSWORD));
    let (output, closed, key) = drive(
        &handle,
        &mut events,
        |h| {
            h.resize(120, 40);
            h.write(b"whoami\rsize\r".to_vec());
        },
        |out| out.contains("120x40"),
    );
    assert!(closed.is_none(), "closed early: {closed:?}");
    assert!(output.contains("deploy\r\n"), "{output:?}");
    let key = key.expect("asked about the host key");
    assert_eq!(key.key_type, "ssh-ed25519");
    assert!(key.fingerprint.starts_with("SHA256:"));

    handle.write(b"exit\r".to_vec());
    let (_, closed, _) = drive(&handle, &mut events, |_| {}, |_| false);
    assert_eq!(closed, Some(None), "exit closes the session cleanly");
}

#[test]
fn wrong_password_is_reported() {
    let port = start_server();
    let (handle, mut events) = connect(params(port, "salah"));
    let (_, closed, _) = drive(&handle, &mut events, |_| {}, |_| false);
    let error = closed.flatten().expect("an error");
    assert!(error.contains("rejected"), "{error}");
}

#[test]
fn rejecting_the_host_key_stops_before_login() {
    let port = start_server();
    let (_handle, mut events) = connect(params(port, test_server::PASSWORD));
    let closed = futures::executor::block_on(async {
        while let Some(event) = events.next().await {
            match event {
                SessionEvent::VerifyHostKey { reply, .. } => reply.send(false).unwrap(),
                SessionEvent::Connected(_) => panic!("connected after rejecting the key"),
                SessionEvent::Closed { error } => return error,
                _ => {}
            }
        }
        None
    });
    let error = closed.expect("rejecting the key ends in an error");
    assert!(error.contains("not trusted"), "{error}");
}

#[test]
fn key_login_works() {
    let port = start_server();
    let key = test_server::random_host_key();
    let text = key
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .unwrap()
        .to_string();
    let mut p = params(port, "");
    p.login.auth = Auth::Key(Zeroizing::new(text));
    let (handle, mut events) = connect(p);
    let (output, closed, _) = drive(
        &handle,
        &mut events,
        |h| h.write(b"whoami\r".to_vec()),
        |out| out.contains("deploy\r\n"),
    );
    assert!(closed.is_none(), "{closed:?} {output:?}");
}
