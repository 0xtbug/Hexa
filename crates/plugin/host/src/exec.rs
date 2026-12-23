//! Which hosts the user approved each plugin to run commands on or read
//! the terminal of, how many commands run at once, and running one on a
//! session's connection.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use hexa_plugin_runtime::{RemoteOutput, SessionInfo, SftpOp};
use hexa_session::WeakConnection;

/// How many commands one plugin may have running at once; more wait.
pub const MAX_RUNNING: usize = 4;

/// What the user approves a plugin to do on a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    RemoteExec,
    TerminalRead,
    TerminalWrite,
    SftpRead,
    SftpWrite,
    Forwards,
    SessionsControl,
    TerminalIntercept,
}

impl Capability {
    pub const ALL: [Self; 8] = [
        Self::RemoteExec,
        Self::TerminalRead,
        Self::TerminalWrite,
        Self::SftpRead,
        Self::SftpWrite,
        Self::Forwards,
        Self::SessionsControl,
        Self::TerminalIntercept,
    ];

    /// The permission's name, also the store's capability column.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RemoteExec => "remote.exec",
            Self::TerminalRead => "terminal.read",
            Self::TerminalWrite => "terminal.write",
            Self::SftpRead => "sftp.read",
            Self::SftpWrite => "sftp.write",
            Self::Forwards => "forwards",
            Self::SessionsControl => "sessions.control",
            Self::TerminalIntercept => "terminal.intercept",
        }
    }
}

/// What an approval is for: a saved host, or one session of a quick
/// connection (which has no host to remember).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrantKey {
    Host(i64),
    Session(u64),
}

impl GrantKey {
    pub fn of(session: &SessionInfo) -> Self {
        session
            .host_id
            .map_or(GrantKey::Session(session.id), GrantKey::Host)
    }
}

/// The user's answer to "let this plugin … on this server?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Approval {
    /// Remembered for the saved host; for a quick connection, the same as
    /// `Once`.
    Always,
    /// For this session only.
    Once,
    Deny,
}

/// A command waiting for approval or a free slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub plugin_id: String,
    pub request: u32,
    pub session: u64,
    pub command: String,
    pub timeout_ms: u32,
}

/// Work on a server that runs as soon as its host is approved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostOp {
    Sftp(SftpOp),
    /// Start (`on`) or stop a saved forwarding rule.
    Forward {
        rule: i64,
        on: bool,
    },
    /// Open a terminal on the host.
    OpenSession {
        host: i64,
    },
    /// Close the session the request is about.
    CloseSession,
    /// Look at the lines typed in the session.
    Intercept,
    /// Run a command in a terminal tab of its own.
    Terminal {
        title: String,
        command: String,
    },
}

impl HostOp {
    pub fn capability(&self) -> Capability {
        match self {
            Self::Sftp(op) if op.writes() => Capability::SftpWrite,
            Self::Sftp(_) => Capability::SftpRead,
            Self::Forward { .. } => Capability::Forwards,
            Self::OpenSession { .. } | Self::CloseSession => Capability::SessionsControl,
            Self::Intercept => Capability::TerminalIntercept,
            Self::Terminal { .. } => Capability::RemoteExec,
        }
    }
}

/// A request behind an approval dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Waiter {
    Exec(Pending),
    /// A `terminal.watch`: request id and session.
    Watch(u32, u64),
    /// A `terminal.send-input`: request id, session and text.
    Input(u32, u64, String),
    /// Request id, session and what to do.
    Op(u32, u64, HostOp),
}

