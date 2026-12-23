//! One authenticated SSH connection that terminals, SFTP and port forwards
//! open their channels on.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use futures::channel::oneshot;
use russh::client::{self, Msg};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key};
use russh::{Channel, ChannelOpenFailure, Disconnect};
use tokio::sync::mpsc as tmpsc;
use zeroize::Zeroizing;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub enum Auth {
    Password(Zeroizing<String>),
    /// Unencrypted OpenSSH private key text.
    Key(Zeroizing<String>),
}

/// The server refused the username with that password or key.
#[derive(Debug)]
pub struct LoginRejected(pub String);

impl std::fmt::Display for LoginRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoginRejected {}

/// Where to connect and how to log in.
#[derive(Clone)]
pub struct Login {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: Auth,
    /// Host chaining: reach this host through another SSH server first.
    pub via: Option<Box<Login>>,
    /// Lets the server use the SSH agent on this computer.
    pub agent_forwarding: bool,
    /// Reach the server through a SOCKS5 or HTTP proxy (first hop only).
    pub proxy: Option<crate::net::Proxy>,
}

impl Login {
    /// `host` or `host:port` when the port is not 22.
    pub fn target(&self) -> String {
        if self.port == 22 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// The key a server presented, for the known-hosts check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
    pub key_type: String,
    /// `SHA256:...`
    pub fingerprint: String,
    /// The server that sent it: with host chaining, the jump host's key
    /// arrives first.
    pub host: String,
    pub port: u16,
}

pub fn host_key_of(key: &PublicKeyOrCertificate) -> HostKey {
    let data = match key {
        PublicKeyOrCertificate::PublicKey { key, .. } => key.key_data(),
        PublicKeyOrCertificate::Certificate(cert) => cert.public_key(),
    };
    HostKey {
        key_type: data.algorithm().to_string(),
        fingerprint: data.fingerprint(HashAlg::Sha256).to_string(),
        host: String::new(),
        port: 0,
    }
}

/// Asks the user about a server key; the answer goes back on the sender
/// (`true` to trust). A dropped sender counts as "no".
pub type VerifyHostKey = Box<dyn Fn(HostKey, oneshot::Sender<bool>) + Send + Sync>;

/// Channels the server opens back to us for remote (-R) forwards, by the
/// port the server listens on.
type RemoteForwards = Arc<Mutex<HashMap<u32, tmpsc::UnboundedSender<Channel<Msg>>>>>;

struct Client {
    verify: Arc<dyn Fn(HostKey, oneshot::Sender<bool>) + Send + Sync>,
    host: String,
    port: u16,
    remote_forwards: RemoteForwards,
    agent_forwarding: bool,
}

impl client::Handler for Client {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let (reply, answer) = oneshot::channel();
        let mut key = host_key_of(server_public_key);
        key.host = self.host.clone();
        key.port = self.port;
        (self.verify)(key, reply);
        Ok(answer.await.unwrap_or(false))
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<Msg>,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if !self.agent_forwarding {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        reply.accept().await;
        crate::runtime().spawn(async move {
            let _ = crate::net::bridge_agent(channel.into_stream()).await;
        });
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let sender = self
            .remote_forwards
            .lock()
            .ok()
            .and_then(|forwards| forwards.get(&connected_port).cloned());
        match sender {
            Some(sender) => {
                reply.accept().await;
                let _ = sender.send(channel);
            }
            None => {
                reply
                    .reject(ChannelOpenFailure::AdministrativelyProhibited)
                    .await
            }
        }
        Ok(())
    }
}

/// A logged-in SSH connection. Clones share it; it disconnects when the
/// last clone is dropped.
#[derive(Clone)]
pub struct Connection {
    inner: Arc<Inner>,
}

struct Inner {
    /// Always `Some` until `Drop` takes it to disconnect politely.
    handle: Option<client::Handle<Client>>,
    remote_forwards: RemoteForwards,
    target: String,
    /// The jump host this connection runs through, kept open with it.
    _via: Option<Connection>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            crate::runtime().spawn(async move {
                let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
            });
        }
    }
}

/// A connection that does not keep it alive.
#[derive(Clone)]
pub struct WeakConnection(std::sync::Weak<Inner>);

