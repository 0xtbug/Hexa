//! A terminal tab a plugin opened: drawn by the plugin itself, by a program
//! on this PC, or by a command on a session's server.

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::*;
use hexa_plugin_host::{PluginHost, TerminalStart};
use hexa_session::{SessionEvent, SessionHandle, connect_command};
use hexa_terminal::{RemoteIo, TerminalEvent, TerminalView};

use crate::ssh::SshState;

/// The size a terminal has before its window tells it the real one.
const COLUMNS: u16 = 100;
const ROWS: u16 = 30;

enum Typed {
    Input(Vec<u8>),
    Size(u16, u16),
}

/// Queues what the user does, since [`RemoteIo`] can't reach the plugin
/// host itself.
struct ToPlugin(UnboundedSender<Typed>);

impl RemoteIo for ToPlugin {
    fn write(&self, bytes: Vec<u8>) {
        let _ = self.0.unbounded_send(Typed::Input(bytes));
    }

    fn resize(&self, columns: u16, lines: u16) {
        let _ = self.0.unbounded_send(Typed::Size(columns, lines));
    }

    // The plugin hears about it when the tab leaves the session list.
    fn close(&self) {}
}

struct ToServer(SessionHandle);

impl RemoteIo for ToServer {
    fn write(&self, bytes: Vec<u8>) {
        self.0.write(bytes);
    }

    fn resize(&self, columns: u16, lines: u16) {
        self.0.resize(columns.into(), lines.into());
    }

    fn close(&self) {
        self.0.close();
    }
}

pub struct PluginTerminal {
    title: SharedString,
    /// The plugin's name.
    owner: SharedString,
    terminal: Entity<TerminalView>,
    /// A remote command the server hasn't started yet.
    starting: bool,
    _changes: Subscription,
    /// Moves input or output; ends with the tab.
    _pump: Option<Task<()>>,
}

impl PluginTerminal {
    pub fn open(
        title: String,
        owner: String,
        start: TerminalStart,
        host: &Entity<PluginHost>,
        cx: &mut App,
    ) -> Result<Entity<Self>, String> {
        let title = SharedString::from(title);
        let owner = SharedString::from(owner);
        let make = |terminal: Entity<TerminalView>, cx: &mut Context<Self>| Self {
            title: title.clone(),
            owner: owner.clone(),
            _changes: cx.subscribe(&terminal, |_, _, _: &TerminalEvent, cx| cx.notify()),
            terminal,
            starting: false,
            _pump: None,
        };
        match start {
            TerminalStart::Program(program) => {
                let terminal =
                    TerminalView::program(program, cx).map_err(|err| format!("{err:#}"))?;
                Ok(cx.new(|cx| make(terminal, cx)))
            }
            TerminalStart::Plugin => {
                let (typed, mut waiting) = unbounded();
                let terminal = TerminalView::remote(ToPlugin(typed), title.clone(), cx);
                let host = host.downgrade();
                Ok(cx.new(|cx| {
                    let session = cx.entity_id().as_u64();
                    let pump = cx.spawn(async move |_, cx| {
                        while let Some(typed) = waiting.next().await {
                            let told = host.update(cx, |host, _| match typed {
                                Typed::Input(bytes) => host.terminal_input(session, bytes),
                                Typed::Size(columns, rows) => {
                                    host.terminal_resized(session, columns, rows)
                                }
                            });
                            if told.is_err() {
                                break;
                            }
                        }
                    });
                    Self {
                        _pump: Some(pump),
                        ..make(terminal, cx)
                    }
                }))
            }
            TerminalStart::Remote { session, command } => {
                let connection = host
                    .read(cx)
                    .connection(session)
                    .and_then(|weak| weak.upgrade())
                    .filter(|connection| !connection.is_closed())
                    .ok_or("the session is closed")?;
                let (handle, mut news) =
                    connect_command(connection, command, COLUMNS.into(), ROWS.into());
                let terminal = TerminalView::remote(ToServer(handle), title.clone(), cx);
                Ok(cx.new(|cx| {
                    let pump = cx.spawn(async move |this: WeakEntity<Self>, cx| {
                        while let Some(event) = news.next().await {
                            if this.update(cx, |this, cx| this.on_news(event, cx)).is_err() {
                                break;
                            }
                        }
                    });
                    Self {
                        starting: true,
                        _pump: Some(pump),
                        ..make(terminal, cx)
                    }
                }))
            }
        }
    }

    fn on_news(&mut self, event: SessionEvent, cx: &mut Context<Self>) {
        match event {
            SessionEvent::Opened => self.starting = false,
            SessionEvent::Data(bytes) => {
                self.starting = false;
                self.feed(&bytes, cx);
            }
            SessionEvent::Closed { error } => {
                self.starting = false;
                self.finish(error, cx);
            }
            // The connection was made and logged in to long ago.
            SessionEvent::Status(_)
            | SessionEvent::VerifyHostKey { .. }
            | SessionEvent::LoginRejected
            | SessionEvent::Connected(_) => {}
        }
        cx.notify();
    }

    pub fn feed(&self, bytes: &[u8], cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, cx| t.feed(bytes, cx));
    }

    /// Ends the terminal; the tab stays with what it shows.
    pub fn finish(&self, message: Option<String>, cx: &mut Context<Self>) {
        let message = message
            .unwrap_or_else(|| hexa_i18n::t("[session ended]", "[sesi berakhir]").to_string());
        self.terminal.update(cx, |t, cx| {
            if !t.has_exited() {
                t.mark_exited(message, cx);
            }
        });
        cx.notify();
    }

    pub fn terminal(&self) -> Entity<TerminalView> {
        self.terminal.clone()
    }

    pub fn label(&self) -> SharedString {
        self.title.clone()
    }

    pub fn subtitle(&self) -> SharedString {
        hexa_i18n::tf!("from {}", "dari {}", self.owner).into()
    }

    pub fn state(&self, cx: &App) -> SshState {
        if self.terminal.read(cx).has_exited() {
            SshState::Closed
        } else if self.starting {
            SshState::Connecting
        } else {
            SshState::Connected
        }
    }
}

impl Focusable for PluginTerminal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.terminal.focus_handle(cx)
    }
}

impl Render for PluginTerminal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.terminal.clone()
    }
}
