//! The host's side of what plugins do beyond their own pages: opening and
//! closing sessions, changing saved hosts, sockets, terminal highlights and
//! messages between plugins.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::Context;
use hexa_plugin_runtime::{
    Effect, Event, Highlight, HighlightColor, HostChange, HostEdit, MenuPick, Permission,
    SessionInfo, SessionKind, SocketTarget, append_line, host_edited_event, intercept_done_event,
    menu_picked_event, message_event, session_close_done_event, session_open_done_event,
    socket_closed_event, socket_data_event, socket_opened_event, terminal_opened_event,
};
use hexa_store::{Group, Host};
use tokio::sync::Semaphore;

use super::net::denied;
use super::{PluginHost, PluginHostEvent, ServerKey};
use crate::cert::Probe;
use crate::exec::HostOp;
use crate::sockets::{PLAIN_PIN, SocketNews, Sockets, budget, tls_probe, weight};
use crate::worker::Request;

const DENIED: &str = "denied by the user";
const LOCKED: &str = "the vault is locked";
/// Sessions one plugin may have opened and not closed.
const SESSIONS_MAX: usize = 8;
/// Host changes of one plugin that may wait for the user.
const EDITS_MAX: usize = 5;

/// A field a plugin's host change touches: its value now and the new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostField {
    pub name: &'static str,
    /// `None` for a new host.
    pub old: Option<String>,
    pub new: String,
}

/// What the host keeps for these calls.
#[derive(Default)]
pub(super) struct Reach {
    pub(super) sockets: Sockets,
    /// Room each plugin has for messages it hasn't handled yet.
    inbox: HashMap<String, Arc<Semaphore>>,
    /// Sessions the plugin may open, which no window has taken yet.
    opens: Vec<(String, u32)>,
    /// Sessions each plugin opened; it closes these without asking.
    opened: HashMap<String, HashSet<u64>>,
    /// Host changes behind a dialog.
    edits: HashMap<(String, u32), HostEdit>,
}

impl Reach {
    pub(super) fn forget_session(&mut self, session: u64) {
        for opened in self.opened.values_mut() {
            opened.remove(&session);
        }
    }
}

impl PluginHost {
    /// Handles the effects this module is about.
    pub(super) fn apply_reach(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        effect: Effect,
        cx: &mut Context<Self>,
    ) {
        match effect {
            Effect::OpenTab(tab) => cx.emit(PluginHostEvent::OpenTab {
                plugin_id: plugin_id.to_string(),
                tab,
            }),
            Effect::Highlights(rules) => {
                let rules = rules.into_iter().map(terminal_highlight).collect();
                hexa_terminal::set_plugin_highlights(plugin_id, rules);
                cx.refresh_windows();
            }
            Effect::OpenSession { request, host } => {
                self.request_session(plugin_id, plugin_name, request, host, cx);
            }
            Effect::CloseSession { request, session } => {
                self.request_close(plugin_id, plugin_name, request, session, cx);
            }
            Effect::EditHost { request, edit } => {
                self.request_edit(plugin_id, plugin_name, request, edit, cx);
            }
            Effect::SocketConnect { socket, target } => {
                self.request_socket(plugin_id, socket, target);
            }
            Effect::SocketSend { socket, data } => {
                if let Some(why) = self.reach.sockets.send(plugin_id, socket, data) {
                    self.send_event(plugin_id, socket_closed_event(socket, Some(why)));
                }
            }
            Effect::SocketClose { socket } => {
                self.reach.sockets.close(plugin_id, socket);
                self.drop_waiting_socket(plugin_id, socket);
            }
            Effect::Message { to, topic, data } => {
                self.pass_message(plugin_id, to.as_deref(), &topic, &data);
            }
            _ => {}
        }
    }

