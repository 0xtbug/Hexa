//! A tab running one SSH (or Telnet, or serial) session. Until the shell is
//! up it shows a connection page like Termius: the host, a progress line,
//! the server-key question, a login form when the server refuses, and the
//! log when it fails. Then the terminal takes over; its connection can
//! also carry SFTP and port forwards.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use encoding_rs::{Decoder, Encoding, UTF_8};
use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_session::{
    Auth, ConnectParams, Connection, SerialParams, SessionEvent, SessionHandle, TelnetParams,
};
use hexa_store::{HistoryEntry, Store};
use hexa_terminal::{RemoteIo, TerminalEvent, TerminalView, scheme};
use hexa_vault::{IdentityKind, Secret, Vault};
use zeroize::Zeroizing;

use crate::known_hosts::HostKeyPrompt;

/// The session's input side, shared with the panel so a retried login can
/// swap in the new session. Typed text is UTF-8; a host with another
/// charset gets it re-encoded.
struct SshIo {
    handle: Rc<RefCell<Option<SessionHandle>>>,
    encoding: Option<&'static Encoding>,
    /// The terminal's last size, for the pty of a retried session.
    size: Rc<Cell<(u16, u16)>>,
}

impl RemoteIo for SshIo {
    fn write(&self, bytes: Vec<u8>) {
        let Some(handle) = self.handle.borrow().clone() else {
            return;
        };
        match self.encoding {
            Some(encoding) => {
                let text = String::from_utf8_lossy(&bytes);
                let (out, _, _) = encoding.encode(&text);
                handle.write(out.into_owned());
            }
            None => handle.write(bytes),
        }
    }

    fn resize(&self, columns: u16, lines: u16) {
        self.size.set((columns, lines));
        if let Some(handle) = self.handle.borrow().as_ref() {
            handle.resize(columns as u32, lines as u32);
        }
    }

    fn close(&self) {
        if let Some(handle) = self.handle.borrow().as_ref() {
            handle.close();
        }
    }
}

/// The encoding for a host's charset setting; `None` for UTF-8.
fn charset(label: &str) -> Option<&'static Encoding> {
    Encoding::for_label(label.trim().as_bytes()).filter(|e| *e != UTF_8)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SshState {
    Connecting,
    Connected,
    Closed,
}

/// The shell came up; the workspace may reuse its connection.
pub struct SshConnected {
    pub host_id: i64,
    pub connection: Connection,
}

/// What the connection page asks the workspace to do.
pub enum SshPanelEvent {
    /// Close this tab.
    Close,
    /// Open the host editor for this host.
    EditHost(i64),
    /// SFTP mode: the connection is up and ready to browse.
    Ready(Connection),
    /// Keep the login that was just typed on the host.
    SaveLogin {
        host_id: i64,
        username: String,
        login: SavedLogin,
    },
}

/// A login to keep on a host.
pub enum SavedLogin {
    Password(Zeroizing<String>),
    /// A key already in the Keychain.
    Key(i64),
}

/// The progress bar's fill, eased from where it is to where the
/// connection has got; retargeted mid-way it carries on from its place.
#[derive(Clone, Copy)]
struct Fill {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
    /// Bumped on each retarget so the bar's animation starts over.
    generation: usize,
}

impl Fill {
    fn new() -> Self {
        Self {
            from: 0.,
            to: 0.,
            start: Instant::now(),
            duration: Duration::ZERO,
            generation: 0,
        }
    }

    fn at(&self, delta: f32) -> f32 {
        self.from + (self.to - self.from) * delta
    }

    fn now(&self) -> f32 {
        if self.duration.is_zero() {
            return self.to;
        }
        let t = (self.start.elapsed().as_secs_f32() / self.duration.as_secs_f32()).min(1.);
        self.at(ease_out_quint()(t))
    }

    fn retarget(&mut self, to: f32, duration: Duration) {
        if (self.to - to).abs() < f32::EPSILON {
            return;
        }
        self.from = self.now();
        self.to = to;
        self.start = Instant::now();
        self.duration = duration;
        self.generation += 1;
    }
}

/// How long the bar takes to run to its end once the shell is up, before
/// the terminal opens.
const FINISH: Duration = Duration::from_millis(450);
/// The terminal's fade-in after the connection page.
const REVEAL: Duration = Duration::from_millis(260);

/// Waits before each reconnect after a dropped connection, longer as
/// attempts keep failing.
const BACKOFF: [u64; 5] = [5, 10, 20, 30, 60];
/// How often to check whether the network is back while it is down.
const NETWORK_POLL: Duration = Duration::from_secs(3);

/// Where an automatic reconnect stands.
#[derive(Clone, Copy, PartialEq)]
enum Retry {
    /// Counting down to the next attempt.
    At(Instant),
    /// Checking the host answers before logging in.
    Checking,
    /// The host does not answer: try again as soon as it does.
    Offline,
    /// Logging in again.
    Connecting,
}

/// The shell's connection dropped; the tab reconnects on its own.
struct Dropped {
    /// Attempts that failed so far, for the back-off.
    attempt: usize,
    retry: Retry,
    _task: Task<()>,
}

/// Which part of the connection page shows.
#[derive(Clone, PartialEq)]
enum Page {
    Progress,
    /// The server refused the login, or there was none: ask for one.
    Credentials,
    Failed,
}

/// The login form on the connection page.
struct Credentials {
    username: Entity<InputState>,
    password: Entity<InputState>,
    /// The Public Key tab is in front.
    use_key: bool,
    key: Option<i64>,
    _subscriptions: Vec<Subscription>,
}

