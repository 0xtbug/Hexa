//! Runs the Hexa test SSH server for manual checks.
//!
//! ```text
//! cargo run -p hexa-session --features test-server --example test_server -- 2222 .cache/test-host-key .cache/test-data/sftp-root
//! ```
//!
//! SFTP serves the last folder as `/`.
//!
//! The host key is kept in the given file so the known-hosts prompt appears
//! once; delete the file to see the "key changed" warning.

use hexa_session::test_server;
use russh::keys::PrivateKey;
use russh::keys::ssh_key::LineEnding;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().as_deref().unwrap_or("2222").parse()?;
    let key_path = args.next();
    // SFTP shows this folder as `/`.
    let sftp_root = std::path::PathBuf::from(
        args.next()
            .unwrap_or_else(|| ".cache/test-data/sftp-root".into()),
    );
    std::fs::create_dir_all(&sftp_root)?;
    let key = match key_path {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(text) => PrivateKey::from_openssh(&text)?,
            Err(_) => {
                let key = test_server::random_host_key();
                std::fs::write(&path, key.to_openssh(LineEnding::LF)?.as_bytes())?;
                key
            }
        },
        None => test_server::random_host_key(),
    };
    println!(
        "Hexa test server on 127.0.0.1:{port}, password \"{}\", host key {}, SFTP root {}",
        test_server::PASSWORD,
        key.public_key().fingerprint(Default::default()),
        sftp_root.display()
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    test_server::serve(listener, key, sftp_root).await?;
    Ok(())
}
