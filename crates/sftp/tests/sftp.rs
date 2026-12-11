//! End-to-end: SFTP listings, file operations and the transfer queue
//! against the in-process test server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hexa_session::{Auth, Login, VerifyHostKey, runtime, test_server};
use hexa_sftp::{Remote, TransferQueue, TransferState};
use zeroize::Zeroizing;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hexa-sftp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A server whose SFTP root is `root`, and a `Remote` logged in to it.
fn remote(root: &Path) -> Remote {
    let root = root.to_path_buf();
    runtime().block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        test_server::serve(listener, test_server::random_host_key(), root);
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
        let connection = hexa_session::open(&login, trust, |_| {}).await.unwrap();
        Remote::open(connection)
            .await
            .map_err(|e| format!("{e:#}"))
            .unwrap()
    })
}

fn wait(queue: &TransferQueue, id: u64, want: impl Fn(&TransferState) -> bool) -> TransferState {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let item = queue.items().into_iter().find(|i| i.id == id).unwrap();
        if want(&item.state) {
            return item.state;
        }
        assert!(Instant::now() < deadline, "stuck at {:?}", item.state);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn lists_and_changes_remote_files() {
    let root = scratch("ops");
    std::fs::create_dir(root.join("logs")).unwrap();
    std::fs::write(root.join("b.txt"), "isi").unwrap();
    std::fs::write(root.join("A.txt"), "x").unwrap();
    let remote = remote(&root);

    runtime().block_on(async {
        assert_eq!(remote.home().await.unwrap(), "/");
        let names: Vec<_> = remote
            .list("/")
            .await
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.is_dir, e.size))
            .collect();
        assert_eq!(
            names,
            vec![
                ("logs".into(), true, 0),
                ("A.txt".into(), false, 1),
                ("b.txt".into(), false, 3)
            ],
            "folders first, then by name"
        );

        remote.mkdir("/logs/old").await.unwrap();
        remote.rename("/b.txt", "/logs/b.txt").await.unwrap();
        remote.remove("/logs", true).await.unwrap();
    });
    assert!(
        !root.join("logs").exists(),
        "folder removed with its contents"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn uploads_and_downloads_a_folder() {
    let root = scratch("root");
    let local = scratch("local");
    let src = local.join("site");
    std::fs::create_dir_all(src.join("css")).unwrap();
    std::fs::write(src.join("index.html"), "<h1>halo</h1>").unwrap();
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(src.join("css").join("app.css"), &big).unwrap();

    let mut queue = TransferQueue::new(remote(&root));
    let up = queue.upload(src.clone(), "/");
    wait(&queue, up, |s| *s == TransferState::Done);
    let item = queue.items()[0].clone();
    assert_eq!(item.total, 300_000 + 13);
    assert_eq!(item.done, item.total);
    assert_eq!(std::fs::read(root.join("site/css/app.css")).unwrap(), big);

    let back = local.join("back");
    std::fs::create_dir_all(&back).unwrap();
    let down = queue.download("/site".into(), true, &back);
    wait(&queue, down, |s| *s == TransferState::Done);
    assert_eq!(
        std::fs::read_to_string(back.join("site/index.html")).unwrap(),
        "<h1>halo</h1>"
    );
    assert_eq!(std::fs::read(back.join("site/css/app.css")).unwrap(), big);

    queue.clear_finished();
    assert!(queue.items().is_empty());
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(local);
}

#[test]
fn a_cancelled_upload_resumes_where_it_stopped() {
    let root = scratch("resume-root");
    let local = scratch("resume-local");
    let file = local.join("big.bin");
    let data: Vec<u8> = (0..4_000_000u32).map(|i| (i % 253) as u8).collect();
    std::fs::write(&file, &data).unwrap();

    let mut queue = TransferQueue::new(remote(&root));
    let id = queue.upload(file, "/");
    queue.pause(id);
    wait(&queue, id, |s| *s == TransferState::Paused);
    queue.cancel(id);
    wait(&queue, id, |s| *s == TransferState::Cancelled);

    // Pretend part of it already arrived, then retry.
    std::fs::write(root.join("big.bin"), &data[..1_000_000]).unwrap();
    queue.resume(id);
    wait(&queue, id, |s| *s == TransferState::Done);
    assert_eq!(std::fs::read(root.join("big.bin")).unwrap(), data);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(local);
}