pub struct SshPanel {
    host_id: i64,
    label: SharedString,
    /// "ssh, user", as Termius shows under a session's name.
    subtitle: SharedString,
    terminal: Entity<TerminalView>,
    page_focus: FocusHandle,
    state: SshState,
    /// Why the last attempt failed or the connection dropped, until the
    /// next attempt.
    failure: Option<String>,
    /// The terminal shows instead of the connection page.
    opened: bool,
    /// The shell came up at least once, so a drop can reconnect.
    ever_opened: bool,
    connection: Option<Connection>,
    /// The host's startup snippet, typed in once the shell is up.
    startup: Option<String>,
    /// `ssh`, `telnet` or `serial`, for the Logs page.
    kind: &'static str,
    /// Opens a shell; without one (SFTP) the page is all there is.
    shell: bool,
    /// Turns a non-UTF-8 server's output into UTF-8 for the terminal.
    decoder: Option<Decoder>,
    encoding: Option<&'static Encoding>,
    /// A new or changed server key, asked about in the tab itself.
    prompt: Option<Rc<HostKeyPrompt>>,
    /// SSH only: what to connect with again after a refused login.
    params: Option<ConnectParams>,
    io: Rc<RefCell<Option<SessionHandle>>>,
    size: Rc<Cell<(u16, u16)>>,
    host: String,
    port: u16,
    target: String,
    store: Rc<Store>,
    vault: Option<Entity<Vault>>,
    page: Page,
    /// 0 connecting, 1 logging in, 2 starting the shell.
    step: u8,
    /// The host's OS (`ubuntu`, ...), for its logo; empty when not known.
    os: String,
    /// A question was asked on the way (host key, login), so the progress
    /// line shows its own step for it, as Termius does.
    asked: bool,
    logs: Vec<SharedString>,
    show_logs: bool,
    fill: Fill,
    /// The shell is up and the bar is running to its end.
    finishing: bool,
    /// When the terminal took over, for its fade-in.
    opened_at: Option<Instant>,
    credentials: Option<Credentials>,
    /// The vault identity this session logged in with; `None` for a login
    /// typed on the connection page.
    identity: Option<i64>,
    /// Set while a dropped session waits to reconnect.
    dropped: Option<Dropped>,
    _pump: Task<()>,
    _subscription: Subscription,
}

impl EventEmitter<SshConnected> for SshPanel {}
impl EventEmitter<SshPanelEvent> for SshPanel {}

/// A started session's event stream and what to call it.
struct Session {
    kind: &'static str,
    subtitle: SharedString,
    host: String,
    port: u16,
    target: String,
    started: Option<(Option<SessionHandle>, UnboundedReceiver<SessionEvent>)>,
    params: Option<ConnectParams>,
    shell: bool,
}

/// Per-host terminal settings from the host editor.
#[derive(Default)]
pub struct HostOptions {
    /// `ctrl-h` or empty for DEL.
    pub backspace: String,
    /// A scheme name, or empty to follow the app.
    pub scheme: String,
    pub startup: Option<String>,
    /// The server's charset; empty for UTF-8.
    pub charset: String,
}

impl SshPanel {
    pub fn connect(
        host_id: i64,
        label: String,
        params: ConnectParams,
        options: HostOptions,
        store: Rc<Store>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        Self::ssh(host_id, label, params, true, options, store, window, cx)
    }

