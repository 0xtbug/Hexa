//! The open sessions, and what plugins do on them: commands, watching the
//! output, typing, and which hosts the user allowed.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use gpui_kit::*;
use hexa_plugin_runtime::{
    Event, SessionInfo, exec_done_event, input_sent_event, password_sent_event,
    session_activated_event, session_opened_event, watch_done_event,
};
use hexa_session::WeakConnection;

use super::PluginHost;
use super::event::PluginHostEvent;
use crate::Permission;
use crate::exec::{Approval, Capability, GateDecision, GrantKey, Pending as ExecPending};
use crate::terminal::OutputTap;
use crate::worker::Request;

impl PluginHost {
    #[allow(clippy::too_many_arguments, reason = "one effect's fields")]
    pub(super) fn request_exec(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        session: u64,
        command: &str,
        timeout_ms: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self.sessions.iter().find(|s| s.id == session).cloned() else {
            self.send_event(
                plugin_id,
                exec_done_event(request, Err("the session is closed".into())),
            );
            return;
        };
        match self
            .gate
            .request(plugin_id, request, &info, command, timeout_ms)
        {
            GateDecision::Run => self.spawn_exec(ExecPending {
                plugin_id: plugin_id.to_string(),
                request,
                session,
                command: command.to_string(),
                timeout_ms,
            }),
            GateDecision::Ask { host_label } => cx.emit(PluginHostEvent::ApproveHost {
                plugin_id: plugin_id.to_string(),
                plugin_name: plugin_name.to_string(),
                host_label,
                key: GrantKey::of(&info),
                kind: info.kind,
                capability: Capability::RemoteExec,
            }),
            GateDecision::Queue => {}
        }
    }

    pub(super) fn spawn_exec(&self, pending: ExecPending) {
        let connection = self.connections.get(&pending.session).cloned();
        let done = self.exec_done.0.clone();
        hexa_session::runtime().spawn(async move {
            let result = crate::exec::run(connection, pending.command, pending.timeout_ms).await;
            let _ = done.send((pending.plugin_id, pending.request, result));
        });
    }

    /// The user answered an [`PluginHostEvent::ApproveHost`] dialog.
    pub fn answer_host(
        &mut self,
        plugin_id: &str,
        capability: Capability,
        key: GrantKey,
        approval: Approval,
    ) {
        if let (Approval::Always, GrantKey::Host(host)) = (approval, key)
            && self.workers.contains_key(plugin_id)
        {
            let _ = self.store.grant_host(plugin_id, host, capability.as_str());
        }
        let answered = self.gate.answer(plugin_id, capability, key, approval);
        for pending in answered.denied {
            self.send_event(
                plugin_id,
                exec_done_event(pending.request, Err("denied by the user".into())),
            );
        }
        for pending in answered.run {
            self.spawn_exec(pending);
        }
        for (request, _) in answered.watch_denied {
            self.send_event(
                plugin_id,
                watch_done_event(request, Err("denied by the user".into())),
            );
        }
        for (request, session) in answered.watch_allowed {
            self.start_watch(plugin_id, request, session);
        }
        for request in answered.input_denied {
            self.send_event(
                plugin_id,
                input_sent_event(request, Err("denied by the user".into())),
            );
        }
        // Sent on the next poll, which can emit to the app.
        for (request, session, text) in answered.input_allowed {
            self.allowed_input
                .push((plugin_id.to_string(), request, session, text));
        }
        self.release_ops(plugin_id, answered.ops_allowed, answered.ops_denied);
    }

    #[allow(clippy::too_many_arguments, reason = "one effect's fields")]
    pub(super) fn request_input(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        session: u64,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self.sessions.iter().find(|s| s.id == session).cloned() else {
            self.send_event(
                plugin_id,
                input_sent_event(request, Err("the session is closed".into())),
            );
            return;
        };
        match self.gate.request_input(plugin_id, request, &info, &text) {
            GateDecision::Run => self.start_input(plugin_id, request, session, text, cx),
            GateDecision::Ask { host_label } => cx.emit(PluginHostEvent::ApproveHost {
                plugin_id: plugin_id.to_string(),
                plugin_name: plugin_name.to_string(),
                host_label,
                key: GrantKey::of(&info),
                kind: info.kind,
                capability: Capability::TerminalWrite,
            }),
            GateDecision::Queue => {}
        }
    }

    /// Hands allowed input to the window holding the session.
    pub(super) fn start_input(
        &mut self,
        plugin_id: &str,
        request: u32,
        session: u64,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if !self.sessions.iter().any(|s| s.id == session) {
            self.send_event(
                plugin_id,
                input_sent_event(request, Err("the session is closed".into())),
            );
            return;
        }
        cx.emit(PluginHostEvent::SendInput {
            plugin_id: plugin_id.to_string(),
            request,
            session,
            text,
        });
    }