impl WeakConnection {
    /// The connection, if it is still up.
    pub fn upgrade(&self) -> Option<Connection> {
        let inner = self.0.upgrade()?;
        let connection = Connection { inner };
        (!connection.is_closed()).then_some(connection)
    }
}

impl Connection {
    pub fn downgrade(&self) -> WeakConnection {
        WeakConnection(Arc::downgrade(&self.inner))
    }

    #[expect(
        clippy::expect_used,
        reason = "`Drop` is the only place that takes the handle"
    )]
    fn handle(&self) -> &client::Handle<Client> {
        self.inner.handle.as_ref().expect("taken only on drop")
    }

    /// `host` or `host:port`.
    pub fn target(&self) -> &str {
        &self.inner.target
    }

    pub fn is_closed(&self) -> bool {
        self.handle().is_closed()
    }

    /// Runs `command` on the server and returns what it printed, for small
    /// lookups such as which OS it runs. Gives up after ten seconds.
    pub async fn run(&self, command: &str) -> Result<String> {
        let work = async {
            let mut channel = self.open_session_channel().await?;
            channel.exec(true, command).await?;
            let mut out = Vec::new();
            while let Some(message) = channel.wait().await {
                match message {
                    russh::ChannelMsg::Data { data } => out.extend_from_slice(&data),
                    russh::ChannelMsg::Eof | russh::ChannelMsg::Close => break,
                    _ => {}
                }
                if out.len() > 64 * 1024 {
                    break;
                }
            }
            anyhow::Ok(String::from_utf8_lossy(&out).into_owned())
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), work)
            .await
            .map_err(|_| anyhow::anyhow!("the server took too long to answer"))?
    }

    /// Runs `command` on the server and collects its output, stderr and exit
    /// code. Each stream keeps its first [`EXEC_OUTPUT_MAX`] bytes; reading
    /// goes on to the end so the exit code still arrives.
    pub async fn exec(&self, command: &str, timeout: std::time::Duration) -> Result<ExecOutput> {
        let work = async {
            let mut channel = self.open_session_channel().await?;
            channel.exec(true, command).await?;
            let mut out = ExecOutput::default();
            while let Some(message) = channel.wait().await {
                match message {
                    russh::ChannelMsg::Data { data } => push_capped(&mut out.stdout, &data),
                    russh::ChannelMsg::ExtendedData { data, ext: 1 } => {
                        push_capped(&mut out.stderr, &data);
                    }
                    russh::ChannelMsg::ExitStatus { exit_status } => {
                        out.exit_code = Some(exit_status);
                    }
                    russh::ChannelMsg::Close => break,
                    _ => {}
                }
            }
            anyhow::Ok(out)
        };
        tokio::time::timeout(timeout, work).await.map_err(|_| {
            anyhow::anyhow!("the command took longer than {} ms", timeout.as_millis())
        })?
    }

    pub async fn open_session_channel(&self) -> Result<Channel<Msg>> {
        Ok(self.handle().channel_open_session().await?)
    }

    /// A channel the server connects to `host:port` (local and dynamic
    /// forwards).
    pub async fn direct_tcpip(
        &self,
        host: &str,
        port: u16,
        originator: std::net::SocketAddr,
    ) -> Result<Channel<Msg>> {
        Ok(self
            .handle()
            .channel_open_direct_tcpip(
                host,
                port as u32,
                originator.ip().to_string(),
                originator.port() as u32,
            )
            .await?)
    }

    /// Asks the server to listen on `address:port`; every connection it
    /// accepts arrives on the receiver. Returns the port it listens on.
    pub async fn remote_forward(
        &self,
        address: &str,
        port: u16,
    ) -> Result<(u32, tmpsc::UnboundedReceiver<Channel<Msg>>)> {
        let (tx, rx) = tmpsc::unbounded_channel();
        let bound = self
            .handle()
            .tcpip_forward(address, port as u32)
            .await
            .context(hexa_i18n::t(
                "the server refused the remote forward",
                "server menolak remote forward",
            ))?;
        let bound = if bound == 0 { port as u32 } else { bound };
        if let Ok(mut forwards) = self.inner.remote_forwards.lock() {
            forwards.insert(bound, tx);
        }
        Ok((bound, rx))
    }

    pub async fn cancel_remote_forward(&self, address: &str, port: u32) {
        if let Ok(mut forwards) = self.inner.remote_forwards.lock() {
            forwards.remove(&port);
        }
        let _ = self.handle().cancel_tcpip_forward(address, port).await;
    }
}

