//! Running forwards (PRD P-1, P-3): listeners, the SOCKS5 handshake, and
//! byte pipes with live counters. Everything runs on the SSH runtime and
//! stops when its [`Running`] is dropped.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, anyhow, bail};
use hexa_session::{Channel, ClientMsg, Connection};
use hexa_store::ForwardKind;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

/// What to forward; the parts of a saved rule the runtime needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardSpec {
    pub kind: ForwardKind,
    pub bind_address: String,
    pub bind_port: u16,
    pub target_host: String,
    pub target_port: u16,
}

impl From<&hexa_store::ForwardRule> for ForwardSpec {
    fn from(rule: &hexa_store::ForwardRule) -> Self {
        Self {
            kind: rule.kind,
            bind_address: rule.bind_address.clone(),
            bind_port: rule.bind_port,
            target_host: rule.target_host.clone(),
            target_port: rule.target_port,
        }
    }
}

#[derive(Default)]
struct Stats {
    active: AtomicUsize,
    total: AtomicU64,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    /// `address:port` once listening.
    bound: Mutex<Option<String>>,
    error: Mutex<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardState {
    Starting,
    Listening(String),
    Failed(String),
}

/// A point-in-time view of a running forward for the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardStatus {
    pub state: ForwardState,
    pub active: usize,
    pub total: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

pub struct Running {
    stats: Arc<Stats>,
    task: tokio::task::JoinHandle<()>,
    connection: Connection,
    kind: ForwardKind,
    bind_address: String,
}

impl Running {
    pub fn status(&self) -> ForwardStatus {
        let error = self.stats.error.lock().ok().and_then(|e| e.clone());
        let bound = self.stats.bound.lock().ok().and_then(|b| b.clone());
        let state = match (error, bound) {
            (Some(error), _) => ForwardState::Failed(error),
            (None, Some(bound)) => ForwardState::Listening(bound),
            (None, None) => ForwardState::Starting,
        };
        ForwardStatus {
            state,
            active: self.stats.active.load(Ordering::Relaxed),
            total: self.stats.total.load(Ordering::Relaxed),
            bytes_in: self.stats.bytes_in.load(Ordering::Relaxed),
            bytes_out: self.stats.bytes_out.load(Ordering::Relaxed),
        }
    }

