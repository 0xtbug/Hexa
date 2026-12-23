//! Plugins' long-lived connections: WebSocket, TLS and TCP. Each runs on
//! the session runtime and reports back through a channel the host reads.
//! What waits on either side is limited in bytes, so a fast server slows
//! down instead of filling memory, and a server that doesn't read loses its
//! socket.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use hexa_plugin_runtime::{SOCKET_DATA_MAX, SocketData, SocketKind, SocketTarget};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::cert::{Probe, probe_from_der};

/// How long connecting may take, TLS and WebSocket handshakes included.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Kilobytes that may wait for the plugin, or for the server, per socket.
const WAITING_KB: usize = 4096;
/// Bytes read from a stream at once.
const READ_SIZE: usize = 64 * 1024;

/// What saved approvals keep as the pin of a server that isn't encrypted.
pub const PLAIN_PIN: &str = "plain";

/// Room taken in a [`WAITING_KB`] budget until it is dropped.
pub type Room = Arc<OwnedSemaphorePermit>;

/// Kilobytes `len` bytes count for; every message costs at least one.
pub fn weight(len: usize) -> u32 {
    u32::try_from(len / 1024 + 1).unwrap_or(u32::MAX)
}

pub fn budget() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(WAITING_KB))
}

#[derive(Debug)]
pub enum SocketNews {
    Opened(Result<(), String>),
    /// The room is free again once the plugin has handled the data.
    Data(SocketData, Room),
    /// The other side closed it, or it broke.
    Closed(Option<String>),
}

/// Which socket some news is about: the plugin, its id for the socket, and
/// which connection, since a restarted plugin counts from 1 again.
#[derive(Clone, Debug)]
struct Tag {
    plugin_id: String,
    socket: u32,
    run: u64,
}

type Tagged = (Tag, SocketNews);

struct Open {
    run: u64,
    /// The server the user approved, or a listed one.
    origin: String,
    out: tokio::sync::mpsc::UnboundedSender<(SocketData, Room)>,
    room: Arc<Semaphore>,
    /// Dropped with the socket, which also stops a connect under way.
    _alive: oneshot::Sender<()>,
}

/// Every plugin's sockets.
pub struct Sockets {
    news: (mpsc::Sender<Tagged>, mpsc::Receiver<Tagged>),
    open: HashMap<(String, u32), Open>,
    runs: u64,
}

impl Default for Sockets {
    fn default() -> Self {
        Self {
            news: mpsc::channel(),
            open: HashMap::new(),
            runs: 0,
        }
    }
}

impl Sockets {
    /// Connects in the background; `pin` is the key an approved server has.
    pub fn connect(
        &mut self,
        plugin_id: &str,
        socket: u32,
        target: SocketTarget,
        pin: Option<String>,
    ) {
        self.runs += 1;
        let (out, waiting) = tokio::sync::mpsc::unbounded_channel();
        let (alive, closed) = oneshot::channel();
        let tag = Tag {
            plugin_id: plugin_id.to_string(),
            socket,
            run: self.runs,
        };
        self.open.insert(
            (plugin_id.to_string(), socket),
            Open {
                run: self.runs,
                origin: target.origin(),
                out,
                room: budget(),
                _alive: alive,
            },
        );
        let news = self.news.0.clone();
        let tell = move |what| {
            // Fails only when the host is gone, and then nobody listens.
            let _ = news.send((tag.clone(), what));
        };
        hexa_session::runtime().spawn(async move {
            let opening = tokio::time::timeout(CONNECT_TIMEOUT, open(&target, pin));
            let line = tokio::select! {
                opened = opening => match opened {
                    Ok(Ok(line)) => line,
                    Ok(Err(why)) => return tell(SocketNews::Opened(Err(why))),
                    Err(_) => {
                        let why = "the server didn't answer within 15 s";
                        return tell(SocketNews::Opened(Err(why.into())));
                    }
                },
                _ = closed => return,
            };
            tell(SocketNews::Opened(Ok(())));
            let ended = match line {
                Line::Stream(stream) => run_stream(stream, waiting, &tell).await,
                Line::Web(web) => run_web(*web, waiting, &tell).await,
            };
            if let Ended::ByServer(why) = ended {
                tell(SocketNews::Closed(why));
            }
        });
    }

    /// Queues data for the server, also while still connecting. Returns why
    /// the socket had to be given up, if it was.
    pub fn send(&mut self, plugin_id: &str, socket: u32, data: SocketData) -> Option<String> {
        let key = (plugin_id.to_string(), socket);
        let open = self.open.get(&key)?;
        let Ok(room) = open.room.clone().try_acquire_many_owned(weight(data.len())) else {
            self.open.remove(&key);
            return Some("the server reads too slowly: over 4 MB was waiting".into());
        };
        // Fails only once the connection ended, which is reported by itself.
        let _ = open.out.send((data, Arc::new(room)));
        None
    }

