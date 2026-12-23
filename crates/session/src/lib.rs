//! SSH sessions for Hexa, without UI.
//!
//! Everything runs on a shared tokio runtime. [`open`] makes one logged-in
//! [`Connection`]; terminals ([`connect`]), SFTP and port forwards open their
//! channels on it. The UI answers the host-key question through a callback
//! before the login goes on.

use std::sync::OnceLock;

use anyhow::Result;
use futures::channel::mpsc;
use russh::ChannelMsg;
use tokio::sync::mpsc as tmpsc;

mod connection;
mod net;
mod serial;
mod telnet;
#[cfg(feature = "test-server")]
pub mod test_server;

pub use connection::{
    Auth, Connection, EXEC_OUTPUT_MAX, ExecOutput, HostKey, Login, LoginRejected, VerifyHostKey,
    WeakConnection, host_key_of, open,
};
pub use net::{Proxy, ProxyKind};
pub use russh::Channel;
pub use russh::client::Msg as ClientMsg;
pub use serial::{BAUD_RATES, FlowControl, Parity, SerialParams, connect_serial, serial_ports};
pub use telnet::{TelnetParams, connect_telnet};

#[derive(Clone)]
pub struct ConnectParams {
    pub login: Login,
    pub cols: u32,
    pub rows: u32,
    /// Environment variables asked of the server before the shell starts.
    pub env: Vec<(String, String)>,
}

pub enum SessionEvent {
    /// Progress text for the user ("Menyambung…", "Login sebagai…").
    Status(String),
    /// The server's key; answer `true` to trust it and continue.
    VerifyHostKey {
        key: HostKey,
        reply: futures::channel::oneshot::Sender<bool>,
    },
    /// The shell is up; the connection can carry more channels (SFTP,
    /// forwards) for as long as someone holds it.
    Connected(Connection),
    /// A Telnet session is up (there is no SSH connection to share).
    Opened,
    Data(Vec<u8>),
    /// The server refused the login; `Closed` follows.
    LoginRejected,
    Closed {
        error: Option<String>,
    },
}

enum Command {
    Data(Vec<u8>),
    Resize { cols: u32, rows: u32 },
    Close,
}

/// Sends input to a running shell. Dropping it closes the shell.
#[derive(Clone)]
pub struct SessionHandle {
    tx: tmpsc::UnboundedSender<Command>,
}

impl SessionHandle {
    pub fn write(&self, bytes: Vec<u8>) {
        let _ = self.tx.send(Command::Data(bytes));
    }

    pub fn resize(&self, cols: u32, rows: u32) {
        let _ = self.tx.send(Command::Resize { cols, rows });
    }

    pub fn close(&self) {
        let _ = self.tx.send(Command::Close);
    }
}

/// The runtime all SSH work runs on.
#[expect(
    clippy::expect_used,
    reason = "without a runtime no connection can work at all"
)]
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("hexa-ssh")
            .enable_all()
            .build()
            .expect("starting the SSH runtime")
    })
}

/// Opens a connection in the background, sending the host-key question and
/// progress as [`SessionEvent`]s. Ends with `Connected` or `Closed`.
pub fn open_in_background(login: Login) -> mpsc::UnboundedReceiver<SessionEvent> {
    let (events, rx) = mpsc::unbounded();
    runtime().spawn(async move {
        match open_with_events(&login, &events).await {
            Ok(connection) => {
                let _ = events.unbounded_send(SessionEvent::Connected(connection));
            }
            Err(e) => {
                if e.downcast_ref::<LoginRejected>().is_some() {
                    let _ = events.unbounded_send(SessionEvent::LoginRejected);
                }
                let _ = events.unbounded_send(SessionEvent::Closed {
                    error: Some(format!("{e:#}")),
                });
            }
        }
    });
    rx
}

async fn open_with_events(
    login: &Login,
    events: &mpsc::UnboundedSender<SessionEvent>,
) -> Result<Connection> {
    let ask = events.clone();
    let verify: VerifyHostKey = Box::new(move |key, reply| {
        // Nobody listening drops `reply`, which counts as "no".
        let _ = ask.unbounded_send(SessionEvent::VerifyHostKey { key, reply });
    });
    open(login, verify, |text| {
        let _ = events.unbounded_send(SessionEvent::Status(text));
    })
    .await
}

/// Starts a terminal session in the background and returns at once.
pub fn connect(params: ConnectParams) -> (SessionHandle, mpsc::UnboundedReceiver<SessionEvent>) {
    let (event_tx, event_rx) = mpsc::unbounded();
    let (cmd_tx, cmd_rx) = tmpsc::unbounded_channel();
    runtime().spawn(async move {
        let error = run_shell(params, event_tx.clone(), cmd_rx).await.err();
        if error
            .as_ref()
            .is_some_and(|e| e.downcast_ref::<LoginRejected>().is_some())
        {
            let _ = event_tx.unbounded_send(SessionEvent::LoginRejected);
        }
        let error = error.map(|e| format!("{e:#}"));
        let _ = event_tx.unbounded_send(SessionEvent::Closed { error });
    });
    (SessionHandle { tx: cmd_tx }, event_rx)
}