/// Connects, checks the host key through `verify`, and logs in. `status`
/// receives progress text for the user.
/// The most of each output stream [`Connection::exec`] keeps.
pub const EXEC_OUTPUT_MAX: usize = 1 << 20;

/// What a command run with [`Connection::exec`] produced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExecOutput {
    /// `None` when the server didn't say (for example, killed by a signal).
    pub exit_code: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn push_capped(buffer: &mut Vec<u8>, data: &[u8]) {
    let room = EXEC_OUTPUT_MAX.saturating_sub(buffer.len());
    buffer.extend_from_slice(&data[..data.len().min(room)]);
}

pub async fn open(
    login: &Login,
    verify: VerifyHostKey,
    status: impl Fn(String) + Sync,
) -> Result<Connection> {
    open_shared(login, Arc::from(verify), &status).await
}

async fn open_shared(
    login: &Login,
    verify: Arc<dyn Fn(HostKey, oneshot::Sender<bool>) + Send + Sync>,
    status: &(dyn Fn(String) + Sync),
) -> Result<Connection> {
    // Host chaining: log in to the jump host, then tunnel to this one.
    let via = match &login.via {
        Some(via) => Some(Box::pin(open_shared(via, verify.clone(), status)).await?),
        None => None,
    };
    let target = format!("{}:{}", login.host, login.port);
    status(hexa_i18n::tf!(
        "Connecting to {target}…",
        "Menyambung ke {target}…"
    ));

    let config = Arc::new(client::Config {
        // A dead link shows within about 45 seconds, so the tab can offer
        // to reconnect instead of hanging.
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    });
    let remote_forwards = RemoteForwards::default();
    let handler = Client {
        verify,
        host: login.host.clone(),
        port: login.port,
        remote_forwards: remote_forwards.clone(),
        agent_forwarding: login.agent_forwarding,
    };
    let connecting = async {
        match &via {
            Some(jump) => {
                let origin = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
                let channel = jump.direct_tcpip(&login.host, login.port, origin).await?;
                client::connect_stream(config, channel.into_stream(), handler).await
            }
            None => {
                let stream =
                    crate::net::dial(&login.host, login.port, login.proxy.as_ref()).await?;
                stream.set_nodelay(true)?;
                client::connect_stream(config, stream, handler).await
            }
        }
    };
    let mut handle = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .map_err(|_| {
            anyhow!(hexa_i18n::tf!(
                "Timed out connecting to {target}",
                "Waktu habis saat menyambung ke {target}"
            ))
        })?
        .map_err(|e| match e.downcast_ref::<russh::Error>() {
            Some(russh::Error::UnknownKey) => {
                anyhow!(hexa_i18n::tf!(
                    "The host key for {target} was not trusted; connection cancelled.",
                    "Kunci host {target} tidak dipercaya, koneksi dibatalkan."
                ))
            }
            _ => anyhow!(hexa_i18n::tf!(
                "Could not connect to {target}: {e}",
                "Tidak bisa tersambung ke {target}: {e}"
            )),
        })?;

    status(hexa_i18n::tf!(
        "Logging in as {}…",
        "Login sebagai {}…",
        login.username
    ));
    let accepted = match &login.auth {
        Auth::Password(password) => handle
            .authenticate_password(login.username.clone(), password.as_str())
            .await
            .context(hexa_i18n::t(
                "password authentication",
                "autentikasi password",
            ))?
            .success(),
        Auth::Key(text) => {
            let key = decode_secret_key(text, None).context(hexa_i18n::t(
                "reading the private key",
                "membaca private key",
            ))?;
            let hash = handle.best_supported_rsa_hash().await?.flatten();
            handle
                .authenticate_publickey(
                    login.username.clone(),
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                )
                .await
                .context(hexa_i18n::t("key authentication", "autentikasi key"))?
                .success()
        }
    };
    if !accepted {
        return Err(LoginRejected(hexa_i18n::tf!(
            "The server rejected {}@{target}. Check the username and identity.",
            "Server menolak login {}@{target}. Periksa username dan identitasnya.",
            login.username
        ))
        .into());
    }

    Ok(Connection {
        inner: Arc::new(Inner {
            handle: Some(handle),
            remote_forwards,
            target: login.target(),
            _via: via,
        }),
    })
}
