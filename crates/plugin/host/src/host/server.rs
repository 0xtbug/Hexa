//! The host's side of `sftp`, `forwards` and `snippets`, and the events
//! about failed sessions, the picked host and the theme.

use std::collections::HashMap;
use std::sync::{Arc, mpsc};

use gpui_kit::Context;
use hexa_plugin_runtime::{
    Event, ForwardInfo, ForwardKind, ForwardState, NewForward, Permission, SFTP_IN_FLIGHT,
    SNIPPETS_MAX, SessionInfo, SessionKind, SftpKind, SftpOp, SftpReply, SnippetDraft, SnippetInfo,
    ThemeColors, append_line, forward_created_event, forward_done_event, forwards_listed_event,
    session_failed_event, sftp_event, snippet_removed_event, snippet_saved_event,
    snippets_listed_event, theme_changed_event,
};
use hexa_store::{ForwardRule, Snippet};
use tokio::sync::Semaphore;

use super::terminals::TerminalStart;
use super::{PluginHost, PluginHostEvent};
use crate::exec::{GateDecision, GrantKey, HostOp};
use crate::worker::Request;

/// SFTP calls of one plugin that run at once; each opens a channel, and
/// servers allow about ten per connection.
const SFTP_RUNNING: usize = 4;

const DENIED: &str = "denied by the user";
const LOCKED: &str = "the vault is locked";

/// How a running rule is doing, as the window running it knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForwardReport {
    pub state: ForwardState,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// A finished `sftp` call: plugin, request, kind of answer, result.
type SftpDone = (String, u32, SftpKind, Result<SftpReply, String>);

/// A plugin's `sftp` calls: how many wait for an answer, and the slots the
/// running ones take.
struct Slots {
    asked: usize,
    running: Arc<Semaphore>,
}

/// What the host keeps for these calls.
pub(super) struct Servers {
    sftp_done: (mpsc::Sender<SftpDone>, mpsc::Receiver<SftpDone>),
    slots: HashMap<String, Slots>,
    /// Work the user just allowed, started on the next poll, which can
    /// emit to the app: plugin, request, session and what.
    allowed: Vec<(String, u32, u64, HostOp)>,
    /// Starts and stops no window has taken yet.
    switches: Vec<(String, u32, bool)>,
    /// `forwards.list` calls waiting for the windows' reports.
    lists: Vec<(String, u32)>,
    reports: HashMap<i64, ForwardReport>,
    /// Rules behind a confirm dialog.
    drafts: HashMap<(String, u32), ForwardRule>,
    pub(super) theme: Option<ThemeColors>,
    selected: Option<i64>,
}

impl Default for Servers {
    fn default() -> Self {
        Self {
            sftp_done: mpsc::channel(),
            slots: HashMap::new(),
            allowed: Vec::new(),
            switches: Vec::new(),
            lists: Vec::new(),
            reports: HashMap::new(),
            drafts: HashMap::new(),
            theme: None,
            selected: None,
        }
    }
}

impl Servers {
    pub(super) fn forget_plugin(&mut self, plugin_id: &str) {
        self.slots.remove(plugin_id);
        self.allowed.retain(|(p, ..)| p != plugin_id);
        self.switches.retain(|(p, ..)| p != plugin_id);
        self.lists.retain(|(p, _)| p != plugin_id);
        self.drafts.retain(|(p, _), _| p != plugin_id);
    }
}

fn store_kind(kind: ForwardKind) -> hexa_store::ForwardKind {
    match kind {
        ForwardKind::Local => hexa_store::ForwardKind::Local,
        ForwardKind::Remote => hexa_store::ForwardKind::Remote,
        ForwardKind::Dynamic => hexa_store::ForwardKind::Dynamic,
    }
}

fn forward_info(rule: ForwardRule, report: ForwardReport) -> ForwardInfo {
    ForwardInfo {
        id: rule.id as u64,
        rule: NewForward {
            host_id: rule.host_id as u64,
            label: rule.label,
            kind: match rule.kind {
                hexa_store::ForwardKind::Local => ForwardKind::Local,
                hexa_store::ForwardKind::Remote => ForwardKind::Remote,
                hexa_store::ForwardKind::Dynamic => ForwardKind::Dynamic,
            },
            bind_address: rule.bind_address,
            bind_port: rule.bind_port,
            target_host: rule.target_host,
            target_port: rule.target_port,
        },
        autostart: rule.autostart,
        state: report.state,
        bytes_in: report.bytes_in,
        bytes_out: report.bytes_out,
    }
}