    pub(super) fn forget_reach(&mut self, plugin_id: &str) {
        self.reach.sockets.forget_plugin(plugin_id);
        self.reach.inbox.remove(plugin_id);
        self.reach.opened.remove(plugin_id);
        self.reach.opens.retain(|(p, _)| p != plugin_id);
        self.reach.edits.retain(|(p, _), _| p != plugin_id);
        hexa_terminal::set_plugin_highlights(plugin_id, Vec::new());
    }

    pub fn menu_picked(&self, plugin_id: &str, pick: MenuPick) {
        self.send_event(plugin_id, menu_picked_event(pick));
    }

    /// The user closed the plugin's tab.
    pub fn tab_closed(&self, plugin_id: &str, tab: &str) {
        self.send_event(plugin_id, Event::TabClosed(tab.to_string()));
    }

    // Sessions

    fn saved_host(&self, id: u64) -> Result<Host, String> {
        if !self.store.can_read_sealed() {
            return Err(LOCKED.into());
        }
        i64::try_from(id)
            .ok()
            .and_then(|id| self.store.host(id).ok().flatten())
            .ok_or_else(|| format!("no saved host {id}"))
    }

    fn request_session(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        host: u64,
        cx: &mut Context<Self>,
    ) {
        let open = self.reach.opened.get(plugin_id).map_or(0, HashSet::len);
        let found = if open >= SESSIONS_MAX {
            Err(format!(
                "at most {SESSIONS_MAX} sessions opened by a plugin; close one first"
            ))
        } else {
            self.saved_host(host)
        };
        match found {
            Ok(host) => {
                // Stands in for a session that isn't open yet, with an id no
                // real one has, like `request_switch` does for rules.
                let stand_in = SessionInfo {
                    id: u64::MAX - host.id as u64,
                    kind: SessionKind::Ssh,
                    host_id: Some(host.id),
                    label: host.label,
                    connected: false,
                };
                let op = HostOp::OpenSession { host: host.id };
                self.request_op(plugin_id, plugin_name, request, stand_in, op, cx);
            }
            Err(why) => self.send_event(plugin_id, session_open_done_event(request, Err(why))),
        }
    }

