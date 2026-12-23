//! `Connection::exec` against the in-process test server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::time::Duration;

use hexa_session::{Auth, Connection, EXEC_OUTPUT_MAX, Login, VerifyHostKey, runtime, test_server};
use zeroize::Zeroizing;

fn connection() -> Connection {
    runtime().block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        test_server::serve(
            listener,
            test_server::random_host_key(),
            std::env::temp_dir(),
        );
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
    })
}

fn exec(
    connection: &Connection,
    command: &str,
    timeout_ms: u64,
) -> anyhow::Result<hexa_session::ExecOutput> {
    runtime().block_on(connection.exec(command, Duration::from_millis(timeout_ms)))
}

#[test]
fn exec_returns_stdout_and_exit_code() {
    let connection = connection();
    let out = exec(&connection, "echo hi", 5000).unwrap();
    assert_eq!(out.stdout, b"hi\n");
    assert_eq!(out.exit_code, Some(0));
    assert!(out.stderr.is_empty());
}

#[test]
fn exec_reports_stderr_and_failure() {
    let connection = connection();
    let out = exec(&connection, "stderr oops", 5000).unwrap();
    assert_eq!(out.stderr, b"oops");
    assert_eq!(out.exit_code, Some(1));
}

#[test]
fn exec_keeps_non_utf8_and_caps_at_1mb() {
    let connection = connection();
    let out = exec(&connection, "printf-bytes 1100000", 10000).unwrap();
    assert_eq!(out.stdout.len(), EXEC_OUTPUT_MAX);
    assert!(out.stdout.iter().all(|b| *b == 0xFF));
    assert_eq!(out.exit_code, Some(0));
}

#[test]
fn exec_times_out() {
    let connection = connection();
    let err = exec(&connection, "sleep 2000", 300).unwrap_err();
    assert!(format!("{err:#}").contains("300 ms"), "{err:#}");
}

#[test]
fn exec_serves_canned_proc() {
    let connection = connection();
    let out = exec(&connection, "cat /proc/stat /proc/meminfo", 5000).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("cpu "), "{text}");
    assert!(text.contains("MemAvailable:"));
    assert!(text.contains("Filesystem"));
}

#[test]
fn a_command_gets_a_terminal_on_the_same_connection() {
    use futures::StreamExt as _;
    use hexa_session::SessionEvent;

    let connection = connection();
    let (handle, mut events) =
        hexa_session::connect_command(connection.clone(), "shell".into(), 91, 27);
    let text = runtime().block_on(async {
        let mut text = String::new();
        let mut asked = false;
        let run = async {
            while let Some(event) = events.next().await {
                match event {
                    SessionEvent::Data(data) => {
                        text.push_str(&String::from_utf8_lossy(&data));
                        if !asked {
                            asked = true;
                            handle.write(b"size\rexit\r".to_vec());
                        }
                    }
                    SessionEvent::Closed { error } => {
                        assert_eq!(error, None);
                        break;
                    }
                    _ => {}
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .unwrap();
        text
    });
    assert!(text.contains("91x27"), "{text}");
    assert!(!connection.is_closed());
}