impl PluginHost {
    #[allow(clippy::too_many_arguments, reason = "one effect's fields")]
    pub(super) fn request_sftp(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        session: u64,
        op: SftpOp,
        cx: &mut Context<Self>,
    ) {
        let kind = op.kind();
        let Some(info) = self.sessions.iter().find(|s| s.id == session).cloned() else {
            let closed = Err("the session is closed".into());
            return self.send_event(plugin_id, sftp_event(request, kind, closed));
        };
        let slots = self
            .servers
            .slots
            .entry(plugin_id.to_string())
            .or_insert_with(|| Slots {
                asked: 0,
                running: Arc::new(Semaphore::new(SFTP_RUNNING)),
            });
        if slots.asked >= SFTP_IN_FLIGHT {
            let full = Err(format!("at most {SFTP_IN_FLIGHT} requests at a time"));
            return self.send_event(plugin_id, sftp_event(request, kind, full));
        }
        // Counted from here, waiting for the user included, until it ends.
        slots.asked += 1;
        self.request_op(plugin_id, plugin_name, request, info, HostOp::Sftp(op), cx);
    }

    /// Does `op` now, or asks the user about its host first.
    pub(super) fn request_op(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        info: SessionInfo,
        op: HostOp,
        cx: &mut Context<Self>,
    ) {
        match self.gate.request_op(plugin_id, request, &info, &op) {
            GateDecision::Run => self.start_op(plugin_id, request, info.id, op, cx),
            GateDecision::Ask { host_label } => cx.emit(PluginHostEvent::ApproveHost {
                plugin_id: plugin_id.to_string(),
                plugin_name: plugin_name.to_string(),
                host_label,
                key: GrantKey::of(&info),
                kind: info.kind,
                capability: op.capability(),
            }),
            GateDecision::Queue => {}
        }
    }

    /// The user answered for these: the allowed ones start on the next poll.
    pub(super) fn release_ops(
        &mut self,
        plugin_id: &str,
        allowed: Vec<(u32, u64, HostOp)>,
        denied: Vec<(u32, HostOp)>,
    ) {
        for (request, session, op) in allowed {
            let one_time = !matches!(
                op,
                HostOp::Sftp(_) | HostOp::Intercept | HostOp::Terminal { .. }
            );
            if one_time {
                // "This time" is this one start, stop, open or close.
                self.gate.forget_once(plugin_id, op.capability(), session);
            }
            self.servers
                .allowed
                .push((plugin_id.to_string(), request, session, op));
        }
        for (request, op) in denied {
            match op {
                HostOp::Sftp(op) => {
                    self.free_slot(plugin_id);
                    let event = sftp_event(request, op.kind(), Err(DENIED.into()));
                    self.send_event(plugin_id, event);
                }
                HostOp::Forward { .. } => {
                    self.send_event(plugin_id, forward_done_event(request, Err(DENIED.into())));
                }
                HostOp::OpenSession { .. }
                | HostOp::CloseSession
                | HostOp::Intercept
                | HostOp::Terminal { .. } => {
                    self.op_denied(plugin_id, request, &op);
                }
            }
        }
    }

    fn free_slot(&mut self, plugin_id: &str) {
        if let Some(slots) = self.servers.slots.get_mut(plugin_id) {
            slots.asked = slots.asked.saturating_sub(1);
        }
    }