    /// An SSH tab with no login yet: the page asks for one first.
    pub fn ask_login(
        host_id: i64,
        label: String,
        params: ConnectParams,
        options: HostOptions,
        store: Rc<Store>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        Self::ssh(host_id, label, params, false, options, store, window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn ssh(
        host_id: i64,
        label: String,
        params: ConnectParams,
        start: bool,
        options: HostOptions,
        store: Rc<Store>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let host = params.login.host.clone();
        let port = params.login.port;
        let target = format!("{}@{}", params.login.username, params.login.target());
        let subtitle: SharedString = format!("ssh, {}", params.login.username).into();
        let started = start.then(|| {
            let (handle, events) = hexa_session::connect(params.clone());
            (Some(handle), events)
        });
        let session = Session {
            kind: "ssh",
            subtitle,
            host,
            port,
            target,
            started,
            params: Some(params),
            shell: true,
        };
        let panel = Self::start(host_id, label, session, options, store, window, cx);
        if !start {
            panel.update(cx, |p, cx| p.ask_credentials(window, cx));
        }
        panel
    }

    /// The connection page alone, for SFTP: it ends with
    /// [`SshPanelEvent::Ready`] instead of a terminal. With `ask` it asks
    /// for the login first.
    #[allow(clippy::too_many_arguments)]
    pub fn sftp(
        host_id: i64,
        label: String,
        params: ConnectParams,
        ask: bool,
        store: Rc<Store>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let host = params.login.host.clone();
        let port = params.login.port;
        let target = format!("{}@{}", params.login.username, params.login.target());
        let subtitle: SharedString = format!("sftp, {}", params.login.username).into();
        let started =
            (!ask).then(|| (None, hexa_session::open_in_background(params.login.clone())));
        let session = Session {
            kind: "ssh",
            subtitle,
            host,
            port,
            target,
            started,
            params: Some(params),
            shell: false,
        };
        let panel = Self::start(
            host_id,
            label,
            session,
            HostOptions::default(),
            store,
            window,
            cx,
        );
        if ask {
            panel.update(cx, |p, cx| p.ask_credentials(window, cx));
        }
        panel
    }

    pub fn telnet(
        host_id: i64,
        label: String,
        params: TelnetParams,
        options: HostOptions,
        store: Rc<Store>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let host = params.host.clone();
        let port = params.port;
        let target = if port == 23 {
            host.clone()
        } else {
            format!("{host}:{port}")
        };
        let (handle, events) = hexa_session::connect_telnet(params);
        let started = Some((Some(handle), events));
        let session = Session {
            kind: "telnet",
            subtitle: "telnet".into(),
            host,
            port,
            target,
            started,
            params: None,
            shell: true,
        };
        Self::start(host_id, label, session, options, store, window, cx)
    }

    /// A serial console on a COM port, not tied to a saved host.
    pub fn serial(
        params: SerialParams,
        options: HostOptions,
        store: Rc<Store>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let label = params.port.clone();
        let host = params.port.clone();
        let target = format!("{} @ {}", params.port, params.baud);
        let subtitle: SharedString = format!("serial, {} baud", params.baud).into();
        let (handle, events) = hexa_session::connect_serial(params);
        let started = Some((Some(handle), events));
        let session = Session {
            kind: "serial",
            subtitle,
            host,
            port: 0,
            target,
            started,
            params: None,
            shell: true,
        };
        Self::start(0, label, session, options, store, window, cx)
    }

    fn start(
        host_id: i64,
        label: String,
        session: Session,
        options: HostOptions,
        store: Rc<Store>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let Session {
            kind,
            subtitle,
            host,
            port,
            target,
            started,
            params,
            shell,
        } = session;
        let encoding = charset(&options.charset);
        let (handle, events) = match started {
            Some((handle, events)) => (handle, Some(events)),
            None => (None, None),
        };
        let io = Rc::new(RefCell::new(handle));
        let size = Rc::new(Cell::new((100, 30)));
        let terminal = TerminalView::remote(
            SshIo {
                handle: io.clone(),
                encoding,
                size: size.clone(),
            },
            label.clone(),
            cx,
        );
        terminal.update(cx, |t, cx| {
            t.set_backspace_ctrl_h(options.backspace == "ctrl-h");
            t.set_scheme(scheme(&options.scheme), cx);
        });

        cx.new(|cx| {
            let pump = match events {
                Some(events) => Self::pump(events, window, cx),
                None => Task::ready(()),
            };
            let subscription = cx.subscribe(&terminal, |_, _, _: &TerminalEvent, cx| cx.notify());
            let os = store
                .host(host_id)
                .ok()
                .flatten()
                .map(|h| h.os)
                .unwrap_or_default();
            Self {
                host_id,
                label: label.into(),
                subtitle,
                terminal,
                page_focus: cx.focus_handle(),
                state: SshState::Connecting,
                opened: false,
                ever_opened: false,
                failure: None,
                fill: Fill::new(),
                finishing: false,
                opened_at: None,
                connection: None,
                startup: options.startup,
                kind,
                shell,
                decoder: encoding.map(Encoding::new_decoder),
                encoding,
                prompt: None,
                params,
                io,
                size,
                host,
                port,
                target,
                store,
                vault: None,
                page: Page::Progress,
                step: 0,
                asked: false,
                os,
                logs: Vec::new(),
                show_logs: false,
                credentials: None,
                identity: None,
                dropped: None,
                _pump: pump,
                _subscription: subscription,
            }
        })
    }

    fn pump(
        mut events: UnboundedReceiver<SessionEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                while let Some(event) = events.next().await {
                    let alive = this.update_in(cx, |this, window, cx| {
                        this.on_session_event(event, window, cx)
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            },
        )
    }

    /// Gives the page the Keychain, for logging in with a saved key.
    /// The host's OS, once a connection found it.
    /// The OS found on the host, for its logo; empty when not known.
    pub fn os(&self) -> &str {
        &self.os
    }

    pub fn set_os(&mut self, host_id: i64, os: &str, cx: &mut Context<Self>) {
        if self.host_id == host_id && self.os != os {
            self.os = os.to_string();
            cx.notify();
        }
    }

    pub fn set_vault(&mut self, vault: Entity<Vault>) {
        self.vault = Some(vault);
    }

    /// Why the session failed, while it is down.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn state(&self) -> SshState {
        self.state
    }

    /// `ssh`, `telnet` or `serial`.
    pub fn kind(&self) -> &'static str {
        self.kind
    }

    pub fn host_id(&self) -> i64 {
        self.host_id
    }

    pub fn label(&self) -> SharedString {
        self.label.clone()
    }

    pub fn subtitle(&self) -> SharedString {
        self.subtitle.clone()
    }

    pub fn terminal(&self) -> Entity<TerminalView> {
        self.terminal.clone()
    }

    /// Records the vault identity the connection logs in with.
    pub fn set_identity(&mut self, identity: Option<i64>) {
        self.identity = identity;
    }

    /// The username and vault identity of the login, once connected.
    pub fn login(&self) -> Option<(String, Option<i64>)> {
        if self.state != SshState::Connected {
            return None;
        }
        let params = self.params.as_ref()?;
        Some((params.login.username.clone(), self.identity))
    }

    /// The live connection, while the shell is up.
    pub fn connection(&self) -> Option<Connection> {
        self.connection.clone().filter(|c| !c.is_closed())
    }

    /// Serial consoles keep their progress in the terminal; the others
    /// show the connection page until the shell is up.
    fn paged(&self) -> bool {
        self.kind != "serial"
    }

    fn shows_connection_page(&self) -> bool {
        !self.shell || (self.paged() && !self.opened)
    }

    fn on_session_event(
        &mut self,
        event: SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.target.clone();
        match event {
            SessionEvent::Status(text) => {
                if self.paged() && !self.opened {
                    self.logs.push(text.into());
                } else {
                    self.terminal.update(cx, |t, cx| t.status_line(&text, cx));
                }
                cx.notify();
            }
            SessionEvent::VerifyHostKey { key, reply } => {
                let line = format!("{} {}", key.key_type, key.fingerprint);
                if self.paged() {
                    self.logs.push(line.into());
                } else {
                    self.terminal.update(cx, |t, cx| t.status_line(&line, cx));
                }
                self.step = self.step.max(1);
                let (host, port) = (self.host.clone(), self.port);
                self.prompt =
                    HostKeyPrompt::check(&self.label, key, reply, &host, port, self.store.clone())
                        .map(Rc::new);
                self.asked |= self.prompt.is_some();
                if self.prompt.is_some() && self.dropped.is_some() {
                    // A reconnect met a new key: ask, and stop retrying.
                    self.dropped = None;
                }
                cx.notify();
            }
            SessionEvent::LoginRejected => {
                if self.dropped.is_some() {
                    // The saved login stopped working while away: ask for one.
                    self.opened = false;
                    self.dropped = None;
                }
                self.ask_credentials(window, cx);
            }
            SessionEvent::Opened => {
                let entry =
                    HistoryEntry::now(self.kind, Some(self.host_id), &self.label, &target, None);
                let _ = self.store.add_history(&entry);
                self.shell_up(window, cx);
            }
            SessionEvent::Connected(connection) => {
                let entry =
                    HistoryEntry::now(self.kind, Some(self.host_id), &self.label, &target, None);
                let _ = self.store.add_history(&entry);
                if !self.shell {
                    self.state = SshState::Connected;
                    self.step = 2;
                    self.page = Page::Progress;
                    self.finish(window, cx, move |_, _, cx| {
                        cx.emit(SshPanelEvent::Ready(connection))
                    });
                    return;
                }
                self.connection = Some(connection.clone());
                self.shell_up(window, cx);
                cx.emit(SshConnected {
                    host_id: self.host_id,
                    connection,
                });
            }
            SessionEvent::Data(bytes) => match &mut self.decoder {
                Some(decoder) => {
                    let room = decoder
                        .max_utf8_buffer_length(bytes.len())
                        .unwrap_or(bytes.len() * 3);
                    let mut text = String::with_capacity(room);
                    let _ = decoder.decode_to_string(&bytes, &mut text, false);
                    self.terminal
                        .update(cx, |t, cx| t.feed(text.as_bytes(), cx));
                }
                None => self.terminal.update(cx, |t, cx| t.feed(&bytes, cx)),
            },
            SessionEvent::Closed { error } => {
                if self.state == SshState::Connecting {
                    let entry = HistoryEntry::now(
                        self.kind,
                        Some(self.host_id),
                        &self.label,
                        &target,
                        Some(error.clone().unwrap_or_default()),
                    );
                    let _ = self.store.add_history(&entry);
                }
                self.connection = None;
                // A refused login already shows the login form.
                if self.page == Page::Credentials && !self.opened {
                    if let Some(error) = error {
                        self.logs.push(error.into());
                    }
                    cx.notify();
                    return;
                }
                self.state = SshState::Closed;
                // Without an error, a shell that was up has simply ended.
                self.failure = error.clone().or_else(|| {
                    (self.dropped.is_some() || (self.paged() && !self.opened)).then(|| {
                        hexa_i18n::t("The connection closed.", "Koneksi tertutup.").to_string()
                    })
                });
                if self.ever_opened
                    && self.reconnects()
                    && (error.is_some() || self.dropped.is_some())
                {
                    let text = error.unwrap_or_else(|| {
                        hexa_i18n::t("The connection was lost.", "Koneksi terputus.").into()
                    });
                    if self.opened {
                        // The live terminal dropped: it stays, marked.
                        self.terminal.update(cx, |t, cx| {
                            t.status_line(&text, cx);
                            t.mark_exited(hexa_i18n::t("[disconnected]", "[terputus]"), cx);
                        });
                    } else {
                        // A reconnect failed: the page shows why.
                        self.logs.push(text.into());
                        self.prompt = None;
                        self.page = Page::Failed;
                    }
                    let attempt = self.dropped.as_ref().map_or(0, |d| d.attempt + 1);
                    self.schedule_reconnect(attempt, window, cx);
                    cx.notify();
                    return;
                }
                if self.paged() && !self.opened {
                    let text = error.unwrap_or_else(|| {
                        hexa_i18n::t("The connection closed.", "Koneksi tertutup.").into()
                    });
                    self.logs.push(text.into());
                    self.prompt = None;
                    self.page = Page::Failed;
                    cx.notify();
                    return;
                }
                let message = match error {
                    Some(error) => {
                        self.terminal.update(cx, |t, cx| t.status_line(&error, cx));
                        hexa_i18n::t("[session failed]", "[sesi gagal]")
                    }
                    None => hexa_i18n::t("[session ended]", "[sesi berakhir]"),
                };
                self.terminal.update(cx, |t, cx| t.mark_exited(message, cx));
                cx.notify();
            }
        }
    }

    fn shell_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.failure = None;
        self.state = SshState::Connected;
        if self.dropped.take().is_some() || self.ever_opened {
            self.terminal.update(cx, |t, cx| t.reopen(cx));
            self.terminal.focus_handle(cx).focus(window, cx);
        }
        self.step = 2;
        self.page = Page::Progress;
        self.credentials = None;
        if !self.paged() {
            return self.reveal(window, cx);
        }
        self.finish(window, cx, |this, window, cx| this.reveal(window, cx));
    }

