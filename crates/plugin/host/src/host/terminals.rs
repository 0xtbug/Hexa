//! Terminal tabs plugins open (`terminals`): where each one's input goes
//! and who may write to it. The app draws them.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::Context;
use hexa_plugin_runtime::{
    Event, TERMINALS_MAX, TerminalSource, append_line, terminal_input_event, terminal_opened_event,
};
use hexa_session::WeakConnection;
use hexa_terminal::LocalProgram;
use tokio::sync::Semaphore;

use super::programs::Call;
use super::{PluginHost, PluginHostEvent};
use crate::exec::HostOp;
use crate::sockets::{budget, weight};
use crate::worker::Request;

/// What the app connects a plugin's terminal to.
#[derive(Clone, Debug)]
pub enum TerminalStart {
    /// The plugin: input goes to [`PluginHost::terminal_input`], and
    /// output comes as [`PluginHostEvent::TerminalData`].
    Plugin,
    Program(LocalProgram),
    /// A command on this session's server.
    Remote {
        session: u64,
        command: String,
    },
}

struct Own {
    plugin_id: String,
    /// The plugin itself is the other end.
    by_plugin: bool,
    /// For input the plugin hasn't handled yet.
    room: Arc<Semaphore>,
}

#[derive(Default)]
pub(super) struct Terminals {
    open: HashMap<u64, Own>,
    /// Asked for, and no window has taken it yet: whether the plugin is
    /// the other end.
    opens: Vec<(String, u32, bool)>,
    /// Taken by a window that hasn't answered.
    taken: Vec<(String, u32, bool)>,
    /// Terminals whose plugin stopped; the app is told on the next poll.
    orphans: Vec<u64>,
}

impl Terminals {
    pub(super) fn is_own(&self, plugin_id: &str, session: u64) -> bool {
        self.open
            .get(&session)
            .is_some_and(|own| own.plugin_id == plugin_id)
    }

    pub(super) fn forget_plugin(&mut self, plugin_id: &str) {
        self.opens.retain(|(p, ..)| p != plugin_id);
        self.taken.retain(|(p, ..)| p != plugin_id);
        self.open.retain(|session, own| {
            let gone = own.plugin_id == plugin_id;
            if gone && own.by_plugin {
                self.orphans.push(*session);
            }
            !gone
        });
    }

    /// Whether plugins draw any terminal, which should feel quick.
    pub(super) fn busy(&self) -> bool {
        self.open.values().any(|own| own.by_plugin)
    }
}

impl PluginHost {
    #[allow(clippy::too_many_arguments, reason = "one effect's fields")]
    pub(super) fn request_terminal(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        title: String,
        source: TerminalSource,
        cx: &mut Context<Self>,
    ) {
        match source {
            TerminalSource::Plugin => {
                self.open_terminal(plugin_id, request, title, TerminalStart::Plugin, cx);
            }
            TerminalSource::Program(command) => {
                let call = Call::Terminal {
                    request,
                    title,
                    command,
                };
                self.request_program(plugin_id, plugin_name, call, cx);
            }
            TerminalSource::Remote { session, command } => {
                let Some(info) = self.sessions.iter().find(|s| s.id == session).cloned() else {
                    let closed = "the session is closed";
                    return self.terminal_failed(plugin_id, request, closed);
                };
                let op = HostOp::Terminal { title, command };
                self.request_op(plugin_id, plugin_name, request, info, op, cx);
            }
        }
    }

    pub(super) fn terminal_failed(&self, plugin_id: &str, request: u32, why: &str) {
        let failed = terminal_opened_event(request, Err(why.to_string()));
        self.send_event(plugin_id, failed);
    }

    pub(super) fn open_terminal(
        &mut self,
        plugin_id: &str,
        request: u32,
        title: String,
        start: TerminalStart,
        cx: &mut Context<Self>,
    ) {
        let open = |(p, ..): &&(String, u32, bool)| p == plugin_id;
        let count = self
            .terminals
            .open
            .values()
            .filter(|own| own.plugin_id == plugin_id)
            .count()
            + self.terminals.opens.iter().filter(open).count()
            + self.terminals.taken.iter().filter(open).count();
        if count >= TERMINALS_MAX {
            let why = format!("at most {TERMINALS_MAX} terminals; close one first");
            return self.terminal_failed(plugin_id, request, &why);
        }
        let by_plugin = matches!(start, TerminalStart::Plugin);
        self.terminals
            .opens
            .push((plugin_id.to_string(), request, by_plugin));
        cx.emit(PluginHostEvent::OpenTerminal {
            plugin_id: plugin_id.to_string(),
            plugin_name: self.name_of(plugin_id),
            request,
            title,
            start,
        });
    }