    /// The app typed (or couldn't type) a plugin's input.
    pub fn answer_input(&self, plugin_id: &str, request: u32, result: Result<(), String>) {
        self.send_event(plugin_id, input_sent_event(request, result));
    }

    pub(super) fn request_watch(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        session: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self.sessions.iter().find(|s| s.id == session).cloned() else {
            self.send_event(
                plugin_id,
                watch_done_event(request, Err("the session is closed".into())),
            );
            return;
        };
        match self.gate.request_watch(plugin_id, request, &info) {
            GateDecision::Run => self.start_watch(plugin_id, request, session),
            GateDecision::Ask { host_label } => cx.emit(PluginHostEvent::ApproveHost {
                plugin_id: plugin_id.to_string(),
                plugin_name: plugin_name.to_string(),
                host_label,
                key: GrantKey::of(&info),
                kind: info.kind,
                capability: Capability::TerminalRead,
            }),
            GateDecision::Queue => {}
        }
    }

    /// Starts sending the session's output to the plugin.
    pub(super) fn start_watch(&mut self, plugin_id: &str, request: u32, session: u64) {
        if !self.sessions.iter().any(|s| s.id == session) {
            self.send_event(
                plugin_id,
                watch_done_event(request, Err("the session is closed".into())),
            );
            return;
        }
        self.watchers.watch(plugin_id, session);
        self.send_event(plugin_id, watch_done_event(request, Ok(())));
    }

    /// The app tried to type the password for a [`PluginHostEvent::SendPassword`].
    pub fn answer_password(&self, plugin_id: &str, request: u32, result: Result<(), String>) {
        self.send_event(plugin_id, password_sent_event(request, result));
    }

    /// Sessions some plugin watches. The app puts [`Self::output_tap`] on
    /// these sessions' terminals and takes it off the others.
    pub fn watched_sessions(&self) -> HashSet<u64> {
        self.watchers.sessions()
    }

    /// What the app puts on a watched session's terminal.
    pub fn output_tap(&self, session: u64) -> OutputTap {
        self.watchers.tap(session)
    }

    /// The app's open sessions changed (or the active one did). Plugins
    /// with the `sessions` permission get the new list and events.
    pub fn set_sessions(
        &mut self,
        active: Option<u64>,
        list: Vec<SessionInfo>,
        connections: HashMap<u64, WeakConnection>,
    ) {
        let mut events = Vec::new();
        for session in &list {
            if !self.sessions.iter().any(|s| s.id == session.id) {
                events.push(session_opened_event(session));
            }
        }
        for session in &self.sessions {
            if !list.iter().any(|s| s.id == session.id) {
                events.push(Event::SessionClosed(session.id));
            }
        }
        if active != self.active_session {
            events.push(session_activated_event(
                active.and_then(|id| list.iter().find(|s| s.id == id)),
            ));
        }
        let changed = !events.is_empty() || list != self.sessions;
        self.sessions = list;
        self.active_session = active;
        self.connections = connections;
        for event in &events {
            if let Event::SessionClosed(session) = event {
                self.watchers.forget_session(*session);
                self.gate.forget_session(*session);
                self.reach.forget_session(*session);
                self.lines.forget_session(*session);
                self.terminal_closed(*session);
            }
        }
        if !changed {
            return;
        }
        for (id, worker) in &self.workers {
            let allowed = self
                .registry
                .get(id)
                .is_some_and(|p| p.granted().contains(&Permission::Sessions));
            if !allowed {
                continue;
            }
            worker.send(Request::Sessions {
                active: self.active_session,
                list: self.sessions.clone(),
            });
            for event in &events {
                worker.send(Request::Event(event.clone()));
            }
        }
    }

    /// Saved hosts the plugin may use `capability` on, with their names.
    pub fn host_grants(&self, plugin_id: &str, capability: Capability) -> Vec<(i64, String)> {
        let hosts = self.store.hosts().unwrap_or_default();
        self.store
            .host_grants(plugin_id, capability.as_str())
            .unwrap_or_default()
            .into_iter()
            .map(|id| {
                let name = hosts
                    .iter()
                    .find(|h| h.id == id)
                    .map_or_else(|| format!("#{id}"), |h| h.label.clone());
                (id, name)
            })
            .collect()
    }

    pub fn revoke_host(
        &mut self,
        plugin_id: &str,
        capability: Capability,
        host_id: i64,
    ) -> Result<()> {
        self.store
            .revoke_host(plugin_id, host_id, capability.as_str())?;
        self.gate.revoke(plugin_id, capability, host_id);
        for session in self.sessions.iter().filter(|s| s.host_id == Some(host_id)) {
            if capability == Capability::TerminalRead {
                // Stops at once, unsent output included.
                self.watchers.unwatch(plugin_id, session.id);
            }
            if capability == Capability::TerminalIntercept {
                self.lines.unwatch(plugin_id, session.id);
            }
            self.gate.forget_once(plugin_id, capability, session.id);
        }
        Ok(())
    }
}