    /// Closes the socket after sending what is queued.
    pub fn close(&mut self, plugin_id: &str, socket: u32) {
        self.open.remove(&(plugin_id.to_string(), socket));
    }

    /// Closes the plugin's sockets to a server, and says which those were.
    pub fn close_origin(&mut self, plugin_id: &str, origin: &str) -> Vec<u32> {
        let ids: Vec<u32> = self
            .open
            .iter()
            .filter(|((p, _), open)| p == plugin_id && open.origin == origin)
            .map(|((_, socket), _)| *socket)
            .collect();
        for socket in &ids {
            self.close(plugin_id, *socket);
        }
        ids
    }

    pub fn forget_plugin(&mut self, plugin_id: &str) {
        self.open.retain(|(p, _), _| p != plugin_id);
    }

    /// What happened since the last call, for sockets still open.
    pub fn take_news(&mut self) -> Vec<(String, u32, SocketNews)> {
        let mut found = Vec::new();
        for (tag, news) in self.news.1.try_iter() {
            let key = (tag.plugin_id, tag.socket);
            // Closed by the plugin meanwhile, or from before it restarted.
            if self.open.get(&key).is_none_or(|open| open.run != tag.run) {
                continue;
            }
            if matches!(news, SocketNews::Opened(Err(_)) | SocketNews::Closed(_)) {
                self.open.remove(&key);
            }
            found.push((key.0, key.1, news));
        }
        found
    }
}

trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}

type WebSocket = tokio_tungstenite::WebSocketStream<Box<dyn Duplex>>;

enum Line {
    Stream(Box<dyn Duplex>),
    Web(Box<WebSocket>),
}

enum Ended {
    /// Nothing to tell: the plugin closed it.
    ByPlugin,
    ByServer(Option<String>),
}

type Waiting = tokio::sync::mpsc::UnboundedReceiver<(SocketData, Room)>;

async fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let stream = TcpStream::connect((host, port))
        .await
        .map_err(|e| format!("connecting to {host}:{port}: {e}"))?;
    // Interactive protocols suffer from delayed small packets.
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn open(target: &SocketTarget, pin: Option<String>) -> Result<Line, String> {
    let stream = tcp(&target.host, target.port).await?;
    let stream: Box<dyn Duplex> = if target.tls {
        // Reading the system's roots touches the disk.
        let config = tokio::task::spawn_blocking(move || match pin {
            Some(pin) => pinned_config(pin),
            None => trusted_config(),
        })
        .await
        .map_err(|e| e.to_string())??;
        let stream = TlsConnector::from(config)
            .connect(server_name(&target.host)?, stream)
            .await
            .map_err(|e| tls_error(&e.to_string(), target))?;
        Box::new(stream)
    } else {
        Box::new(stream)
    };
    if target.kind == SocketKind::Stream {
        return Ok(Line::Stream(stream));
    }
    let limits = WebSocketConfig::default()
        .max_message_size(Some(SOCKET_DATA_MAX))
        .max_frame_size(Some(SOCKET_DATA_MAX));
    let (web, _) =
        tokio_tungstenite::client_async_with_config(target.url.as_str(), stream, Some(limits))
            .await
            .map_err(|e| format!("the WebSocket handshake failed: {e}"))?;
    Ok(Line::Web(Box::new(web)))
}

const KEY_CHANGED: &str = "the server's key changed";

fn tls_error(why: &str, target: &SocketTarget) -> String {
    if why.contains(KEY_CHANGED) {
        format!(
            "the certificate of {} changed since you allowed it; if that is expected, remove the server on the Plugins page and allow it again",
            target.origin()
        )
    } else {
        format!("TLS with {} failed: {why}", target.origin())
    }
}

/// Hands data to the plugin once there is room for it.
async fn deliver(tell: &impl Fn(SocketNews), room: &Arc<Semaphore>, data: SocketData) {
    if let Ok(permit) = room.clone().acquire_many_owned(weight(data.len())).await {
        tell(SocketNews::Data(data, Arc::new(permit)));
    }
}

async fn run_stream(
    stream: Box<dyn Duplex>,
    mut waiting: Waiting,
    tell: &impl Fn(SocketNews),
) -> Ended {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let room = budget();
    let read = async {
        let mut buffer = vec![0; READ_SIZE];
        loop {
            match reader.read(&mut buffer).await {
                Ok(0) => return Ended::ByServer(None),
                Ok(n) => deliver(tell, &room, SocketData::Binary(buffer[..n].to_vec())).await,
                Err(why) => return Ended::ByServer(Some(why.to_string())),
            }
        }
    };
    let write = async {
        while let Some((data, _room)) = waiting.recv().await {
            let bytes = match &data {
                SocketData::Text(text) => text.as_bytes(),
                SocketData::Binary(bytes) => bytes,
            };
            let sent = async {
                writer.write_all(bytes).await?;
                writer.flush().await
            };
            if let Err(why) = sent.await {
                return Ended::ByServer(Some(why.to_string()));
            }
        }
        let _ = writer.shutdown().await;
        Ended::ByPlugin
    };
    tokio::select! {
        ended = read => ended,
        ended = write => ended,
    }
}