    fn start_op(
        &mut self,
        plugin_id: &str,
        request: u32,
        session: u64,
        op: HostOp,
        cx: &mut Context<Self>,
    ) {
        match op {
            HostOp::Intercept => self.start_intercept(plugin_id, request, session),
            HostOp::Terminal { title, command } => {
                let start = TerminalStart::Remote { session, command };
                self.open_terminal(plugin_id, request, title, start, cx);
            }
            HostOp::Sftp(op) => {
                let label = self
                    .sessions
                    .iter()
                    .find(|s| s.id == session)
                    .map_or("closed session", |s| s.label.as_str());
                // Every call is logged, so the user can see what it touched.
                append_line(
                    &self.registry.log_path(plugin_id),
                    &format!("sftp {label}: {}", op.describe()),
                );
                let Some(slots) = self.servers.slots.get(plugin_id) else {
                    return;
                };
                let running = slots.running.clone();
                let connection = self.connections.get(&session).cloned();
                let done = self.servers.sftp_done.0.clone();
                let plugin_id = plugin_id.to_string();
                hexa_session::runtime().spawn(async move {
                    let kind = op.kind();
                    // The semaphore is never closed, so a slot always comes.
                    let _slot = running.acquire().await;
                    let result = crate::sftp::run(connection, op).await;
                    let _ = done.send((plugin_id, request, kind, result));
                });
            }
            HostOp::OpenSession { host } => self.start_session(plugin_id, request, host, cx),
            HostOp::CloseSession => self.start_close(plugin_id, request, session, cx),
            HostOp::Forward { rule, on } => {
                let Some(rule) = self.store.forward_rule(rule).ok().flatten() else {
                    let gone = Err("the rule was deleted".into());
                    return self.send_event(plugin_id, forward_done_event(request, gone));
                };
                append_line(
                    &self.registry.log_path(plugin_id),
                    &format!(
                        "forwards: {} rule {}",
                        if on { "start" } else { "stop" },
                        rule.id
                    ),
                );
                self.servers
                    .switches
                    .push((plugin_id.to_string(), request, on));
                cx.emit(PluginHostEvent::SwitchForward {
                    plugin_id: plugin_id.to_string(),
                    request,
                    rule,
                    on,
                });
            }
        }
    }

    /// Starts allowed work and hands out finished `sftp` calls.
    pub(super) fn finish_server_work(&mut self, cx: &mut Context<Self>) {
        for (plugin_id, request, session, op) in std::mem::take(&mut self.servers.allowed) {
            self.start_op(&plugin_id, request, session, op, cx);
        }
        let done: Vec<SftpDone> = self.servers.sftp_done.1.try_iter().collect();
        for (plugin_id, request, kind, result) in done {
            self.free_slot(&plugin_id);
            self.send_event(&plugin_id, sftp_event(request, kind, result));
        }
    }

    /// Answers what the windows were asked in the last poll: lists get the
    /// reports, and a start or stop no window took fails.
    pub(super) fn settle_forwards(&mut self) {
        for (plugin_id, request, on) in std::mem::take(&mut self.servers.switches) {
            let why = if on {
                "no open SSH session to the rule's host"
            } else {
                "the rule isn't running"
            };
            self.send_event(&plugin_id, forward_done_event(request, Err(why.into())));
        }
        let lists = std::mem::take(&mut self.servers.lists);
        if lists.is_empty() {
            return;
        }
        let reports = std::mem::take(&mut self.servers.reports);
        for (plugin_id, request) in lists {
            let result = self.store.forward_rules().map_err(|e| format!("{e:#}"));
            let result = result.map(|rules| {
                rules
                    .into_iter()
                    .map(|rule| {
                        let report = reports.get(&rule.id).cloned().unwrap_or_default();
                        forward_info(rule, report)
                    })
                    .collect()
            });
            self.send_event(&plugin_id, forwards_listed_event(request, result));
        }
    }

    pub(super) fn list_forwards(&mut self, plugin_id: &str, request: u32, cx: &mut Context<Self>) {
        if !self.store.can_read_sealed() {
            let locked = Err(LOCKED.into());
            return self.send_event(plugin_id, forwards_listed_event(request, locked));
        }
        self.servers.lists.push((plugin_id.to_string(), request));
        cx.emit(PluginHostEvent::ReportForwards);
    }

    /// The rules a window runs or saw fail, for
    /// [`PluginHostEvent::ReportForwards`].
    pub fn report_forwards(&mut self, reports: Vec<(i64, ForwardReport)>) {
        for (rule, report) in reports {
            let listening = self
                .servers
                .reports
                .get(&rule)
                .is_some_and(|r| matches!(r.state, ForwardState::Listening(_)));
            // Another window may have failed to start a rule this one runs.
            if !listening {
                self.servers.reports.insert(rule, report);
            }
        }
    }