/// Runs `command` with a terminal on a connection that is already open,
/// such as a shell in a container. Ends with `Closed`.
pub fn connect_command(
    connection: Connection,
    command: String,
    cols: u32,
    rows: u32,
) -> (SessionHandle, mpsc::UnboundedReceiver<SessionEvent>) {
    let (event_tx, event_rx) = mpsc::unbounded();
    let (cmd_tx, cmd_rx) = tmpsc::unbounded_channel();
    runtime().spawn(async move {
        let run = async {
            let channel = connection.open_session_channel().await?;
            channel
                .request_pty(false, "xterm-256color", cols, rows, 0, 0, &[])
                .await?;
            channel.exec(false, command).await?;
            let _ = event_tx.unbounded_send(SessionEvent::Opened);
            pump(channel, connection, &event_tx, cmd_rx).await
        };
        let error = run.await.err().map(|e| format!("{e:#}"));
        let _ = event_tx.unbounded_send(SessionEvent::Closed { error });
    });
    (SessionHandle { tx: cmd_tx }, event_rx)
}

async fn run_shell(
    params: ConnectParams,
    events: mpsc::UnboundedSender<SessionEvent>,
    commands: tmpsc::UnboundedReceiver<Command>,
) -> Result<()> {
    let connection = open_with_events(&params.login, &events).await?;
    let channel = connection.open_session_channel().await?;
    channel
        .request_pty(false, "xterm-256color", params.cols, params.rows, 0, 0, &[])
        .await?;
    if params.login.agent_forwarding {
        // The server may refuse; the shell still works without it.
        let _ = channel.agent_forward(false).await;
    }
    for (name, value) in &params.env {
        // Servers may refuse variables outside AcceptEnv; that is not fatal.
        let _ = channel.set_env(false, name.as_str(), value.as_str()).await;
    }
    channel.request_shell(false).await?;
    // The shell keeps its own clone: the connection lives while either the
    // shell runs or the UI holds it for SFTP and forwards.
    let _ = events.unbounded_send(SessionEvent::Connected(connection.clone()));
    pump(channel, connection, &events, commands).await
}

/// Carries input and output of a running program until either side ends.
async fn pump(
    mut channel: Channel<ClientMsg>,
    connection: Connection,
    events: &mpsc::UnboundedSender<SessionEvent>,
    mut commands: tmpsc::UnboundedReceiver<Command>,
) -> Result<()> {
    // A shell that ends on its own reports an exit status first; a channel
    // that goes quiet without one lost its connection.
    let mut exited = false;
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Data(bytes)) => channel.data_bytes(bytes).await?,
                Some(Command::Resize { cols, rows }) => {
                    channel.window_change(cols, rows, 0, 0).await?
                }
                Some(Command::Close) | None => break,
            },
            message = channel.wait() => match message {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if events.unbounded_send(SessionEvent::Data(data.to_vec())).is_err() {
                        break;
                    }
                }
                Some(ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. }) => exited = true,
                // The server ended the channel itself: a clean end.
                Some(ChannelMsg::Eof | ChannelMsg::Close) if exited || !connection.is_closed() => break,
                // The channel vanished with the connection under it.
                Some(ChannelMsg::Eof | ChannelMsg::Close) | None if !exited => {
                    return Err(anyhow::Error::new(ConnectionLost));
                }
                Some(ChannelMsg::Eof | ChannelMsg::Close) | None => break,
                Some(_) => {}
            },
        }
    }
    let _ = channel.close().await;
    drop(connection);
    Ok(())
}

/// The shell's connection dropped (network gone, server rebooted), as
/// opposed to the shell exiting. Worth connecting again.
#[derive(Debug)]
pub struct ConnectionLost;

impl std::fmt::Display for ConnectionLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(hexa_i18n::t(
            "The connection was lost.",
            "Koneksi terputus.",
        ))
    }
}

impl std::error::Error for ConnectionLost {}

/// Whether the first hop of `login` (its proxy, the outermost jump host,
/// or the host itself) accepts a TCP connection within a few seconds. A
/// cheap check that the network is back before logging in again.
pub fn reachable(login: &Login) -> futures::channel::oneshot::Receiver<bool> {
    let mut hop = login;
    while let Some(via) = &hop.via {
        hop = via;
    }
    let (host, port) = match &hop.proxy {
        Some(proxy) => (proxy.host.clone(), proxy.port),
        None => (hop.host.clone(), hop.port),
    };
    let (tx, rx) = futures::channel::oneshot::channel();
    runtime().spawn(async move {
        let connect = tokio::net::TcpStream::connect((host.as_str(), port));
        let ok = matches!(
            tokio::time::timeout(std::time::Duration::from_secs(4), connect).await,
            Ok(Ok(_))
        );
        let _ = tx.send(ok);
    });
    rx
}