    /// Runs the bar to its end, then `then`.
    fn finish(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.finishing {
            return;
        }
        self.finishing = true;
        self.fill.retarget(1., FINISH);
        cx.notify();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                cx.background_executor()
                    .timer(FINISH + Duration::from_millis(60))
                    .await;
                _ = this.update_in(cx, |this, window, cx| then(this, window, cx));
            },
        )
        .detach();
    }

    /// The terminal takes over from the connection page.
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opened {
            return;
        }
        self.opened = true;
        self.ever_opened = true;
        self.opened_at = Some(Instant::now());
        if let Some(text) = self.startup.take() {
            self.terminal.update(cx, |t, cx| t.run_text(&text, cx));
        }
        self.terminal.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Shows the login form (a password, or a key from the Keychain).
    fn ask_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.page = Page::Credentials;
        self.step = 1;
        self.asked = true;
        if self.credentials.is_none() {
            let user = self
                .params
                .as_ref()
                .map(|p| p.login.username.clone())
                .unwrap_or_default();
            let username = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hexa_i18n::t("Username", "Nama pengguna"))
                    .default_value(user)
            });
            let password = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder(hexa_i18n::t("Password:", "Password:"))
            });
            let subscriptions = vec![
                cx.subscribe_in(&password, window, Self::on_login_input),
                cx.subscribe_in(&username, window, Self::on_login_input),
            ];
            let focus = password.read(cx).focus_handle(cx);
            window.defer(cx, move |window, cx| focus.focus(window, cx));
            self.credentials = Some(Credentials {
                username,
                password,
                use_key: false,
                key: None,
                _subscriptions: subscriptions,
            });
        }
        cx.notify();
    }

    fn on_login_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::PressEnter { .. }) {
            // The input is mid-update; log in once it is done.
            let this = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.continue_login(true, window, cx));
            });
        }
    }

    /// The saved keys in the Keychain.
    fn keys(&self, cx: &App) -> Vec<hexa_vault::Identity> {
        self.vault
            .as_ref()
            .map(|v| v.read(cx).identities())
            .unwrap_or_default()
            .into_iter()
            .filter(|i| i.kind == IdentityKind::Key)
            .collect()
    }

    /// Logs in again with the form's password or key; `save` keeps it on
    /// the host.
    fn continue_login(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.credentials else {
            return;
        };
        let username = form.username.read(cx).value().trim().to_string();
        if username.is_empty() {
            return;
        }
        let (auth, saved) = if form.use_key {
            let Some(id) = form.key else {
                return;
            };
            self.identity = Some(id);
            let secret = self
                .vault
                .as_ref()
                .map(|v| v.update(cx, |v, _| v.secret(id)));
            match secret {
                Some(Ok(Secret::Key(text))) => (Auth::Key(text), SavedLogin::Key(id)),
                Some(Ok(Secret::Password(p))) => (Auth::Password(p), SavedLogin::Key(id)),
                Some(Err(err)) => {
                    self.logs.push(err.to_string().into());
                    cx.notify();
                    return;
                }
                None => return,
            }
        } else {
            let password = Zeroizing::new(form.password.read(cx).value().to_string());
            self.identity = None;
            (
                Auth::Password(password.clone()),
                SavedLogin::Password(password),
            )
        };
        if save && self.host_id != 0 {
            cx.emit(SshPanelEvent::SaveLogin {
                host_id: self.host_id,
                username: username.clone(),
                login: saved,
            });
        }
        self.restart(Some((username, auth)), window, cx);
    }

    /// Connects again, with a new login or the last one.
    fn restart(
        &mut self,
        login: Option<(String, Auth)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut params) = self.params.clone() else {
            return;
        };
        if let Some((username, auth)) = login {
            self.subtitle = format!("ssh, {username}").into();
            self.target = format!("{}@{}", username, params.login.target());
            params.login.username = username;
            params.login.auth = auth;
        }
        let (cols, rows) = self.size.get();
        params.cols = cols as u32;
        params.rows = rows as u32;
        self.params = Some(params.clone());
        let events = if self.shell {
            let (handle, events) = hexa_session::connect(params);
            *self.io.borrow_mut() = Some(handle);
            events
        } else {
            hexa_session::open_in_background(params.login)
        };
        self.decoder = self.encoding.map(Encoding::new_decoder);
        self.state = SshState::Connecting;
        self.failure = None;
        self.page = Page::Progress;
        self.prompt = None;
        self.step = 0;
        self.logs.clear();
        self._pump = Self::pump(events, window, cx);
        cx.notify();
    }

    /// SSH shells can log in again on their own after a drop.
    fn reconnects(&self) -> bool {
        self.kind == "ssh" && self.shell && self.params.is_some()
    }

    /// The session ended or dropped and can be connected again in place.
    pub fn can_reconnect(&self) -> bool {
        self.ever_opened && self.state == SshState::Closed && self.reconnects()
    }

    /// Counts down to the next reconnect.
    fn schedule_reconnect(&mut self, attempt: usize, window: &mut Window, cx: &mut Context<Self>) {
        let wait = Duration::from_secs(BACKOFF[attempt.min(BACKOFF.len() - 1)]);
        let at = Instant::now() + wait;
        let task = cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    let due = this.update(cx, |_, cx| {
                        cx.notify();
                        Instant::now() >= at
                    });
                    match due {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(_) => return,
                    }
                }
                _ = this.update_in(cx, |this, window, cx| this.check_network(window, cx));
            },
        );
        self.dropped = Some(Dropped {
            attempt,
            retry: Retry::At(at),
            _task: task,
        });
    }

    /// Makes sure the host answers before logging in; waits for the
    /// network when it does not.
    fn check_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(login) = self.params.as_ref().map(|p| p.login.clone()) else {
            return;
        };
        let Some(dropped) = &mut self.dropped else {
            return;
        };
        dropped.retry = Retry::Checking;
        let probe = hexa_session::reachable(&login);
        dropped._task = cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let mut up = probe.await.unwrap_or(false);
                if !up {
                    _ = this.update(cx, |this, cx| {
                        if let Some(d) = &mut this.dropped {
                            d.retry = Retry::Offline;
                        }
                        cx.notify();
                    });
                }
                while !up {
                    cx.background_executor().timer(NETWORK_POLL).await;
                    if this.upgrade().is_none() {
                        return;
                    }
                    up = hexa_session::reachable(&login).await.unwrap_or(false);
                }
                _ = this.update_in(cx, |this, window, cx| this.reconnect(window, cx));
            },
        );
        cx.notify();
    }

    /// Logs in again now, in the same terminal.
    pub fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state != SshState::Closed || !self.ever_opened || !self.reconnects() {
            return;
        }
        match &mut self.dropped {
            Some(dropped) => {
                dropped.retry = Retry::Connecting;
                dropped._task = Task::ready(());
            }
            None => {
                self.dropped = Some(Dropped {
                    attempt: 0,
                    retry: Retry::Connecting,
                    _task: Task::ready(()),
                });
            }
        }
        // The connection page runs again, as for a new session; the
        // terminal fades back in once the shell is up.
        self.opened = false;
        self.finishing = false;
        self.asked = false;
        self.fill = Fill::new();
        self.restart(None, window, cx);
    }

    /// Stops reconnecting on its own; the header still offers it.
    fn dismiss_reconnect(&mut self, cx: &mut Context<Self>) {
        if self
            .dropped
            .as_ref()
            .is_some_and(|d| d.retry != Retry::Connecting)
        {
            self.dropped = None;
            cx.notify();
        }
    }

    /// The notice over a dropped session, as Termius shows it: what is
    /// happening, the countdown, and the way out.
    fn render_dropped(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // While logging in again the connection page says it all.
        let dropped = self
            .dropped
            .as_ref()
            .filter(|d| d.retry != Retry::Connecting)?;
        let theme = cx.theme().clone();
        let (badge, detail): (AnyElement, SharedString) = match dropped.retry {
            Retry::At(at) => {
                let left = at
                    .saturating_duration_since(Instant::now())
                    .as_secs_f32()
                    .ceil()
                    .max(1.) as u64;
                (
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(left.to_string())
                        .into_any_element(),
                    hexa_i18n::tf!(
                        "Reconnecting in {left}s…",
                        "Menyambung ulang dalam {left} dtk…"
                    )
                    .into(),
                )
            }
            Retry::Checking => (
                Spinner::new().small().into_any_element(),
                hexa_i18n::t("Checking the network…", "Memeriksa jaringan…").into(),
            ),
            Retry::Offline => (
                Icon::new(IconName::WifiOff)
                    .small()
                    .text_color(theme.warning)
                    .into_any_element(),
                hexa_i18n::t(
                    "No network. Reconnects once it is back.",
                    "Tidak ada jaringan. Tersambung lagi saat kembali.",
                )
                .into(),
            ),
            Retry::Connecting => (
                Spinner::new().small().into_any_element(),
                hexa_i18n::t("Reconnecting…", "Menyambung ulang…").into(),
            ),
        };
        Some(
            div()
                .absolute()
                .left_3()
                .bottom_3()
                .child(
                    v_flex()
                        .id("dropped-notice")
                        .w(rems(21.))
                        .p_3()
                        .gap_3()
                        .rounded(theme.radius_lg)
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg()
                        .occlude()
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .size(rems(2.25))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .border_2()
                                        .border_color(if dropped.retry == Retry::Offline {
                                            theme.warning
                                        } else {
                                            theme.primary
                                        })
                                        .child(badge),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                            hexa_i18n::t("Session disconnected", "Sesi terputus"),
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(detail),
                                        ),
                                )
                                .child(
                                    Button::new("dropped-dismiss")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .tooltip(hexa_i18n::t(
                                            "Stop reconnecting",
                                            "Berhenti menyambung ulang",
                                        ))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.dismiss_reconnect(cx)
                                            }),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("dropped-reconnect")
                                        .primary()
                                        .small()
                                        .icon(IconName::RotateCcw)
                                        .label(hexa_i18n::t("Reconnect", "Sambung ulang"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.reconnect(window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("dropped-close")
                                        .small()
                                        .label(hexa_i18n::t("Close terminal", "Tutup terminal"))
                                        .on_click(
                                            cx.listener(|_, _, _, cx| {
                                                cx.emit(SshPanelEvent::Close)
                                            }),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Answers the key question; the connection goes on or stops.
    fn answer(&mut self, trust: bool, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prompt) = self.prompt.take() {
            prompt.answer(trust, save, window, cx);
        }
        cx.notify();
    }

    fn copy_logs(&self, cx: &mut App) {
        let text = self
            .logs
            .iter()
            .map(|l| l.as_ref())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// The connection page.
impl SshPanel {
    fn render_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let style = hexa_terminal::TerminalStyle::get(cx);
        let scheme = self.terminal.read(cx).scheme().or(style.scheme);
        let (bg, fg) = scheme.map_or((theme.background, theme.foreground), |s| {
            (s.background(), s.foreground())
        });
        let muted = fg.opacity(0.6);
        let failed = self.page == Page::Failed;
        // The scheme's own blue, as the terminal draws it, with white on it.
        let accent = if failed {
            theme.danger
        } else {
            scheme.map_or(theme.primary, |s| s.ansi(4))
        };
        let on_accent = gpui_kit::white();
        let surface = fg.opacity(0.06);

        let header = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(if self.kind == "telnet" || self.os.is_empty() {
                div()
                    .size(rems(2.75))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme.radius_lg)
                    .bg(accent)
                    .text_color(on_accent)
                    .child(Icon::new(if self.kind == "telnet" {
                        IconName::Cable
                    } else {
                        IconName::Server
                    }))
            } else {
                hexa_theme::os::host_tile(&self.os, rems(2.75), cx)
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(self.label.clone()),
                    )
                    .child(div().text_xs().text_color(muted).truncate().child(format!(
                        "{} {}:{}",
                        if self.shell {
                            self.kind.to_uppercase()
                        } else {
                            "SFTP".into()
                        },
                        self.host,
                        self.port
                    ))),
            )
            .child(if failed {
                Button::new("copy-logs")
                    .small()
                    .label(hexa_i18n::t("Copy logs", "Salin log"))
                    .on_click(cx.listener(|this, _, _, cx| this.copy_logs(cx)))
            } else {
                Button::new("show-logs")
                    .small()
                    .selected(self.show_logs)
                    .label(if self.show_logs {
                        hexa_i18n::t("Hide logs", "Sembunyikan log")
                    } else {
                        hexa_i18n::t("Show logs", "Lihat log")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_logs = !this.show_logs;
                        cx.notify();
                    }))
            });

        // Connect, log in, shell: a dot each on one line, filled as it goes.
        let asked = self.asked || failed;
        let reached = match (failed, asked, self.step) {
            (true, _, _) => 2,
            (false, false, 1) => 0,
            (_, _, step) => step,
        };
        // The step being worked on spins until it is done or needs an answer.
        let working = self.page == Page::Progress && self.prompt.is_none();
        // Solid, so the line does not show through a dot still to come.
        let idle = bg.blend(fg.opacity(0.18));
        let dot = |ix: u8, icon: IconName| {
            let on = ix <= reached;
            let spin = working && ix == reached;
            div()
                .size(rems(1.75))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(if on { accent } else { idle })
                .text_color(if on { on_accent } else { muted })
                .map(|this| {
                    if spin {
                        this.child(
                            Spinner::new()
                                .icon(Icon::new(IconName::LoaderCircle))
                                .color(on_accent)
                                .xsmall(),
                        )
                    } else {
                        this.child(Icon::new(icon).xsmall())
                    }
                })
        };
        // Where the bar heads: most of the way to the next dot while a
        // step works, the end once the shell is up or it failed.
        let (target, duration) = if failed || self.finishing {
            (1., Duration::from_millis(320))
        } else if asked && reached == 0 {
            (0.4, Duration::from_secs(4))
        } else if asked {
            (
                if self.prompt.is_some() || self.page == Page::Credentials {
                    0.5
                } else {
                    0.85
                },
                Duration::from_secs(3),
            )
        } else {
            (0.8, Duration::from_secs(5))
        };
        self.fill.retarget(target, duration);
        let fill = self.fill;
        // The line runs from the first dot's center to the last one's,
        // under the dots, and fills from the left.
        let half = rems(0.875);
        let bar = div().h_full().rounded_full().bg(accent).with_animation(
            ("connection-fill", self.fill.generation),
            Animation::new(self.fill.duration.max(Duration::from_millis(1)))
                .with_easing(ease_out_quint()),
            move |bar, delta| bar.w(relative(fill.at(delta))),
        );
        let track = div()
            .absolute()
            .left(half)
            .right(half)
            .top(rems(0.775))
            .h(rems(0.2))
            .rounded_full()
            .bg(idle)
            .child(bar);
        let progress = h_flex()
            .relative()
            .w_full()
            .items_center()
            .justify_between()
            .child(track)
            .child(dot(0, IconName::Plug))
            .when(asked, |this| this.child(dot(1, IconName::KeyRound)))
            .child(dot(2, IconName::SquareTerminal));

        let logs = v_flex()
            .id("connection-logs")
            .w_full()
            .max_h(rems(18.))
            .overflow_y_scroll()
            .gap_1()
            .p_4()
            .rounded(theme.radius_lg)
            .bg(surface)
            .text_sm()
            .children(self.logs.iter().map(|l| div().child(l.clone())));

        let close = Button::new("connection-close")
            .label(hexa_i18n::t("Close", "Tutup"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SshPanelEvent::Close)));

        let body = match self.page {
            Page::Failed => v_flex()
                .w_full()
                .gap_4()
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.danger)
                        .child(hexa_i18n::t(
                            "Connection failed with connection log:",
                            "Koneksi gagal, ini lognya:",
                        )),
                )
                .child(logs)
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(close)
                        .when(self.host_id != 0, |this| {
                            let id = self.host_id;
                            this.child(
                                Button::new("connection-edit-host")
                                    .label(hexa_i18n::t("Edit host", "Edit host"))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(SshPanelEvent::EditHost(id))
                                    })),
                            )
                        })
                        .child(div().flex_1())
                        .when(self.params.is_some(), |this| {
                            this.child(
                                Button::new("connection-start-over")
                                    .primary()
                                    .label(hexa_i18n::t("Start over", "Mulai lagi"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.can_reconnect() {
                                            this.reconnect(window, cx)
                                        } else {
                                            this.restart(None, window, cx)
                                        }
                                    })),
                            )
                        }),
                )
                .into_any_element(),
            Page::Credentials => self
                .render_credentials(close, surface, fg, cx)
                .into_any_element(),
            Page::Progress => match self.prompt.clone().filter(|p| !p.answered()) {
                Some(prompt) => self
                    .render_host_key(&prompt, close, surface, fg, cx)
                    .into_any_element(),
                None => v_flex()
                    .w_full()
                    .gap_4()
                    .when(self.show_logs, |this| this.child(logs))
                    .child(h_flex().child(close))
                    .into_any_element(),
            },
        };

        v_flex()
            .id("connection-page")
            .track_focus(&self.page_focus)
            .size_full()
            .bg(bg)
            .text_color(fg)
            .items_center()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(31.))
                    .mt(rems(7.))
                    .mb(rems(4.))
                    .px_4()
                    .gap_6()
                    .child(header)
                    .child(progress)
                    .child(body),
            )
    }

    fn render_credentials(
        &self,
        close: Button,
        surface: Hsla,
        fg: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(form) = &self.credentials else {
            return v_flex();
        };
        let use_key = form.use_key;
        let chosen = form.key;
        let ask_username = self
            .params
            .as_ref()
            .is_none_or(|p| p.login.username.is_empty());
        let keys = self.keys(cx);
        let ready = !use_key || chosen.is_some();
        let tab = |id: &'static str,
                   icon: IconName,
                   label: &'static str,
                   on: bool,
                   key: bool,
                   cx: &mut Context<Self>| {
            Button::new(id)
                .flex_1()
                .ghost()
                .small()
                .icon(icon)
                .label(label)
                .selected(on)
                .when(on, |b| b.text_color(theme.primary))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.credentials {
                        form.use_key = key;
                    }
                    cx.notify();
                }))
        };
        let save_label = if self.host_id != 0 {
            hexa_i18n::t("Continue & Save", "Lanjut & Simpan")
        } else {
            hexa_i18n::t("Continue", "Lanjut")
        };
        let password_tab = tab(
            "login-password",
            IconName::Lock,
            hexa_i18n::t("Password", "Password"),
            !use_key,
            false,
            cx,
        );
        let key_tab = tab(
            "login-key",
            IconName::KeyRound,
            hexa_i18n::t("Public Key", "Public Key"),
            use_key,
            true,
            cx,
        );
        let choices: Vec<AnyElement> = keys
            .into_iter()
            .map(|key| {
                let id = key.id;
                let on = chosen == Some(id);
                let kind = key
                    .public_key
                    .as_deref()
                    .and_then(|k| k.split_whitespace().next())
                    .unwrap_or("key")
                    .to_string();
                h_flex()
                    .id(("login-key-item", id as u64))
                    .gap_3()
                    .p_3()
                    .rounded(theme.radius_lg)
                    .bg(surface)
                    .border_1()
                    .border_color(if on { theme.primary } else { surface })
                    .cursor_pointer()
                    .hover(|s| s.bg(fg.opacity(0.1)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(form) = &mut this.credentials {
                            form.key = Some(id);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(rems(2.25))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(theme.radius_lg)
                            .bg(theme.info)
                            .text_color(theme.info_foreground)
                            .child(Icon::new(IconName::KeyRound)),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(key.name.clone()),
                            )
                            .child(div().text_xs().text_color(fg.opacity(0.6)).child(kind)),
                    )
                    .into_any_element()
            })
            .collect();
        let panel = cx.entity().downgrade();
        v_flex()
            .w_full()
            .gap_4()
            .child(
                h_flex()
                    .w_full()
                    .p_0p5()
                    .gap_0p5()
                    .rounded(theme.radius_lg)
                    .bg(surface)
                    .child(password_tab)
                    .child(key_tab),
            )
            .when(ask_username, |this| this.child(Input::new(&form.username)))
            .map(|this| {
                if !use_key {
                    this.child(Input::new(&form.password).mask_toggle())
                } else if choices.is_empty() {
                    this.child(
                        div()
                            .text_sm()
                            .text_color(fg.opacity(0.6))
                            .child(hexa_i18n::t(
                                "No keys in the Keychain yet.",
                                "Belum ada key di Keychain.",
                            )),
                    )
                } else {
                    this.child(v_flex().gap_2().children(choices))
                }
            })
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(close)
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .gap_px()
                            .child(
                                Button::new("login-continue-save")
                                    .primary()
                                    .disabled(!ready)
                                    .label(save_label)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.continue_login(true, window, cx)
                                    })),
                            )
                            .when(self.host_id != 0, |this| {
                                this.child(
                                    Button::new("login-continue-more")
                                        .primary()
                                        .disabled(!ready)
                                        .icon(IconName::ChevronDown)
                                        .dropdown_menu(move |menu, _, _| {
                                            let panel = panel.clone();
                                            menu.item(
                                                PopupMenuItem::new(hexa_i18n::t(
                                                    "Continue without saving",
                                                    "Lanjut tanpa menyimpan",
                                                ))
                                                .on_click(move |_, window, cx| {
                                                    let panel = panel.clone();
                                                    window.defer(cx, move |window, cx| {
                                                        let _ = panel.update(cx, |p, cx| {
                                                            p.continue_login(false, window, cx)
                                                        });
                                                    });
                                                }),
                                            )
                                        }),
                                )
                            }),
                    ),
            )
    }

    fn render_host_key(
        &self,
        prompt: &HostKeyPrompt,
        close: Button,
        surface: Hsla,
        fg: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = fg.opacity(0.6);
        v_flex()
            .w_full()
            .gap_4()
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_lg)
                    .bg(surface)
                    .when(prompt.changed, |this| {
                        this.border_1().border_color(theme.danger)
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if prompt.changed {
                                Icon::new(IconName::TriangleAlert).text_color(theme.danger)
                            } else {
                                Icon::new(IconName::ShieldCheck).text_color(muted)
                            })
                            .child(prompt.title.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(prompt.description.clone()),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded(theme.radius)
                            .bg(surface)
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(prompt.fingerprint.clone()),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(close.on_click(
                        cx.listener(|this, _, window, cx| this.answer(false, false, window, cx)),
                    ))
                    .child(div().flex_1())
                    .when(!prompt.changed, |this| {
                        this.child(
                            Button::new("host-key-once")
                                .label(hexa_i18n::t("Continue", "Lanjut"))
                                .tooltip(hexa_i18n::t(
                                    "Connect this time without saving the key",
                                    "Sambung kali ini tanpa menyimpan kunci",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.answer(true, false, window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("host-key-save")
                            .with_variant(if prompt.changed {
                                ButtonVariant::Danger
                            } else {
                                ButtonVariant::Primary
                            })
                            .label(if prompt.changed {
                                hexa_i18n::t("Replace saved key", "Ganti kunci tersimpan")
                            } else {
                                hexa_i18n::t("Add and continue", "Simpan dan lanjut")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.answer(true, true, window, cx)
                            })),
                    ),
            )
    }
}

impl Focusable for SshPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if !self.shows_connection_page() {
            return self.terminal.focus_handle(cx);
        }
        if self.page == Page::Credentials
            && let Some(form) = &self.credentials
            && !form.use_key
        {
            return form.password.focus_handle(cx);
        }
        self.page_focus.clone()
    }
}

impl BasePanel for SshPanel {
    fn panel_name(&self) -> &'static str {
        "SshPanel"
    }

    fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if active {
            self.focus_handle(cx).focus(window, cx);
        }
    }
}