    pub(super) fn request_switch(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        rule: u64,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let found = i64::try_from(rule)
            .ok()
            .and_then(|id| self.store.forward_rule(id).ok().flatten());
        let host = found
            .as_ref()
            .and_then(|r| self.store.host(r.host_id).ok().flatten());
        let result = match (found, host) {
            _ if !self.store.can_read_sealed() => Err(LOCKED.to_string()),
            (Some(rule), Some(host)) => Ok((rule, host)),
            _ => Err(format!("no forwarding rule {rule}")),
        };
        match result {
            Ok((rule, host)) => {
                // The gate works with sessions; a rule stands in for one,
                // with an id no real session has.
                let stand_in = SessionInfo {
                    id: u64::MAX - rule.id as u64,
                    kind: SessionKind::Ssh,
                    host_id: Some(host.id),
                    label: host.label,
                    connected: true,
                };
                let op = HostOp::Forward { rule: rule.id, on };
                self.request_op(plugin_id, plugin_name, request, stand_in, op, cx);
            }
            Err(why) => self.send_event(plugin_id, forward_done_event(request, Err(why))),
        }
    }

    /// Claims a [`PluginHostEvent::SwitchForward`] for the calling window;
    /// false when another window has it.
    pub fn take_switch(&mut self, plugin_id: &str, request: u32) -> bool {
        let before = self.servers.switches.len();
        self.servers
            .switches
            .retain(|(p, r, _)| !(p == plugin_id && *r == request));
        self.servers.switches.len() != before
    }

    /// How a claimed start or stop went.
    pub fn answer_switch(&self, plugin_id: &str, request: u32, result: Result<(), String>) {
        self.send_event(plugin_id, forward_done_event(request, result));
    }

    pub(super) fn request_new_forward(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        new: NewForward,
        cx: &mut Context<Self>,
    ) {
        let host = i64::try_from(new.host_id)
            .ok()
            .and_then(|id| self.store.host(id).ok().flatten());
        let refused = if !self.store.can_read_sealed() {
            Some(LOCKED.to_string())
        } else if host.is_none() {
            Some(format!("no saved host {}", new.host_id))
        } else {
            None
        };
        let (Some(host), None) = (host, &refused) else {
            let why = refused.unwrap_or_default();
            return self.send_event(plugin_id, forward_created_event(request, Err(why)));
        };
        let dynamic = new.kind == ForwardKind::Dynamic;
        let rule = ForwardRule {
            id: 0,
            host_id: host.id,
            kind: store_kind(new.kind),
            bind_address: new.bind_address,
            bind_port: new.bind_port,
            target_host: if dynamic {
                String::new()
            } else {
                new.target_host
            },
            target_port: if dynamic { 0 } else { new.target_port },
            // Only the user makes a rule start on its own.
            autostart: false,
            label: new.label,
        };
        self.servers
            .drafts
            .insert((plugin_id.to_string(), request), rule.clone());
        cx.emit(PluginHostEvent::ConfirmForward {
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            request,
            host_label: host.label,
            rule,
        });
    }

    /// The user's answer to a [`PluginHostEvent::ConfirmForward`].
    pub fn answer_new_forward(
        &mut self,
        plugin_id: &str,
        request: u32,
        allow: bool,
        cx: &mut Context<Self>,
    ) {
        let key = (plugin_id.to_string(), request);
        let Some(mut rule) = self.servers.drafts.remove(&key) else {
            return;
        };
        let result = if allow {
            self.store
                .save_forward_rule(&mut rule)
                .map(|()| rule.id as u64)
                .map_err(|e| format!("{e:#}"))
        } else {
            Err(DENIED.to_string())
        };
        self.send_event(plugin_id, forward_created_event(request, result));
        cx.notify();
    }

    pub(super) fn list_snippets(&self, plugin_id: &str, request: u32) {
        let result = self.snippets(plugin_id).map_err(|e| format!("{e:#}"));
        self.send_event(plugin_id, snippets_listed_event(request, result));
    }