    pub(super) fn start_session(
        &mut self,
        plugin_id: &str,
        request: u32,
        host: i64,
        cx: &mut Context<Self>,
    ) {
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("sessions: open host {host}"),
        );
        self.reach.opens.push((plugin_id.to_string(), request));
        cx.emit(PluginHostEvent::OpenSession {
            plugin_id: plugin_id.to_string(),
            request,
            host_id: host,
        });
    }

    /// Claims a [`PluginHostEvent::OpenSession`] for the calling window;
    /// false when another window has it.
    pub fn take_open(&mut self, plugin_id: &str, request: u32) -> bool {
        let before = self.reach.opens.len();
        self.reach
            .opens
            .retain(|(p, r)| !(p == plugin_id && *r == request));
        self.reach.opens.len() != before
    }

    /// The new session's id, or why there is none.
    pub fn answer_open(&mut self, plugin_id: &str, request: u32, result: Result<u64, String>) {
        if let Ok(session) = &result
            && self.workers.contains_key(plugin_id)
        {
            self.reach
                .opened
                .entry(plugin_id.to_string())
                .or_default()
                .insert(*session);
        }
        self.send_event(plugin_id, session_open_done_event(request, result));
    }

    /// Fails the opens no window took since the last poll.
    pub(super) fn settle_opens(&mut self) {
        for (plugin_id, request) in std::mem::take(&mut self.reach.opens) {
            let none = Err("no Hexa window could open it".into());
            self.send_event(&plugin_id, session_open_done_event(request, none));
        }
    }

    fn request_close(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        session: u64,
        cx: &mut Context<Self>,
    ) {
        let own = self
            .reach
            .opened
            .get(plugin_id)
            .is_some_and(|opened| opened.contains(&session))
            || self.terminals.is_own(plugin_id, session);
        if own {
            return self.start_close(plugin_id, request, session, cx);
        }
        match self.sessions.iter().find(|s| s.id == session).cloned() {
            Some(info) => {
                self.request_op(
                    plugin_id,
                    plugin_name,
                    request,
                    info,
                    HostOp::CloseSession,
                    cx,
                );
            }
            None => {
                let closed = Err("the session is closed".into());
                self.send_event(plugin_id, session_close_done_event(request, closed));
            }
        }
    }

    pub(super) fn start_close(
        &mut self,
        plugin_id: &str,
        request: u32,
        session: u64,
        cx: &mut Context<Self>,
    ) {
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("sessions: close session {session}"),
        );
        cx.emit(PluginHostEvent::CloseSession { session });
        self.send_event(plugin_id, session_close_done_event(request, Ok(())));
    }

    pub(super) fn op_denied(&self, plugin_id: &str, request: u32, op: &HostOp) {
        let event = match op {
            HostOp::OpenSession { .. } => session_open_done_event(request, Err(DENIED.into())),
            HostOp::Intercept => intercept_done_event(request, Err(DENIED.into())),
            HostOp::Terminal { .. } => terminal_opened_event(request, Err(DENIED.into())),
            _ => session_close_done_event(request, Err(DENIED.into())),
        };
        self.send_event(plugin_id, event);
    }

    // Saved hosts

    fn request_edit(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        edit: HostEdit,
        cx: &mut Context<Self>,
    ) {
        let waiting = self
            .reach
            .edits
            .keys()
            .filter(|(p, _)| p == plugin_id)
            .count();
        let described = if waiting >= EDITS_MAX {
            Err(format!(
                "{EDITS_MAX} changes already wait for the user's answer"
            ))
        } else {
            self.describe_edit(&edit)
        };
        let (host_label, fields, sends_login) = match described {
            Ok(described) => described,
            Err(why) => {
                return self.send_event(plugin_id, host_edited_event(request, Err(why)));
            }
        };
        self.reach
            .edits
            .insert((plugin_id.to_string(), request), edit.clone());
        cx.emit(PluginHostEvent::ConfirmHostEdit {
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            request,
            host_label,
            edit,
            fields,
            sends_login,
        });
    }

    /// The host's name, what would change, and whether its saved login
    /// would go to another server afterwards.
    fn describe_edit(&self, edit: &HostEdit) -> Result<(String, Vec<HostField>, bool), String> {
        let (host, change) = match edit {
            HostEdit::Remove(id) => return Ok((self.saved_host(*id)?.label, Vec::new(), false)),
            HostEdit::Create(change) => {
                if !self.store.can_read_sealed() {
                    return Err(LOCKED.into());
                }
                (None, change)
            }
            HostEdit::Update(id, change) => (Some(self.saved_host(*id)?), change),
        };
        let group = match host.as_ref().and_then(|h| h.group_id) {
            Some(id) => {
                let groups = self.store.groups().map_err(|e| format!("{e:#}"))?;
                groups.into_iter().find(|g| g.id == id).map(|g| g.name)
            }
            None => None,
        };
        let mut fields = Vec::new();
        let mut field = |name, new: Option<String>, old: Option<String>| {
            if let Some(new) = new
                && old.as_ref() != Some(&new)
            {
                fields.push(HostField { name, old, new });
            }
        };
        let old = host.as_ref();
        field("label", change.label.clone(), old.map(|h| h.label.clone()));
        field(
            "address",
            change.address.clone(),
            old.map(|h| h.address.clone()),
        );
        field(
            "port",
            change.port.map(|p| p.to_string()),
            old.map(|h| h.port.to_string()),
        );
        field(
            "username",
            change.username.clone(),
            old.map(|h| h.username.clone().unwrap_or_default()),
        );
        field(
            "group",
            change.group.clone(),
            old.map(|_| group.unwrap_or_default()),
        );
        field(
            "tags",
            change.tags.as_ref().map(|t| t.join(", ")),
            old.map(|h| h.tags.join(", ")),
        );
        if old.is_some() && fields.is_empty() {
            return Err("nothing to change".into());
        }
        // A group can bring a login of its own, so a move counts as well.
        let moved = fields
            .iter()
            .any(|f| matches!(f.name, "address" | "port" | "group"));
        let label = old.map_or_else(
            || change.label.clone().or(change.address.clone()),
            |h| Some(h.label.clone()),
        );
        Ok((label.unwrap_or_default(), fields, moved && old.is_some()))
    }

    /// The user's answer to a [`PluginHostEvent::ConfirmHostEdit`].
    pub fn answer_host_edit(
        &mut self,
        plugin_id: &str,
        request: u32,
        allow: bool,
        cx: &mut Context<Self>,
    ) {
        let key = (plugin_id.to_string(), request);
        let Some(edit) = self.reach.edits.remove(&key) else {
            return;
        };
        let result = if allow {
            self.apply_edit(edit)
        } else {
            Err(DENIED.to_string())
        };
        if result.is_ok() {
            cx.emit(PluginHostEvent::HostsChanged);
        }
        self.send_event(plugin_id, host_edited_event(request, result));
    }

    fn apply_edit(&self, edit: HostEdit) -> Result<u64, String> {
        let why = |e: anyhow::Error| format!("{e:#}");
        let (mut host, change) = match edit {
            HostEdit::Remove(id) => {
                let host = self.saved_host(id)?;
                self.store.delete_host(host.id).map_err(why)?;
                return Ok(id);
            }
            HostEdit::Create(change) => {
                let label = change.address.clone().unwrap_or_default();
                let host = Host {
                    label,
                    port: 22,
                    ..Default::default()
                };
                (host, change)
            }
            HostEdit::Update(id, change) => (self.saved_host(id)?, change),
        };
        let HostChange {
            label,
            address,
            port,
            username,
            group,
            tags,
        } = change;
        host.label = label.unwrap_or(host.label);
        host.address = address.unwrap_or(host.address);
        host.port = port.unwrap_or(host.port);
        host.tags = tags.unwrap_or(host.tags);
        if let Some(name) = username {
            host.username = Some(name).filter(|n| !n.is_empty());
        }
        if let Some(name) = group {
            host.group_id = self.group_named(&name).map_err(why)?;
        }
        self.store.save_host(&mut host).map_err(why)?;
        Ok(host.id as u64)
    }

    /// The group with this name, made if there is none.
    fn group_named(&self, name: &str) -> anyhow::Result<Option<i64>> {
        if name.is_empty() {
            return Ok(None);
        }
        let groups = self.store.groups()?;
        if let Some(group) = groups.into_iter().find(|g| g.name == name) {
            return Ok(Some(group.id));
        }
        let mut group = Group {
            name: name.to_string(),
            ..Default::default()
        };
        self.store.save_group(&mut group)?;
        Ok(Some(group.id))
    }

    // Sockets

    fn request_socket(&mut self, plugin_id: &str, socket: u32, target: SocketTarget) {
        let origin = target.origin();
        if target.listed {
            return self.run_socket(plugin_id, socket, target, None);
        }
        let key: ServerKey = (plugin_id.to_string(), origin.clone());
        let refused = if self.server_denied.contains(&key) {
            Some(denied(&origin))
        } else if !self.store.can_read_sealed() {
            Some(LOCKED.to_string())
        } else {
            None
        };
        if let Some(why) = refused {
            return self.socket_failed(plugin_id, socket, why);
        }
        if let Some(pin) = self.pin_of(plugin_id, &origin) {
            return self.run_socket(plugin_id, socket, target, Some(pin));
        }
        let (host, port, tls) = (target.host.clone(), target.port, target.tls);
        let waiting = super::Waiting::Socket(socket, target);
        if !self.wait_for_server(&key, waiting) {
            return;
        }
        let done = self.probe_done.0.clone();
        if tls {
            hexa_session::runtime().spawn(async move {
                let result = tls_probe(&host, port).await;
                let _ = done.send((key, result));
            });
        } else {
            // There is no certificate to show; the user is asked all the
            // same, on this poll or the next.
            let plain = Probe {
                pin: PLAIN_PIN.to_string(),
                fingerprint: String::new(),
            };
            let _ = done.send((key, Ok(plain)));
        }
    }

    pub(super) fn run_socket(
        &mut self,
        plugin_id: &str,
        socket: u32,
        target: SocketTarget,
        pin: Option<String>,
    ) {
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("sockets: connect {}", target.url),
        );
        self.reach.sockets.connect(plugin_id, socket, target, pin);
    }

    pub(super) fn socket_failed(&self, plugin_id: &str, socket: u32, why: String) {
        self.send_event(plugin_id, socket_opened_event(socket, Err(why)));
    }

    pub(super) fn close_sockets_to(&mut self, plugin_id: &str, origin: &str) {
        for socket in self.reach.sockets.close_origin(plugin_id, origin) {
            let why = Some(format!("the user no longer allows {origin}"));
            self.send_event(plugin_id, socket_closed_event(socket, why));
        }
    }

    /// Hands out what happened on the sockets since the last poll.
    pub(super) fn finish_sockets(&mut self) {
        for (plugin_id, socket, news) in self.reach.sockets.take_news() {
            match news {
                SocketNews::Opened(result) => {
                    self.send_event(&plugin_id, socket_opened_event(socket, result));
                }
                SocketNews::Closed(why) => {
                    self.send_event(&plugin_id, socket_closed_event(socket, why));
                }
                SocketNews::Data(data, room) => {
                    if let Some(worker) = self.workers.get(&plugin_id) {
                        worker.send(Request::Sized(socket_data_event(socket, data), room));
                    }
                }
            }
        }
    }

    // Messages

    /// Gives a message to the plugins it is for. One that is far behind
    /// misses it, rather than letting the queue grow.
    fn pass_message(&mut self, from: &str, to: Option<&str>, topic: &str, data: &[u8]) {
        let receivers: Vec<String> = self
            .workers
            .keys()
            .filter(|id| match to {
                Some(to) => id.as_str() == to,
                None => id.as_str() != from,
            })
            .filter(|id| {
                self.registry
                    .get(id)
                    .is_some_and(|p| p.granted().contains(&Permission::Messages))
            })
            .cloned()
            .collect();
        if let (Some(to), true) = (to, receivers.is_empty()) {
            append_line(
                &self.registry.log_path(from),
                &format!("messages: {to} isn't running or can't receive messages"),
            );
        }
        for id in receivers {
            let room = self
                .reach
                .inbox
                .entry(id.clone())
                .or_insert_with(budget)
                .clone();
            let Ok(room) = room.try_acquire_many_owned(weight(data.len())) else {
                append_line(
                    &self.registry.log_path(&id),
                    &format!("messages: one from {from} dropped, too many are waiting"),
                );
                continue;
            };
            let event = message_event(from.to_string(), topic.to_string(), data.to_vec());
            if let Some(worker) = self.workers.get(&id) {
                worker.send(Request::Sized(event, Arc::new(room)));
            }
        }
    }
}

fn terminal_highlight(rule: Highlight) -> hexa_terminal::Highlight {
    use hexa_terminal::HighlightColor as To;
    hexa_terminal::Highlight {
        regex: rule.regex,
        color: match rule.color {
            HighlightColor::Red => To::Red,
            HighlightColor::Yellow => To::Yellow,
            HighlightColor::Green => To::Green,
            HighlightColor::Blue => To::Blue,
            HighlightColor::Magenta => To::Magenta,
            HighlightColor::Cyan => To::Cyan,
        },
        bold: rule.bold,
        underline: rule.underline,
    }
}
