//! What the plugin finds around it: sessions, servers, hosts, web answers,
//! files and time. Set these up before, or change them as the test goes on.

use std::time::Duration;

use anyhow::Result;
use hexa_plugin_runtime::{
    Event, session_activated_event, session_failed_event, session_opened_event,
    terminal_output_event, theme_changed_event,
};

use super::{
    FakeExec, FetchResponse, ForwardInfo, Harness, LocalStats, RemoteOutput, SavedHostInfo,
    SessionInfo, SnippetInfo, SyncSummary, ThemeColors,
};

impl Harness {
    /// Opens `session` and puts it in front.
    pub fn session_active(&mut self, session: SessionInfo) {
        let id = session.id;
        let new = !self.sessions.iter().any(|s| s.id == id);
        if new {
            self.sessions.push(session.clone());
        }
        self.active = Some(id);
        self.push_sessions();
        if new {
            self.call(|i| i.call_event(session_opened_event(&session)));
        }
        let active = self.sessions.iter().find(|s| s.id == id).cloned();
        self.call(|i| i.call_event(session_activated_event(active.as_ref())));
    }

    /// Replaces the open sessions; none is in front.
    pub fn sessions(&mut self, list: Vec<SessionInfo>) {
        // A closed session's watch ends with it.
        self.watched.retain(|id| list.iter().any(|s| s.id == *id));
        self.sessions = list;
        self.active = None;
        self.push_sessions();
    }

    /// Commands starting with `prefix` print `stdout` and exit 0. When
    /// several rules match, the newest wins, so a test can change what a
    /// server answers from one sample to the next.
    pub fn on_exec(&mut self, prefix: &str, stdout: &str) {
        self.on_exec_output(
            prefix,
            RemoteOutput {
                exit_code: Some(0),
                stdout: stdout.as_bytes().to_vec(),
                stderr: Vec::new(),
            },
        );
    }

    pub fn on_exec_output(&mut self, prefix: &str, output: RemoteOutput) {
        self.fakes.push(FakeExec {
            prefix: prefix.to_string(),
            result: Ok(output),
        });
    }

    /// Commands starting with `prefix` fail to run, with `message`.
    pub fn on_exec_error(&mut self, prefix: &str, message: &str) {
        self.fakes.push(FakeExec {
            prefix: prefix.to_string(),
            result: Err(message.to_string()),
        });
    }

    /// Whether the user allows commands on servers and reading their
    /// terminals (default yes), as well as work on their files and
    /// forwards, opening and closing sessions, changes to saved hosts,
    /// looking at typed lines, programs on this PC, and servers that aren't
    /// on the plugin's list. With no, every request ends with "denied by the
    /// user".
    pub fn approve_hosts(&mut self, approve: bool) {
        self.approve = approve;
    }

    pub fn set_local(&mut self, stats: LocalStats) {
        *self.local.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(stats);
    }

    /// Locks or unlocks the vault; unlocking hands the plugin what it
    /// stored so far.
    pub fn set_vault_locked(&mut self, locked: bool) {
        self.vault_locked = locked;
        if locked {
            self.instance.lock_kv();
        } else {
            self.instance.set_kv(self.kv.clone());
        }
    }

    /// Moves the clock on: answers to earlier commands arrive first, then
    /// timers fire in order up to the new time.
    pub fn advance(&mut self, by: Duration) {
        for event in std::mem::take(&mut self.answers) {
            self.call(|i| i.call_event(event));
        }
        let until = self.now + by;
        while let Some(due) = self.instance.next_timer().filter(|due| *due <= until) {
            self.now = self.now.max(due);
            let fired = self.instance.due_timers(self.now);
            for id in fired {
                self.call(|i| i.call_event(Event::Timer(id)));
            }
            if self.stopped.is_some() {
                break;
            }
        }
        self.now = until;
    }

    /// The session prints `text`; a plugin watching it gets it at the next
    /// [`Harness::advance`], others never do.
    pub fn terminal_output(&mut self, session: u64, text: &str) {
        if self.watched.contains(&session) {
            self.answers
                .push(terminal_output_event(session, text.to_string()));
        }
    }

    /// The text on the session's cursor row, checked before a password is
    /// typed.
    pub fn set_cursor_line(&mut self, session: u64, line: &str) {
        self.cursor_lines.insert(session, line.to_string());
    }

    /// The session logged in as `user`, with a saved password or (with
    /// `password` false) a key.
    pub fn set_login(&mut self, session: u64, user: &str, password: bool) {
        self.logins.insert(session, (user.to_string(), password));
    }

    /// What the next sync answers. Without this, it answers the counts
    /// against the group's previous sync.
    pub fn sync_result(&mut self, result: Result<SyncSummary, String>) {
        self.sync_result = Some(result);
    }

    /// The saved hosts `hosts.list` answers with.
    pub fn saved_hosts(&mut self, hosts: Vec<SavedHostInfo>) {
        self.saved_hosts = hosts;
    }

    /// Requests to URLs starting with `prefix` answer `status` and `body`.
    /// When several rules match, the newest wins.
    pub fn on_http(&mut self, prefix: &str, status: u16, body: &[u8]) {
        self.on_http_response(
            prefix,
            FetchResponse {
                status,
                headers: Vec::new(),
                body: body.to_vec(),
            },
        );
    }

    pub fn on_http_response(&mut self, prefix: &str, response: FetchResponse) {
        self.http.push((prefix.to_string(), Ok(response)));
    }

    /// Requests to URLs starting with `prefix` fail with `message`.
    pub fn on_http_error(&mut self, prefix: &str, message: &str) {
        self.http
            .push((prefix.to_string(), Err(message.to_string())));
    }

    /// The file the next open dialog picks. Without one, it is cancelled.
    pub fn pick_file(&mut self, name: &str, data: &[u8]) {
        self.open_file = Some((name.to_string(), data.to_vec()));
    }

    /// The saved host's login, for `secrets.request-password`.
    pub fn set_credential(&mut self, host: u64, user: &str, password: &str) {
        self.credentials
            .insert(host, (user.to_string(), password.to_string()));
    }

    /// Puts a file on the session's server, for `sftp`; the folders above it
    /// come along.
    pub fn remote_file(&mut self, session: u64, path: &str, data: &[u8]) {
        self.servers.put(session, path, data);
    }

    /// The saved forwarding rules `forwards.list` answers with.
    pub fn forward_rules(&mut self, rules: Vec<ForwardInfo>) {
        self.servers.forwards = rules;
    }

    /// The snippets `snippets.list` answers with; mark the plugin's own.
    pub fn saved_snippets(&mut self, snippets: Vec<SnippetInfo>) {
        self.servers.snippets = snippets;
    }

    /// The session couldn't connect or lost its connection.
    pub fn session_failed(&mut self, session: u64, reason: &str) {
        self.call(|i| i.call_event(session_failed_event(session, reason.to_string())));
    }

    /// The user picks a host on the Hosts page, or none.
    pub fn select_host(&mut self, host: Option<u64>) {
        self.call(|i| i.call_event(Event::HostSelected(host)));
    }

    /// The window's colors change.
    pub fn set_theme(&mut self, colors: ThemeColors) {
        self.call(|i| i.call_event(theme_changed_event(colors)));
    }
}