    /// Claims a [`PluginHostEvent::OpenTerminal`] for the calling window;
    /// false when another window has it.
    pub fn take_terminal(&mut self, plugin_id: &str, request: u32) -> bool {
        let found = self
            .terminals
            .opens
            .iter()
            .position(|(p, r, _)| p == plugin_id && *r == request);
        if let Some(ix) = found {
            let open = self.terminals.opens.remove(ix);
            self.terminals.taken.push(open);
        }
        found.is_some()
    }

    /// The new terminal's session id, or why there is none.
    pub fn answer_terminal(&mut self, plugin_id: &str, request: u32, result: Result<u64, String>) {
        let taken = self
            .terminals
            .taken
            .iter()
            .position(|(p, r, _)| p == plugin_id && *r == request);
        let Some(ix) = taken else {
            // The plugin stopped meanwhile.
            self.terminals.orphans.extend(result.ok());
            return;
        };
        let (_, _, by_plugin) = self.terminals.taken.remove(ix);
        if let Ok(session) = &result {
            self.terminals.open.insert(
                *session,
                Own {
                    plugin_id: plugin_id.to_string(),
                    by_plugin,
                    room: budget(),
                },
            );
        }
        self.send_event(plugin_id, terminal_opened_event(request, result));
    }

    /// Fails the opens no window took since the last poll, and ends the
    /// terminals of stopped plugins.
    pub(super) fn settle_terminals(&mut self, cx: &mut Context<Self>) {
        for (plugin_id, request, _) in std::mem::take(&mut self.terminals.opens) {
            self.terminal_failed(&plugin_id, request, "no Hexa window could open it");
        }
        for session in std::mem::take(&mut self.terminals.orphans) {
            cx.emit(PluginHostEvent::TerminalFinish {
                session,
                message: Some(
                    hexa_i18n::t("[the plugin stopped]", "[plugin berhenti]").to_string(),
                ),
            });
        }
    }

    /// What the user typed into a terminal the plugin draws.
    pub fn terminal_input(&self, session: u64, data: Vec<u8>) {
        let Some(own) = self.terminals.open.get(&session).filter(|o| o.by_plugin) else {
            return;
        };
        let Ok(room) = own.room.clone().try_acquire_many_owned(weight(data.len())) else {
            return append_line(
                &self.registry.log_path(&own.plugin_id),
                &format!("terminals: input for {session} dropped, too much is waiting"),
            );
        };
        if let Some(worker) = self.workers.get(&own.plugin_id) {
            let event = terminal_input_event(session, data);
            worker.send(Request::Sized(event, Arc::new(room)));
        }
    }

    pub fn terminal_resized(&self, session: u64, columns: u16, rows: u16) {
        if let Some(own) = self.terminals.open.get(&session).filter(|o| o.by_plugin) {
            let event = Event::TerminalResized((session, columns, rows));
            self.send_event(&own.plugin_id, event);
        }
    }

    pub(super) fn terminal_closed(&mut self, session: u64) {
        if let Some(own) = self.terminals.open.remove(&session) {
            self.send_event(&own.plugin_id, Event::TerminalClosed(session));
        }
    }

    pub(super) fn write_terminal(
        &self,
        plugin_id: &str,
        session: u64,
        data: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        if self.terminals.is_own(plugin_id, session) {
            cx.emit(PluginHostEvent::TerminalData { session, data });
        }
    }

    pub(super) fn finish_terminal(
        &self,
        plugin_id: &str,
        session: u64,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.terminals.is_own(plugin_id, session) {
            cx.emit(PluginHostEvent::TerminalFinish { session, message });
        }
    }

    /// The connection of an open SSH session.
    pub fn connection(&self, session: u64) -> Option<WeakConnection> {
        self.connections.get(&session).cloned()
    }
}
