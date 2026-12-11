//! End-to-end: forwards through the in-process test server to a local echo
//! server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::time::{Duration, Instant};

use hexa_forwarding::{ForwardSpec, ForwardState, Running, start};
use hexa_session::{Auth, Connection, Login, VerifyHostKey, runtime, test_server};
use hexa_store::ForwardKind;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use zeroize::Zeroizing;

/// Starts the SSH test server and an echo server; returns their ports.
async fn servers() -> (u16, u16) {
    let ssh = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ssh_port = ssh.local_addr().unwrap().port();
    test_server::serve(ssh, test_server::random_host_key(), std::env::temp_dir());

    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = echo.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = stream.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    (ssh_port, echo_port)
}

async fn connect(port: u16) -> Connection {
    let login = Login {
        host: "127.0.0.1".into(),
        port,
        username: "deploy".into(),
        auth: Auth::Password(Zeroizing::new(test_server::PASSWORD.into())),
        via: None,
        agent_forwarding: false,
        proxy: None,
    };
    let trust: VerifyHostKey = Box::new(|_, reply| {
        let _ = reply.send(true);
    });
    hexa_session::open(&login, trust, |_| {}).await.unwrap()
}

async fn bound(running: &Running) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match running.status().state {
            ForwardState::Listening(addr) => return addr,
            ForwardState::Failed(e) => panic!("forward failed: {e}"),
            ForwardState::Starting if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await
            }
            ForwardState::Starting => panic!("forward never started"),
        }
    }
}

async fn round_trip(stream: &mut TcpStream, text: &[u8]) {
    stream.write_all(text).await.unwrap();
    let mut back = vec![0; text.len()];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut back))
        .await
        .expect("echo in time")
        .unwrap();
    assert_eq!(back, text);
}

fn spec(kind: ForwardKind, target_port: u16) -> ForwardSpec {
    ForwardSpec {
        kind,
        bind_address: "127.0.0.1".into(),
        bind_port: 0,
        target_host: "127.0.0.1".into(),
        target_port,
    }
}

#[test]
fn local_forward_reaches_the_target_and_counts_bytes() {
    runtime().block_on(async {
        let (ssh, echo) = servers().await;
        let running = start(spec(ForwardKind::Local, echo), connect(ssh).await);
        let addr = bound(&running).await;
        let mut stream = TcpStream::connect(&addr).await.unwrap();
        round_trip(&mut stream, b"halo lewat -L").await;
        let status = running.status();
        assert_eq!(status.active, 1);
        assert_eq!(status.total, 1);
        assert_eq!(status.bytes_out, 13);

        drop(running);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            TcpStream::connect(&addr).await.is_err(),
            "stopping closes the listener"
        );
    });
}

#[test]
fn dynamic_forward_speaks_socks5() {
    runtime().block_on(async {
        let (ssh, echo) = servers().await;
        let running = start(spec(ForwardKind::Dynamic, 0), connect(ssh).await);
        let addr = bound(&running).await;
        let mut stream = TcpStream::connect(&addr).await.unwrap();
        stream.write_all(&[5, 1, 0]).await.unwrap();
        let mut greeting = [0u8; 2];
        stream.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 0]);
        // CONNECT by domain name.
        let host = b"localhost";
        let mut request = vec![5, 1, 0, 3, host.len() as u8];
        request.extend_from_slice(host);
        request.extend_from_slice(&echo.to_be_bytes());
        stream.write_all(&request).await.unwrap();
        let mut reply = [0u8; 10];
        stream.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0, "SOCKS5 success");
        round_trip(&mut stream, b"halo lewat -D").await;
    });
}

#[test]
fn remote_forward_comes_back_through_this_machine() {
    runtime().block_on(async {
        let (ssh, echo) = servers().await;
        let running = start(spec(ForwardKind::Remote, echo), connect(ssh).await);
        let addr = bound(&running).await;
        // The test server listens on the "remote" side, which is local here.
        let mut stream = TcpStream::connect(&addr).await.unwrap();
        round_trip(&mut stream, b"halo lewat -R").await;
    });
}

#[test]
fn a_busy_port_is_reported() {
    runtime().block_on(async {
        let (ssh, echo) = servers().await;
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut s = spec(ForwardKind::Local, echo);
        s.bind_port = taken.local_addr().unwrap().port();
        let running = start(s, connect(ssh).await);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let ForwardState::Failed(e) = running.status().state {
                assert!(e.contains("cannot open"), "{e}");
                break;
            }
            assert!(Instant::now() < deadline, "no error reported");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
}