impl Waiter {
    fn session(&self) -> u64 {
        match self {
            Self::Exec(pending) => pending.session,
            Self::Watch(_, session) | Self::Input(_, session, _) | Self::Op(_, session, _) => {
                *session
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateDecision {
    /// Go ahead now.
    Run,
    /// Ask the user first; the request waits in the gate.
    Ask { host_label: String },
    /// It waits in the gate, behind a dialog or for a free slot.
    Queue,
}

/// What an answer released.
#[derive(Debug, Default)]
pub struct Answered {
    /// Run these commands now.
    pub run: Vec<Pending>,
    /// Fail these commands with "denied by the user".
    pub denied: Vec<Pending>,
    /// Watches allowed: request id and session.
    pub watch_allowed: Vec<(u32, u64)>,
    /// Watches denied: request id and session.
    pub watch_denied: Vec<(u32, u64)>,
    /// Input to type now: request id, session and text.
    pub input_allowed: Vec<(u32, u64, String)>,
    /// Input refused: request ids.
    pub input_denied: Vec<u32>,
    /// Work to do now: request id, session and what.
    pub ops_allowed: Vec<(u32, u64, HostOp)>,
    pub ops_denied: Vec<(u32, HostOp)>,
}

/// Which hosts each plugin may use each capability on, and the running
/// limit for commands, without any I/O so it can be tested.
#[derive(Default)]
pub struct HostGate {
    /// Saved hosts per plugin and capability ("Allow always"), as in the
    /// store.
    saved: HashMap<(String, Capability), HashSet<i64>>,
    /// Sessions allowed for as long as they're open.
    once: HashSet<(String, Capability, u64)>,
    /// Requests behind an open approval dialog.
    asking: HashMap<(String, Capability, GrantKey), Vec<Waiter>>,
    running: HashMap<String, usize>,
    queued: HashMap<String, VecDeque<Pending>>,
}

impl HostGate {
    /// Loads the plugin's saved hosts for `capability` from the store.
    pub fn set_saved(&mut self, plugin_id: &str, capability: Capability, hosts: Vec<i64>) {
        self.saved.insert(
            (plugin_id.to_string(), capability),
            hosts.into_iter().collect(),
        );
    }

    pub fn saved(&self, plugin_id: &str, capability: Capability) -> Vec<i64> {
        let mut hosts: Vec<i64> = self
            .saved
            .get(&(plugin_id.to_string(), capability))
            .map(|h| h.iter().copied().collect())
            .unwrap_or_default();
        hosts.sort_unstable();
        hosts
    }

    /// Takes back "Allow always" for the host, and any "Allow once" on its
    /// open sessions is the caller's to end (see [`Self::forget_session`]).
    pub fn revoke(&mut self, plugin_id: &str, capability: Capability, host_id: i64) {
        if let Some(hosts) = self.saved.get_mut(&(plugin_id.to_string(), capability)) {
            hosts.remove(&host_id);
        }
    }

    /// Ends the plugin's "Allow once" for `capability` on a session.
    pub fn forget_once(&mut self, plugin_id: &str, capability: Capability, session: u64) {
        self.once
            .remove(&(plugin_id.to_string(), capability, session));
    }

    /// Ends "Allow once" approvals for a session, for every plugin.
    pub fn forget_session(&mut self, session: u64) {
        self.once.retain(|(_, _, id)| *id != session);
    }

    fn allowed(&self, plugin_id: &str, capability: Capability, session: &SessionInfo) -> bool {
        let saved = session.host_id.is_some_and(|host| {
            self.saved
                .get(&(plugin_id.to_string(), capability))
                .is_some_and(|hosts| hosts.contains(&host))
        });
        saved
            || self
                .once
                .contains(&(plugin_id.to_string(), capability, session.id))
    }

    /// Whether the plugin may read the session's terminal right now.
    pub fn watch_allowed(&self, plugin_id: &str, session: &SessionInfo) -> bool {
        self.allowed(plugin_id, Capability::TerminalRead, session)
    }

    /// Puts `waiter` behind a dialog: the first one asks, later ones queue.
    fn wait(
        &mut self,
        plugin_id: &str,
        capability: Capability,
        session: &SessionInfo,
        waiter: Waiter,
    ) -> GateDecision {
        let key = (plugin_id.to_string(), capability, GrantKey::of(session));
        if let Some(waiting) = self.asking.get_mut(&key) {
            waiting.push(waiter);
            return GateDecision::Queue;
        }
        self.asking.insert(key, vec![waiter]);
        GateDecision::Ask {
            host_label: session.label.clone(),
        }
    }

    pub fn request(
        &mut self,
        plugin_id: &str,
        request: u32,
        session: &SessionInfo,
        command: &str,
        timeout_ms: u32,
    ) -> GateDecision {
        let pending = Pending {
            plugin_id: plugin_id.to_string(),
            request,
            session: session.id,
            command: command.to_string(),
            timeout_ms,
        };
        if !self.allowed(plugin_id, Capability::RemoteExec, session) {
            return self.wait(
                plugin_id,
                Capability::RemoteExec,
                session,
                Waiter::Exec(pending),
            );
        }
        if self.admit(pending).is_some() {
            GateDecision::Run
        } else {
            GateDecision::Queue
        }
    }

    /// A `terminal.watch`: `Run` when the host is already allowed.
    pub fn request_watch(
        &mut self,
        plugin_id: &str,
        request: u32,
        session: &SessionInfo,
    ) -> GateDecision {
        if self.watch_allowed(plugin_id, session) {
            return GateDecision::Run;
        }
        self.wait(
            plugin_id,
            Capability::TerminalRead,
            session,
            Waiter::Watch(request, session.id),
        )
    }

    /// A `terminal.send-input`: `Run` when the host is already allowed.
    pub fn request_input(
        &mut self,
        plugin_id: &str,
        request: u32,
        session: &SessionInfo,
        text: &str,
    ) -> GateDecision {
        if self.allowed(plugin_id, Capability::TerminalWrite, session) {
            return GateDecision::Run;
        }
        self.wait(
            plugin_id,
            Capability::TerminalWrite,
            session,
            Waiter::Input(request, session.id, text.to_string()),
        )
    }

    /// Work on a host's files or forwards: `Run` when it is already allowed.
    pub fn request_op(
        &mut self,
        plugin_id: &str,
        request: u32,
        session: &SessionInfo,
        op: &HostOp,
    ) -> GateDecision {
        let capability = op.capability();
        if self.allowed(plugin_id, capability, session) {
            return GateDecision::Run;
        }
        self.wait(
            plugin_id,
            capability,
            session,
            Waiter::Op(request, session.id, op.clone()),
        )
    }

    /// Takes a slot for the request, or queues it. Returns it if it may
    /// run now.
    fn admit(&mut self, pending: Pending) -> Option<Pending> {
        let running = self.running.entry(pending.plugin_id.clone()).or_default();
        if *running < MAX_RUNNING {
            *running += 1;
            Some(pending)
        } else {
            self.queued
                .entry(pending.plugin_id.clone())
                .or_default()
                .push_back(pending);
            None
        }
    }

    /// The user answered the dialog for `key`. Saving an `Always` for a host
    /// in the store is the caller's job.
    pub fn answer(
        &mut self,
        plugin_id: &str,
        capability: Capability,
        key: GrantKey,
        approval: Approval,
    ) -> Answered {
        let Some(waiting) = self
            .asking
            .remove(&(plugin_id.to_string(), capability, key))
        else {
            return Answered::default();
        };
        let mut answered = Answered::default();
        if approval == Approval::Deny {
            for waiter in waiting {
                match waiter {
                    Waiter::Exec(pending) => answered.denied.push(pending),
                    Waiter::Watch(request, session) => {
                        answered.watch_denied.push((request, session));
                    }
                    Waiter::Input(request, ..) => answered.input_denied.push(request),
                    Waiter::Op(request, _, op) => answered.ops_denied.push((request, op)),
                }
            }
            return answered;
        }
        match (approval, key) {
            (Approval::Always, GrantKey::Host(host)) => {
                self.saved
                    .entry((plugin_id.to_string(), capability))
                    .or_default()
                    .insert(host);
            }
            _ => {
                for waiter in &waiting {
                    self.once
                        .insert((plugin_id.to_string(), capability, waiter.session()));
                }
            }
        }
        for waiter in waiting {
            match waiter {
                Waiter::Exec(pending) => {
                    if let Some(pending) = self.admit(pending) {
                        answered.run.push(pending);
                    }
                }
                Waiter::Watch(request, session) => {
                    answered.watch_allowed.push((request, session));
                }
                Waiter::Input(request, session, text) => {
                    answered.input_allowed.push((request, session, text));
                }
                Waiter::Op(request, session, op) => {
                    answered.ops_allowed.push((request, session, op));
                }
            }
        }
        answered
    }

    /// A command of the plugin's ended: frees its slot and returns the next
    /// queued one, which takes the slot.
    pub fn finished(&mut self, plugin_id: &str) -> Option<Pending> {
        let running = self.running.get_mut(plugin_id)?;
        *running = running.saturating_sub(1);
        let next = self.queued.get_mut(plugin_id)?.pop_front()?;
        *running += 1;
        Some(next)
    }

    /// Drops everything for a stopped or removed plugin, so a late answer or
    /// result for it does nothing. Saved hosts stay; the store holds them.
    pub fn forget_plugin(&mut self, plugin_id: &str) {
        self.once.retain(|(id, _, _)| id != plugin_id);
        self.asking.retain(|(id, _, _), _| id != plugin_id);
        self.running.remove(plugin_id);
        self.queued.remove(plugin_id);
    }
}

/// Runs a command on the session's connection, on the session runtime.
pub async fn run(
    connection: Option<WeakConnection>,
    command: String,
    timeout_ms: u32,
) -> Result<RemoteOutput, String> {
    let connection = connection
        .and_then(|weak| weak.upgrade())
        .ok_or_else(|| "the session is closed".to_string())?;
    let output = connection
        .exec(&command, Duration::from_millis(u64::from(timeout_ms)))
        .await
        .map_err(|err| format!("{err:#}"))?;
    Ok(RemoteOutput {
        exit_code: output.exit_code,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexa_plugin_runtime::SessionKind;

    fn ssh(id: u64, host_id: Option<i64>) -> SessionInfo {
        SessionInfo {
            id,
            kind: SessionKind::Ssh,
            host_id,
            label: format!("s{id}"),
            connected: true,
        }
    }

    fn ask(gate: &mut HostGate, request: u32, session: &SessionInfo) -> GateDecision {
        gate.request("p", request, session, "uptime", 5000)
    }

    #[test]
    fn first_request_asks_then_always_runs_without_asking() {
        let mut gate = HostGate::default();
        let web = ssh(1, Some(7));
        assert_eq!(
            ask(&mut gate, 1, &web),
            GateDecision::Ask {
                host_label: "s1".into()
            }
        );
        // A second request waits behind the dialog instead of asking again.
        assert_eq!(ask(&mut gate, 2, &web), GateDecision::Queue);
        let answered = gate.answer(
            "p",
            Capability::RemoteExec,
            GrantKey::Host(7),
            Approval::Always,
        );
        let ids: Vec<u32> = answered.run.iter().map(|p| p.request).collect();
        assert_eq!(ids, vec![1, 2]);
        assert!(answered.denied.is_empty());
        // Another session to the same saved host runs straight away.
        assert_eq!(ask(&mut gate, 3, &ssh(2, Some(7))), GateDecision::Run);
    }

    #[test]
    fn quick_connection_cannot_be_allowed_always() {
        let mut gate = HostGate::default();
        let quick = ssh(1, None);
        assert!(matches!(
            ask(&mut gate, 1, &quick),
            GateDecision::Ask { .. }
        ));
        let answered = gate.answer(
            "p",
            Capability::RemoteExec,
            GrantKey::Session(1),
            Approval::Always,
        );
        assert_eq!(answered.run.len(), 1);
        assert!(gate.saved("p", Capability::RemoteExec).is_empty());
        // Acts as Once: the same session runs, a new quick one asks again.
        assert_eq!(ask(&mut gate, 2, &quick), GateDecision::Run);
        assert!(matches!(
            ask(&mut gate, 3, &ssh(2, None)),
            GateDecision::Ask { .. }
        ));
    }

    #[test]
    fn once_covers_only_that_session() {
        let mut gate = HostGate::default();
        assert!(matches!(
            ask(&mut gate, 1, &ssh(1, Some(7))),
            GateDecision::Ask { .. }
        ));
        gate.answer(
            "p",
            Capability::RemoteExec,
            GrantKey::Host(7),
            Approval::Once,
        );
        assert_eq!(ask(&mut gate, 2, &ssh(1, Some(7))), GateDecision::Run);
        assert!(matches!(
            ask(&mut gate, 3, &ssh(2, Some(7))),
            GateDecision::Ask { .. }
        ));
        assert!(gate.saved("p", Capability::RemoteExec).is_empty());
    }

    #[test]
    fn deny_fails_waiting_requests() {
        let mut gate = HostGate::default();
        let web = ssh(1, Some(7));
        ask(&mut gate, 1, &web);
        ask(&mut gate, 2, &web);
        let answered = gate.answer(
            "p",
            Capability::RemoteExec,
            GrantKey::Host(7),
            Approval::Deny,
        );
        assert!(answered.run.is_empty());
        assert_eq!(answered.denied.len(), 2);
        // Denying isn't remembered: the next request asks again.
        assert!(matches!(ask(&mut gate, 3, &web), GateDecision::Ask { .. }));
    }

    #[test]
    fn fifth_concurrent_request_is_queued_and_runs_after_finish() {
        let mut gate = HostGate::default();
        gate.set_saved("p", Capability::RemoteExec, vec![7]);
        let web = ssh(1, Some(7));
        for request in 1..=4 {
            assert_eq!(ask(&mut gate, request, &web), GateDecision::Run);
        }
        assert_eq!(ask(&mut gate, 5, &web), GateDecision::Queue);
        let next = gate.finished("p").unwrap();
        assert_eq!(next.request, 5);
        assert!(gate.finished("p").is_none());
    }

    #[test]
    fn answer_after_forget_runs_nothing() {
        let mut gate = HostGate::default();
        ask(&mut gate, 1, &ssh(1, Some(7)));
        gate.forget_plugin("p");
        let answered = gate.answer(
            "p",
            Capability::RemoteExec,
            GrantKey::Host(7),
            Approval::Always,
        );
        assert!(answered.run.is_empty() && answered.denied.is_empty());
        assert!(gate.finished("p").is_none());
    }

    #[test]
    fn writing_files_is_approved_apart_from_reading() {
        let mut gate = HostGate::default();
        let web = ssh(1, Some(3));
        let read = HostOp::Sftp(SftpOp::Read { path: "/a".into() });
        let remove = HostOp::Sftp(SftpOp::Remove { path: "/a".into() });
        gate.request_op("p", 1, &web, &read);
        let answered = gate.answer(
            "p",
            Capability::SftpRead,
            GrantKey::Host(3),
            Approval::Always,
        );
        assert_eq!(answered.ops_allowed, vec![(1, 1, read.clone())]);
        assert_eq!(gate.request_op("p", 2, &web, &read), GateDecision::Run);
        assert!(matches!(
            gate.request_op("p", 3, &web, &remove),
            GateDecision::Ask { .. }
        ));
        let answered = gate.answer(
            "p",
            Capability::SftpWrite,
            GrantKey::Host(3),
            Approval::Deny,
        );
        assert_eq!(answered.ops_denied, vec![(3, remove)]);
    }

    fn watch(gate: &mut HostGate, request: u32, session: &SessionInfo) -> GateDecision {
        gate.request_watch("p", request, session)
    }

    #[test]
    fn approval_is_per_capability() {
        let mut gate = HostGate::default();
        let web = ssh(1, Some(3));
        assert!(matches!(ask(&mut gate, 1, &web), GateDecision::Ask { .. }));
        gate.answer(
            "p",
            Capability::RemoteExec,
            GrantKey::Host(3),
            Approval::Always,
        );
        assert_eq!(ask(&mut gate, 2, &web), GateDecision::Run);
        assert!(matches!(
            watch(&mut gate, 3, &web),
            GateDecision::Ask { .. }
        ));
        assert_eq!(gate.saved("p", Capability::TerminalRead), Vec::<i64>::new());
    }

    #[test]
    fn watch_waits_behind_dialog() {
        let mut gate = HostGate::default();
        let web = ssh(1, Some(3));
        assert!(matches!(
            watch(&mut gate, 1, &web),
            GateDecision::Ask { .. }
        ));
        assert_eq!(watch(&mut gate, 2, &web), GateDecision::Queue);
        let answered = gate.answer(
            "p",
            Capability::TerminalRead,
            GrantKey::Host(3),
            Approval::Once,
        );
        assert_eq!(answered.watch_allowed, vec![(1, 1), (2, 1)]);
        assert!(answered.run.is_empty());
        // Allowed once for this session: the next watch needs no dialog.
        assert_eq!(watch(&mut gate, 3, &web), GateDecision::Run);
        assert!(gate.watch_allowed("p", &web));
    }

    #[test]
    fn deny_watch() {
        let mut gate = HostGate::default();
        let web = ssh(1, Some(3));
        watch(&mut gate, 1, &web);
        let answered = gate.answer(
            "p",
            Capability::TerminalRead,
            GrantKey::Host(3),
            Approval::Deny,
        );
        assert_eq!(answered.watch_denied, vec![(1, 1)]);
        assert!(!gate.watch_allowed("p", &web));
    }

    #[test]
    fn revoke_is_per_capability() {
        let mut gate = HostGate::default();
        gate.set_saved("p", Capability::RemoteExec, vec![3]);
        gate.set_saved("p", Capability::TerminalRead, vec![3]);
        gate.revoke("p", Capability::TerminalRead, 3);
        assert_eq!(gate.saved("p", Capability::RemoteExec), vec![3]);
        assert!(!gate.watch_allowed("p", &ssh(1, Some(3))));
    }
}