    /// Whether the SSH connection under it is gone.
    pub fn connection_closed(&self) -> bool {
        self.connection.is_closed()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Aborting drops the listener and every open pipe with it.
        self.task.abort();
        if self.kind == ForwardKind::Remote
            && let Some(port) = self
                .stats
                .bound
                .lock()
                .ok()
                .and_then(|b| b.as_ref()?.rsplit(':').next()?.parse::<u32>().ok())
        {
            let connection = self.connection.clone();
            let address = self.bind_address.clone();
            hexa_session::runtime().spawn(async move {
                connection.cancel_remote_forward(&address, port).await;
            });
        }
    }
}

/// Starts forwarding over `connection`.
pub fn start(spec: ForwardSpec, connection: Connection) -> Running {
    let stats = Arc::new(Stats::default());
    let task = hexa_session::runtime().spawn({
        let stats = stats.clone();
        let connection = connection.clone();
        let spec = spec.clone();
        async move {
            if let Err(e) = run(&spec, connection, stats.clone()).await
                && let Ok(mut error) = stats.error.lock()
            {
                *error = Some(format!("{e:#}"));
            }
        }
    });
    Running {
        stats,
        task,
        connection,
        kind: spec.kind,
        bind_address: spec.bind_address,
    }
}

async fn run(spec: &ForwardSpec, connection: Connection, stats: Arc<Stats>) -> Result<()> {
    let mut pipes = JoinSet::new();
    match spec.kind {
        ForwardKind::Local | ForwardKind::Dynamic => {
            let listener = TcpListener::bind((spec.bind_address.as_str(), spec.bind_port))
                .await
                .with_context(|| {
                    hexa_i18n::tf!(
                        "cannot open {}:{}",
                        "tidak bisa membuka {}:{}",
                        spec.bind_address,
                        spec.bind_port
                    )
                })?;
            set_bound(&stats, listener.local_addr()?.to_string());
            loop {
                let (stream, peer) = listener.accept().await?;
                let connection = connection.clone();
                let stats = stats.clone();
                let spec = spec.clone();
                pipes.spawn(async move {
                    let _ = serve_local(&spec, stream, peer, &connection, &stats).await;
                });
                // Finished pipes are reaped as new ones arrive.
                while pipes.try_join_next().is_some() {}
            }
        }
        ForwardKind::Remote => {
            let (port, mut channels) = connection
                .remote_forward(&spec.bind_address, spec.bind_port)
                .await?;
            set_bound(&stats, format!("{}:{port}", spec.bind_address));
            while let Some(channel) = channels.recv().await {
                let stats = stats.clone();
                let target = (spec.target_host.clone(), spec.target_port);
                pipes.spawn(async move {
                    if let Ok(stream) = TcpStream::connect(target).await {
                        pipe(channel, stream, &stats).await;
                    }
                });
                while pipes.try_join_next().is_some() {}
            }
            bail!(hexa_i18n::t("SSH connection lost", "koneksi SSH terputus"))
        }
    }
}

fn set_bound(stats: &Stats, bound: String) {
    if let Ok(mut b) = stats.bound.lock() {
        *b = Some(bound);
    }
}

async fn serve_local(
    spec: &ForwardSpec,
    mut stream: TcpStream,
    peer: SocketAddr,
    connection: &Connection,
    stats: &Stats,
) -> Result<()> {
    let channel = match spec.kind {
        ForwardKind::Dynamic => {
            let (host, port) = socks5_request(&mut stream).await?;
            match connection.direct_tcpip(&host, port, peer).await {
                Ok(channel) => {
                    stream.write_all(&socks5_reply(0)).await?;
                    channel
                }
                Err(e) => {
                    // 5 = connection refused.
                    let _ = stream.write_all(&socks5_reply(5)).await;
                    return Err(e);
                }
            }
        }
        _ => {
            connection
                .direct_tcpip(&spec.target_host, spec.target_port, peer)
                .await?
        }
    };
    pipe(channel, stream, stats).await;
    Ok(())
}

/// Copies both ways until both sides finish, counting bytes.
async fn pipe(channel: Channel<ClientMsg>, stream: TcpStream, stats: &Stats) {
    stats.active.fetch_add(1, Ordering::Relaxed);
    stats.total.fetch_add(1, Ordering::Relaxed);
    let (mut channel_read, mut channel_write) = tokio::io::split(channel.into_stream());
    let (mut stream_read, mut stream_write) = stream.into_split();
    tokio::join!(
        copy_counting(&mut stream_read, &mut channel_write, &stats.bytes_out),
        copy_counting(&mut channel_read, &mut stream_write, &stats.bytes_in),
    );
    stats.active.fetch_sub(1, Ordering::Relaxed);
}

async fn copy_counting(
    from: &mut (impl AsyncRead + Unpin),
    to: &mut (impl AsyncWrite + Unpin),
    counter: &AtomicU64,
) {
    let mut buf = vec![0; 32 * 1024];
    loop {
        match from.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if to.write_all(&buf[..n]).await.is_err() {
                    break;
                }
                counter.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
    }
    let _ = to.shutdown().await;
}

/// Reads a SOCKS5 greeting and CONNECT request (no authentication) and
/// returns where the client wants to go.
async fn socks5_request(stream: &mut TcpStream) -> Result<(String, u16)> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await?;
    if head[0] != 5 {
        bail!(hexa_i18n::t("not a SOCKS5 client", "bukan klien SOCKS5"));
    }
    let mut methods = vec![0u8; head[1] as usize];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        stream.write_all(&[5, 0xff]).await?;
        bail!(hexa_i18n::t(
            "the SOCKS5 client asked for authentication",
            "klien SOCKS5 meminta autentikasi"
        ));
    }
    stream.write_all(&[5, 0]).await?;

    let mut request = [0u8; 4];
    stream.read_exact(&mut request).await?;
    if request[1] != 1 {
        // 7 = command not supported.
        stream.write_all(&socks5_reply(7)).await?;
        bail!(hexa_i18n::t(
            "only CONNECT is supported",
            "hanya CONNECT yang didukung"
        ));
    }
    let host = match request[3] {
        1 => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let len = stream.read_u8().await? as usize;
            let mut name = vec![0u8; len];
            stream.read_exact(&mut name).await?;
            String::from_utf8(name)
                .map_err(|_| anyhow!(hexa_i18n::t("invalid host name", "nama host tidak valid")))?
        }
        4 => {
            let mut ip = [0u8; 16];
            stream.read_exact(&mut ip).await?;
            std::net::Ipv6Addr::from(ip).to_string()
        }
        _ => bail!(hexa_i18n::t(
            "unknown SOCKS5 address type",
            "jenis alamat SOCKS5 tidak dikenal"
        )),
    };
    let port = stream.read_u16().await?;
    Ok((host, port))
}

fn socks5_reply(code: u8) -> [u8; 10] {
    [5, code, 0, 1, 0, 0, 0, 0, 0, 0]
}