async fn run_web(web: WebSocket, mut waiting: Waiting, tell: &impl Fn(SocketNews)) -> Ended {
    let (mut sink, mut messages) = web.split();
    let room = budget();
    let read = async {
        loop {
            let data = match messages.next().await {
                Some(Ok(Message::Text(text))) => SocketData::Text(text.to_string()),
                Some(Ok(Message::Binary(bytes))) => SocketData::Binary(bytes.to_vec()),
                Some(Ok(Message::Close(frame))) => {
                    let why = frame
                        .filter(|f| f.code != CloseCode::Normal && f.code != CloseCode::Away)
                        .map(|f| format!("closed with code {}: {}", f.code, f.reason));
                    return Ended::ByServer(why);
                }
                // Pings are answered by the library.
                Some(Ok(_)) => continue,
                None | Some(Err(tungstenite::Error::ConnectionClosed)) => {
                    return Ended::ByServer(None);
                }
                Some(Err(why)) => return Ended::ByServer(Some(why.to_string())),
            };
            deliver(tell, &room, data).await;
        }
    };
    let write = async {
        while let Some((data, _room)) = waiting.recv().await {
            let message = match data {
                SocketData::Text(text) => Message::Text(text.into()),
                SocketData::Binary(bytes) => Message::Binary(bytes.into()),
            };
            if let Err(why) = sink.send(message).await {
                return Ended::ByServer(Some(why.to_string()));
            }
        }
        let _ = sink.close().await;
        Ended::ByPlugin
    };
    tokio::select! {
        ended = read => ended,
        ended = write => ended,
    }
}

#[allow(
    deprecated,
    reason = "ring is what SSH already uses; it is marked only for lacking post-quantum key exchange, and AWS-LC would add a large C build"
)]
fn provider() -> Arc<CryptoProvider> {
    static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    PROVIDER
        .get_or_init(|| Arc::new(rustls::crypto::ring::default_provider()))
        .clone()
}

fn server_name(host: &str) -> Result<ServerName<'static>, String> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    ServerName::try_from(host.to_string()).map_err(|_| format!("{host:?} is not a server name"))
}

/// For listed servers: a certificate the system trusts, for that name.
fn trusted_config() -> Result<Arc<ClientConfig>, String> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let mut roots = rustls::RootCertStore::empty();
    // Certificates the library can't read are skipped, like browsers do.
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if roots.is_empty() {
        return Err("the system has no trusted certificates to check the server with".into());
    }
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// For servers the user approved: exactly the key they saw, whoever signed
/// its certificate.
fn pinned_config(pin: String) -> Result<Arc<ClientConfig>, String> {
    config_with(Arc::new(Pinned { pin }))
}

fn config_with(verifier: Arc<dyn ServerCertVerifier>) -> Result<Arc<ClientConfig>, String> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Accepts the one public key in `pin`. The handshake's signature is still
/// checked, so a server has to hold that key and not just its certificate.
#[derive(Debug)]
struct Pinned {
    pin: String,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match probe_from_der(end_entity) {
            Ok(probe) if probe.pin == self.pin => Ok(ServerCertVerified::assertion()),
            _ => Err(rustls::Error::General(KEY_CHANGED.into())),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &provider().signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &provider().signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Keeps the server's certificate and ends the handshake there, so nothing
/// is sent to a server nobody approved yet.
#[derive(Debug, Default)]
struct Peek(Mutex<Option<Vec<u8>>>);

impl ServerCertVerifier for Peek {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(end_entity.to_vec());
        Err(rustls::Error::General("only reading".into()))
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("only reading".into()))
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("only reading".into()))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Reads the certificate of the TLS server at `host:port`, whatever it
/// speaks after the handshake.
pub async fn tls_probe(host: &str, port: u16) -> Result<Probe, String> {
    let peek = Arc::new(Peek::default());
    let connector = TlsConnector::from(config_with(peek.clone())?);
    let name = server_name(host)?;
    let handshake = async {
        let stream = tcp(host, port).await?;
        connector
            .connect(name, stream)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    let result = tokio::time::timeout(CONNECT_TIMEOUT, handshake)
        .await
        .unwrap_or_else(|_| Err("the server didn't answer within 15 s".into()));
    let seen = peek.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    match (seen, result) {
        (Some(der), _) => probe_from_der(&der),
        (None, Err(why)) => Err(format!("reading the certificate of {host}:{port}: {why}")),
        (None, Ok(())) => Err("the server sent no certificate".into()),
    }
}
