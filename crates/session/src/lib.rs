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
    Auth, Connection, HostKey, Login, VerifyHostKey, WeakConnection, host_key_of, open, LoginRejected,
};
pub use net::{Proxy, ProxyKind};
pub use russh::Channel;
pub use serial::{BAUD_RATES, FlowControl, Parity, SerialParams, connect_serial, serial_ports};
pub use telnet::{TelnetParams, connect_telnet};
pub use russh::client::Msg as ClientMsg;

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
        if error.as_ref().is_some_and(|e| e.downcast_ref::<LoginRejected>().is_some()) {
            let _ = event_tx.unbounded_send(SessionEvent::LoginRejected);
        }
        let error = error.map(|e| format!("{e:#}"));
        let _ = event_tx.unbounded_send(SessionEvent::Closed { error });
    });
    (SessionHandle { tx: cmd_tx }, event_rx)
}

async fn run_shell(
    params: ConnectParams,
    events: mpsc::UnboundedSender<SessionEvent>,
    mut commands: tmpsc::UnboundedReceiver<Command>,
) -> Result<()> {
    let connection = open_with_events(&params.login, &events).await?;
    let mut channel = connection.open_session_channel().await?;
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
                Some(ChannelMsg::Eof | ChannelMsg::Close) | None => break,
                Some(_) => {}
            },
        }
    }
    let _ = channel.close().await;
    drop(connection);
    Ok(())
}
