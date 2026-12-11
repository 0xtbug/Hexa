//! Commands plugins run on servers: who approved which host, how many run
//! at once, and running one on a session's connection.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use hexa_plugin_runtime::{RemoteOutput, SessionInfo};
use hexa_session::WeakConnection;

/// How many commands one plugin may have running at once; more wait.
pub const MAX_RUNNING: usize = 4;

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

/// The user's answer to "let this plugin run commands on this server?".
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateDecision {
    /// Run it now.
    Run,
    /// Ask the user first; the request waits in the gate.
    Ask { host_label: String },
    /// It waits in the gate, behind a dialog or for a free slot.
    Queue,
}

/// What an answer released.
#[derive(Debug, Default)]
pub struct Answered {
    /// Run these now.
    pub run: Vec<Pending>,
    /// Fail these with "denied by the user".
    pub denied: Vec<Pending>,
}

/// Approvals and the running limit, without any I/O so it can be tested.
#[derive(Default)]
pub struct ExecGate {
    /// Saved hosts per plugin ("Allow always"), as in the store.
    saved: HashMap<String, HashSet<i64>>,
    /// Sessions allowed for as long as they're open, per plugin.
    once: HashSet<(String, u64)>,
    /// Requests behind an open approval dialog.
    asking: HashMap<(String, GrantKey), Vec<Pending>>,
    running: HashMap<String, usize>,
    queued: HashMap<String, VecDeque<Pending>>,
}

impl ExecGate {
    /// Loads the plugin's saved hosts from the store.
    pub fn set_saved(&mut self, plugin_id: &str, hosts: Vec<i64>) {
        self.saved
            .insert(plugin_id.to_string(), hosts.into_iter().collect());
    }

    pub fn saved(&self, plugin_id: &str) -> Vec<i64> {
        let mut hosts: Vec<i64> = self
            .saved
            .get(plugin_id)
            .map(|h| h.iter().copied().collect())
            .unwrap_or_default();
        hosts.sort_unstable();
        hosts
    }

    pub fn revoke(&mut self, plugin_id: &str, host_id: i64) {
        if let Some(hosts) = self.saved.get_mut(plugin_id) {
            hosts.remove(&host_id);
        }
    }

    fn allowed(&self, plugin_id: &str, session: &SessionInfo) -> bool {
        let saved = session.host_id.is_some_and(|host| {
            self.saved
                .get(plugin_id)
                .is_some_and(|hosts| hosts.contains(&host))
        });
        saved || self.once.contains(&(plugin_id.to_string(), session.id))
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
        if !self.allowed(plugin_id, session) {
            let key = (plugin_id.to_string(), GrantKey::of(session));
            if let Some(waiting) = self.asking.get_mut(&key) {
                waiting.push(pending);
                return GateDecision::Queue;
            }
            self.asking.insert(key, vec![pending]);
            return GateDecision::Ask {
                host_label: session.label.clone(),
            };
        }
        if self.admit(pending).is_some() {
            GateDecision::Run
        } else {
            GateDecision::Queue
        }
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
    pub fn answer(&mut self, plugin_id: &str, key: GrantKey, approval: Approval) -> Answered {
        let Some(waiting) = self.asking.remove(&(plugin_id.to_string(), key)) else {
            return Answered::default();
        };
        let mut answered = Answered::default();
        match (approval, key) {
            (Approval::Deny, _) => {
                answered.denied = waiting;
                return answered;
            }
            (Approval::Always, GrantKey::Host(host)) => {
                self.saved
                    .entry(plugin_id.to_string())
                    .or_default()
                    .insert(host);
            }
            (Approval::Always, GrantKey::Session(_)) | (Approval::Once, _) => {
                for pending in &waiting {
                    self.once.insert((plugin_id.to_string(), pending.session));
                }
            }
        }
        answered.run = waiting
            .into_iter()
            .filter_map(|pending| self.admit(pending))
            .collect();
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
        self.once.retain(|(id, _)| id != plugin_id);
        self.asking.retain(|(id, _), _| id != plugin_id);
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

    fn ask(gate: &mut ExecGate, request: u32, session: &SessionInfo) -> GateDecision {
        gate.request("p", request, session, "uptime", 5000)
    }

    #[test]
    fn first_request_asks_then_always_runs_without_asking() {
        let mut gate = ExecGate::default();
        let web = ssh(1, Some(7));
        assert_eq!(
            ask(&mut gate, 1, &web),
            GateDecision::Ask {
                host_label: "s1".into()
            }
        );
        // A second request waits behind the dialog instead of asking again.
        assert_eq!(ask(&mut gate, 2, &web), GateDecision::Queue);
        let answered = gate.answer("p", GrantKey::Host(7), Approval::Always);
        let ids: Vec<u32> = answered.run.iter().map(|p| p.request).collect();
        assert_eq!(ids, vec![1, 2]);
        assert!(answered.denied.is_empty());
        // Another session to the same saved host runs straight away.
        assert_eq!(ask(&mut gate, 3, &ssh(2, Some(7))), GateDecision::Run);
    }

    #[test]
    fn quick_connection_cannot_be_allowed_always() {
        let mut gate = ExecGate::default();
        let quick = ssh(1, None);
        assert!(matches!(
            ask(&mut gate, 1, &quick),
            GateDecision::Ask { .. }
        ));
        let answered = gate.answer("p", GrantKey::Session(1), Approval::Always);
        assert_eq!(answered.run.len(), 1);
        assert!(gate.saved("p").is_empty());
        // Acts as Once: the same session runs, a new quick one asks again.
        assert_eq!(ask(&mut gate, 2, &quick), GateDecision::Run);
        assert!(matches!(
            ask(&mut gate, 3, &ssh(2, None)),
            GateDecision::Ask { .. }
        ));
    }

    #[test]
    fn once_covers_only_that_session() {
        let mut gate = ExecGate::default();
        assert!(matches!(
            ask(&mut gate, 1, &ssh(1, Some(7))),
            GateDecision::Ask { .. }
        ));
        gate.answer("p", GrantKey::Host(7), Approval::Once);
        assert_eq!(ask(&mut gate, 2, &ssh(1, Some(7))), GateDecision::Run);
        assert!(matches!(
            ask(&mut gate, 3, &ssh(2, Some(7))),
            GateDecision::Ask { .. }
        ));
        assert!(gate.saved("p").is_empty());
    }

    #[test]
    fn deny_fails_waiting_requests() {
        let mut gate = ExecGate::default();
        let web = ssh(1, Some(7));
        ask(&mut gate, 1, &web);
        ask(&mut gate, 2, &web);
        let answered = gate.answer("p", GrantKey::Host(7), Approval::Deny);
        assert!(answered.run.is_empty());
        assert_eq!(answered.denied.len(), 2);
        // Denying isn't remembered: the next request asks again.
        assert!(matches!(ask(&mut gate, 3, &web), GateDecision::Ask { .. }));
    }

    #[test]
    fn fifth_concurrent_request_is_queued_and_runs_after_finish() {
        let mut gate = ExecGate::default();
        gate.set_saved("p", vec![7]);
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
        let mut gate = ExecGate::default();
        ask(&mut gate, 1, &ssh(1, Some(7)));
        gate.forget_plugin("p");
        let answered = gate.answer("p", GrantKey::Host(7), Approval::Always);
        assert!(answered.run.is_empty() && answered.denied.is_empty());
        assert!(gate.finished("p").is_none());
    }
}