    fn snippets(&self, plugin_id: &str) -> anyhow::Result<Vec<SnippetInfo>> {
        let own = self.store.plugin_snippets(plugin_id)?;
        Ok(self
            .store
            .snippets()?
            .into_iter()
            .map(|s| SnippetInfo {
                id: s.id as u64,
                own: own.contains(&s.id),
                name: s.name,
                body: s.body,
                tags: s.tags,
                folder: Some(s.package).filter(|p| !p.is_empty()),
            })
            .collect())
    }

    /// The snippet `id` if the plugin made it.
    fn own_snippet(&self, plugin_id: &str, id: u64) -> Result<Snippet, String> {
        let own = self
            .store
            .plugin_snippets(plugin_id)
            .map_err(|e| format!("{e:#}"))?;
        i64::try_from(id)
            .ok()
            .filter(|id| own.contains(id))
            .and_then(|id| self.store.snippet(id).ok().flatten())
            .ok_or_else(|| format!("snippet {id} isn't this plugin's"))
    }

    pub(super) fn save_snippet(
        &self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        draft: SnippetDraft,
        cx: &mut Context<Self>,
    ) {
        let result = self.store_snippet(plugin_id, plugin_name, draft);
        if result.is_ok() {
            cx.emit(PluginHostEvent::SnippetsChanged);
        }
        self.send_event(plugin_id, snippet_saved_event(request, result));
    }

    fn store_snippet(
        &self,
        plugin_id: &str,
        plugin_name: &str,
        draft: SnippetDraft,
    ) -> Result<u64, String> {
        let text = |e: anyhow::Error| format!("{e:#}");
        if let Some(id) = draft.id {
            // Its folder stays, in case the user moved it.
            let mut snippet = self.own_snippet(plugin_id, id)?;
            snippet.name = draft.name;
            snippet.body = draft.body;
            snippet.tags = draft.tags;
            self.store.save_snippet(&mut snippet).map_err(text)?;
            return Ok(id);
        }
        if self.store.plugin_snippets(plugin_id).map_err(text)?.len() >= SNIPPETS_MAX {
            return Err(format!("a plugin keeps at most {SNIPPETS_MAX} snippets"));
        }
        let mut snippet = Snippet {
            id: 0,
            name: draft.name,
            body: draft.body,
            tags: draft.tags,
            package: plugin_name.to_string(),
        };
        self.store
            .add_plugin_snippet(plugin_id, &mut snippet)
            .map_err(text)?;
        Ok(snippet.id as u64)
    }

    pub(super) fn remove_snippet(
        &self,
        plugin_id: &str,
        request: u32,
        id: u64,
        cx: &mut Context<Self>,
    ) {
        let result = self.own_snippet(plugin_id, id).and_then(|snippet| {
            self.store
                .delete_snippet(snippet.id)
                .map_err(|e| format!("{e:#}"))
        });
        if result.is_ok() {
            cx.emit(PluginHostEvent::SnippetsChanged);
        }
        self.send_event(plugin_id, snippet_removed_event(request, result));
    }

    /// Sends an event to the running plugins with `permission`.
    pub(super) fn broadcast(&self, permission: Permission, event: &Event) {
        for (id, worker) in &self.workers {
            let allowed = self
                .registry
                .get(id)
                .is_some_and(|p| p.granted().contains(&permission));
            if allowed {
                worker.send(Request::Event(event.clone()));
            }
        }
    }

    /// A session couldn't connect or lost its connection.
    pub fn session_failed(&self, session: u64, reason: &str) {
        let event = session_failed_event(session, reason.to_string());
        self.broadcast(Permission::Sessions, &event);
    }

    /// The host picked on the Hosts page changed.
    pub fn set_selected_host(&mut self, host: Option<i64>) {
        if self.servers.selected != host {
            self.servers.selected = host;
            let event = Event::HostSelected(host.map(|id| id as u64));
            self.broadcast(Permission::HostsRead, &event);
        }
    }

    /// The window's colors as they are now; plugins hear about a change.
    pub fn set_theme(&mut self, colors: ThemeColors) {
        if self.servers.theme.as_ref() == Some(&colors) {
            return;
        }
        self.servers.theme = Some(colors);
        for worker in self.workers.values() {
            worker.send(Request::Event(theme_changed_event(colors)));
        }
    }
}