impl Panel for SshPanel {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.label.clone())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.label.clone()
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for SshPanel {}

impl Render for SshPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = self.render_dropped(cx);
        if self.shows_connection_page() {
            let page = self.render_page(cx).into_any_element();
            return match notice {
                Some(notice) => div()
                    .relative()
                    .size_full()
                    .child(page)
                    .child(notice)
                    .into_any_element(),
                None => page,
            };
        }
        // A short fade and rise as the terminal takes over the page.
        let body = match self.opened_at.filter(|at| at.elapsed() < REVEAL * 2) {
            Some(_) => div()
                .relative()
                .size_full()
                .child(self.terminal.clone())
                .with_animation(
                    "terminal-open",
                    Animation::new(REVEAL).with_easing(ease_out_quint()),
                    |this, delta| {
                        this.opacity(0.35 + 0.65 * delta)
                            .top(rems(0.75 * (1. - delta)))
                    },
                )
                .into_any_element(),
            None => self.terminal.clone().into_any_element(),
        };
        match notice {
            Some(notice) => div()
                .relative()
                .size_full()
                .child(body)
                .child(notice)
                .into_any_element(),
            None => body,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::charset;

    #[test]
    fn charsets_resolve_and_round_trip() {
        assert!(charset("").is_none());
        assert!(charset("UTF-8").is_none());
        let sjis = charset("Shift_JIS").unwrap();
        let (bytes, _, _) = sjis.encode("こんにちは");
        let mut decoder = sjis.new_decoder();
        let mut text = String::with_capacity(decoder.max_utf8_buffer_length(bytes.len()).unwrap());
        // Split mid-character: the decoder keeps the half for the next chunk.
        let _ = decoder.decode_to_string(&bytes[..3], &mut text, false);
        let _ = decoder.decode_to_string(&bytes[3..], &mut text, false);
        assert_eq!(text, "こんにちは");
        assert!(charset("KOI8-R").is_some());
    }
}
