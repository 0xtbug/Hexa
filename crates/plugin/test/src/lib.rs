//! Test Hexa plugins without Hexa: [`Harness`] runs a built plugin with the
//! same sandbox, budgets and limits, against a fake clock, fake sessions and
//! fake servers.
//!
//! ```ignore
//! use hexa_plugin_test::{Harness, ssh, wasm_path};
//!
//! #[test]
//! fn shows_cpu() {
//!     let mut h = Harness::load(wasm_path!()).unwrap();
//!     h.grant_all();
//!     h.session_active(ssh("web-1"));
//!     h.on_exec("cat /proc/stat", "cpu  10 0 5 100\n");
//!     h.advance(Duration::from_secs(2)); // the plugin's timer asks
//!     h.advance(Duration::ZERO); // the answer arrives
//!     assert_eq!(h.status_text(0).as_deref(), Some("CPU 10%"));
//! }
//! ```

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use hexa_plugin_runtime::{
    CallError, CommandSpec, Effect, Engine, Event, HostCtx, Instance, LocalSource, Manifest,
    Permission, credential_event, exec_done_event, file_picked_event, file_saved_event,
    forward_created_event, forward_done_event, forwards_listed_event, hosts_listed_event,
    http_done_event, input_sent_event, load_component, password_prompt, password_sent_event,
    session_activated_event, session_failed_event, sftp_event, snippet_removed_event,
    snippet_saved_event, snippets_listed_event, synced_event, terminal_output_event,
    theme_changed_event, watch_done_event,
};
use serde_json::{Value, json};

pub use hexa_plugin_runtime::{
    Backdrop, DecorChange, Disk, Fetch, FetchResponse, ForwardInfo, ForwardKind, ForwardState,
    HostEntry, Level, LocalStats, NewForward, Panel, RemoteOutput, SavedHostInfo, SessionInfo,
    SessionKind, SnippetInfo, StatusItem, SyncSummary, ThemeColors, TraceEntry, Widget, WorldState,
};

/// The plugin a crate builds with `cargo hexa build`.
#[macro_export]
macro_rules! wasm_path {
    () => {
        concat!(env!("CARGO_MANIFEST_DIR"), "/target/hexa/plugin.wasm")
    };
}

/// An SSH session to a saved host, named `label`.
pub fn ssh(label: &str) -> SessionInfo {
    SessionInfo {
        id: next_session_id(),
        kind: SessionKind::Ssh,
        host_id: Some(1),
        label: label.to_string(),
        connected: true,
    }
}

/// A local terminal.
pub fn local_shell() -> SessionInfo {
    SessionInfo {
        id: next_session_id(),
        kind: SessionKind::Local,
        host_id: None,
        label: "local".to_string(),
        connected: true,
    }
}

fn next_session_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Local stats the test chose, or an error until it chose some.
#[derive(Default)]
struct FakeLocal(Mutex<Option<LocalStats>>);

impl LocalSource for FakeLocal {
    fn stats(&self) -> Result<LocalStats, String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| "no local stats set in the test (set_local)".to_string())
    }
}

mod server;

/// What a fake server answers to commands starting with `prefix`.
struct FakeExec {
    prefix: String,
    result: Result<RemoteOutput, String>,
}

/// A plugin running in a fake Hexa. Every call is synchronous; time only
/// moves with [`Harness::advance`].
pub struct Harness {
    instance: Instance,
    /// Holds the plugin's log and compile cache.
    dir: tempfile::TempDir,
    manifest_permissions: BTreeSet<Permission>,
    now: Instant,
    local: Arc<FakeLocal>,
    sessions: Vec<SessionInfo>,
    active: Option<u64>,
    fakes: Vec<FakeExec>,
    approve: bool,
    /// Answers and terminal output waiting for the next `advance`.
    answers: Vec<Event>,
    /// Sessions the plugin watches, in the order it asked.
    watched: Vec<u64>,
    /// The text under each session's cursor.
    cursor_lines: HashMap<u64, String>,
    /// Each session's login: the user, and whether it is a password.
    logins: HashMap<u64, (String, bool)>,
    vault_locked: bool,
    passwords_sent: Vec<u64>,
    synced: Vec<(String, Option<u64>, Vec<HostEntry>)>,
    backdrop: Option<(Backdrop, f32)>,
    /// The answer to the next sync, instead of the counted one.
    sync_result: Option<Result<SyncSummary, String>>,
    /// Text typed into each session, in order.
    typed: Vec<(u64, String)>,
    saved_hosts: Vec<SavedHostInfo>,
    /// Fake servers: a URL prefix and what it answers; the newest wins.
    http: Vec<(String, Result<FetchResponse, String>)>,
    fetches: Vec<Fetch>,
    /// The file the next open dialog picks; `None` cancels it.
    open_file: Option<(String, Vec<u8>)>,
    saved_files: Vec<(String, Vec<u8>)>,
    /// Saved hosts' logins: user and password.
    credentials: HashMap<u64, (String, String)>,
    execs: Vec<(String, String)>,
    servers: server::FakeServers,
    status: BTreeMap<u8, StatusItem>,
    /// The panels shown now, by id.
    panels: BTreeMap<String, Panel>,
    notifications: Vec<(Level, String)>,
    commands: Vec<CommandSpec>,
    decor: Vec<DecorChange>,
    kv: BTreeMap<String, Vec<u8>>,
    /// The newest confirm and prompt dialogs not answered yet.
    confirm: Option<u32>,
    prompt: Option<u32>,
    stopped: Option<String>,
}

impl Harness {
    /// Loads the plugin and runs its `init`. The API version and
    /// permissions come from the `plugin.toml` in the nearest folder above
    /// `wasm`; without one it is a 0.7 plugin asking for every permission.
    /// Like an installed plugin, it starts with every permission it asks
    /// for; [`Harness::grant`] narrows them.
    pub fn load(wasm: impl AsRef<Path>) -> Result<Harness> {
        let wasm = wasm.as_ref();
        // The plugin's folder holds plugin.toml and assets/; without a
        // manifest, the folder of the wasm stands in.
        let folder = wasm
            .ancestors()
            .skip(1)
            .find(|dir| dir.join("plugin.toml").is_file());
        let manifest = folder.map(Manifest::load).transpose()?;
        let plugin_dir = folder.or_else(|| wasm.parent()).map(Path::to_path_buf);
        let (id, asked) = match &manifest {
            Some(m) => (
                m.id.clone(),
                m.permissions.iter().copied().collect::<BTreeSet<_>>(),
            ),
            None => (
                "test.plugin".to_string(),
                Permission::ALL.iter().copied().collect(),
            ),
        };
        let dir = tempfile::tempdir().context("making a folder for the test")?;
        let engine = Engine::shared()?;
        let (component, _) = load_component(engine, wasm, &dir.path().join("cache"))
            .with_context(|| format!("loading {}", wasm.display()))?;
        let local = Arc::new(FakeLocal::default());
        let ctx = HostCtx {
            plugin_id: id,
            granted: asked.clone(),
            kv: Some(BTreeMap::new()),
            log_path: dir.path().join("plugin.log"),
            local: Some(local.clone()),
            network: manifest
                .as_ref()
                .map(|m| m.network_rules())
                .unwrap_or_default(),
            files_dir: Some(dir.path().join("files")),
            plugin_dir,
        };
        let instance = Instance::new(engine, &component, ctx)?;
        let mut harness = Harness {
            instance,
            dir,
            manifest_permissions: asked,
            now: Instant::now(),
            local,
            sessions: Vec::new(),
            active: None,
            fakes: Vec::new(),
            approve: true,
            answers: Vec::new(),
            watched: Vec::new(),
            cursor_lines: HashMap::new(),
            logins: HashMap::new(),
            vault_locked: false,
            passwords_sent: Vec::new(),
            synced: Vec::new(),
            backdrop: None,
            sync_result: None,
            typed: Vec::new(),
            saved_hosts: Vec::new(),
            http: Vec::new(),
            fetches: Vec::new(),
            open_file: None,
            saved_files: Vec::new(),
            credentials: HashMap::new(),
            execs: Vec::new(),
            servers: server::FakeServers::default(),
            status: BTreeMap::new(),
            panels: BTreeMap::new(),
            notifications: Vec::new(),
            commands: Vec::new(),
            decor: Vec::new(),
            kv: BTreeMap::new(),
            confirm: None,
            prompt: None,
            stopped: None,
        };
        harness.call(Instance::call_init);
        Ok(harness)
    }

    /// Grants every permission the plugin asks for again, after
    /// [`Harness::grant`] narrowed them.
    pub fn grant_all(&mut self) {
        self.instance.set_granted(self.manifest_permissions.clone());
    }

    /// Grants exactly these permissions (names as in `plugin.toml`, such as
    /// `"remote.exec"`); unknown names are ignored.
    pub fn grant(&mut self, names: &[&str]) {
        let granted = names.iter().filter_map(|n| Permission::parse(n)).collect();
        self.instance.set_granted(granted);
    }

    /// Opens `session` and puts it in front.
    pub fn session_active(&mut self, session: SessionInfo) {
        let id = session.id;
        if !self.sessions.iter().any(|s| s.id == id) {
            self.sessions.push(session);
        }
        self.active = Some(id);
        self.push_sessions();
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

    fn push_sessions(&mut self) {
        self.instance
            .set_sessions(self.active, self.sessions.clone());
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
    /// forwards. With no, every request ends with "denied by
    /// the user".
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

    /// Sessions a password was typed into, in order.
    pub fn passwords_sent(&self) -> Vec<u64> {
        self.passwords_sent.clone()
    }

    /// Sessions the plugin watches now.
    pub fn watched(&self) -> Vec<u64> {
        self.watched.clone()
    }

    /// Every sync that succeeded: group, `via` session and entries.
    pub fn synced(&self) -> Vec<(String, Option<u64>, Vec<HostEntry>)> {
        self.synced.clone()
    }

    /// The last `appearance.set-backdrop`, with its opacity as Hexa would
    /// use it (raised to 0.5).
    pub fn backdrop(&self) -> Option<(Backdrop, f32)> {
        self.backdrop
    }

    /// What the next sync answers. Without this, it answers the counts
    /// against the group's previous sync.
    pub fn sync_result(&mut self, result: Result<SyncSummary, String>) {
        self.sync_result = Some(result);
    }

    /// Text the plugin typed into each session, in order.
    pub fn typed(&self) -> Vec<(u64, String)> {
        self.typed.clone()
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

    /// Every request the plugin sent, in order.
    pub fn fetches(&self) -> Vec<Fetch> {
        self.fetches.clone()
    }

    /// The file the next open dialog picks. Without one, it is cancelled.
    pub fn pick_file(&mut self, name: &str, data: &[u8]) {
        self.open_file = Some((name.to_string(), data.to_vec()));
    }

    /// Files saved through the save dialog: name and bytes.
    pub fn saved_files(&self) -> Vec<(String, Vec<u8>)> {
        self.saved_files.clone()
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

    /// What the server's file holds now; `None` without one.
    pub fn remote_file_data(&self, session: u64, path: &str) -> Option<Vec<u8>> {
        self.servers.file(session, path)
    }

    /// The saved forwarding rules `forwards.list` answers with.
    pub fn forward_rules(&mut self, rules: Vec<ForwardInfo>) {
        self.servers.forwards = rules;
    }

    /// The rules as the plugin left them.
    pub fn forwards(&self) -> Vec<ForwardInfo> {
        self.servers.forwards.clone()
    }

    /// The snippets `snippets.list` answers with; mark the plugin's own.
    pub fn saved_snippets(&mut self, snippets: Vec<SnippetInfo>) {
        self.servers.snippets = snippets;
    }

    /// The snippets as the plugin left them.
    pub fn snippets(&self) -> Vec<SnippetInfo> {
        self.servers.snippets.clone()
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

    /// The plugin's private folder (`files`).
    pub fn files_dir(&self) -> std::path::PathBuf {
        self.dir.path().join("files")
    }

    /// What Hexa answers to `send-password`, checked in Hexa's order.
    fn password_answer(&mut self, session: u64) -> Result<(), String> {
        if !self.sessions.iter().any(|s| s.id == session) {
            return Err("the session is closed".into());
        }
        if !self.watched.contains(&session) {
            return Err("the session isn't watched".into());
        }
        let (user, password) = self
            .logins
            .get(&session)
            .cloned()
            .ok_or("no saved login for this session")?;
        if self.vault_locked {
            return Err("the vault is locked".into());
        }
        if !password {
            return Err("the login uses a key, not a password".into());
        }
        let line = self.cursor_lines.get(&session).cloned().unwrap_or_default();
        password_prompt(&line, Some(&user))?;
        self.passwords_sent.push(session);
        Ok(())
    }

    /// The counts a sync of `group` to `entries` gives after its last one.
    fn sync_counts(&self, group: &str, entries: &[HostEntry]) -> SyncSummary {
        let before: Vec<HostEntry> = self
            .synced
            .iter()
            .rev()
            .find(|(g, _, _)| g == group)
            .map(|(_, _, e)| e.clone())
            .unwrap_or_default();
        let mut summary = SyncSummary::default();
        for entry in entries {
            match before.iter().find(|b| b.key == entry.key) {
                None => summary.added += 1,
                Some(old) if old != entry => summary.updated += 1,
                Some(_) => {}
            }
        }
        summary.removed = before
            .iter()
            .filter(|b| !entries.iter().any(|e| e.key == b.key))
            .count() as u32;
        summary
    }

    /// One frame for a plugin that draws decorations.
    pub fn tick(&mut self, state: WorldState) {
        self.call(|i| i.call_tick(state));
    }

    pub fn run_command(&mut self, id: &str) {
        self.call(|i| i.call_run_command(id));
    }

    pub fn click(&mut self, id: &str) {
        self.call(|i| i.call_event(Event::Click(id.to_string())));
    }

    pub fn toggle(&mut self, id: &str, on: bool) {
        self.call(|i| i.call_event(Event::Toggled((id.to_string(), on))));
    }

    pub fn input(&mut self, id: &str, value: &str) {
        self.call(|i| i.call_event(Event::InputChanged((id.to_string(), value.to_string()))));
    }

    pub fn status_click(&mut self, slot: u8) {
        self.call(|i| i.call_event(Event::StatusClicked(slot)));
    }

    /// Answers the newest open confirm dialog; does nothing without one.
    pub fn answer_confirm(&mut self, yes: bool) {
        if let Some(id) = self.confirm.take() {
            self.call(|i| i.call_event(Event::Confirmed((id, yes))));
        }
    }

    /// Answers the newest open prompt; `None` cancels it.
    pub fn answer_prompt(&mut self, value: Option<&str>) {
        if let Some(id) = self.prompt.take() {
            let value = value.map(str::to_string);
            self.call(|i| i.call_event(Event::Prompted((id, value))));
        }
    }

    pub fn status_text(&self, slot: u8) -> Option<String> {
        self.status.get(&slot).map(|item| item.text.clone())
    }

    pub fn status(&self, slot: u8) -> Option<StatusItem> {
        self.status.get(&slot).cloned()
    }

    /// The panel `main` (what `PanelBuilder` shows), or else the first by
    /// id.
    pub fn panel(&self) -> Option<Panel> {
        self.panels
            .get("main")
            .or_else(|| self.panels.values().next())
            .cloned()
    }

    /// The panel with this id.
    pub fn panel_by_id(&self, id: &str) -> Option<Panel> {
        self.panels.get(id).cloned()
    }

    /// The ids of the panels shown now.
    pub fn panel_ids(&self) -> Vec<String> {
        self.panels.keys().cloned().collect()
    }

    /// [`Harness::panel`] as pretty JSON with sorted keys, for snapshot
    /// tests; `null` without a panel.
    pub fn panel_json(&self) -> String {
        let value = self.panel().as_ref().map_or(Value::Null, panel_value);
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }

    pub fn notifications(&self) -> Vec<(Level, String)> {
        self.notifications.clone()
    }

    /// The plugin's log: its `host.log` lines, stdout and stderr, and every
    /// command it ran.
    pub fn log_lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("plugin.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// The commands the plugin ran: session label and command.
    pub fn execs(&self) -> Vec<(String, String)> {
        self.execs.clone()
    }

    /// The palette commands it registered.
    pub fn commands(&self) -> Vec<CommandSpec> {
        self.commands.clone()
    }

    /// Every decoration change, oldest first.
    pub fn decor(&self) -> Vec<DecorChange> {
        self.decor.clone()
    }

    /// The values it stored.
    pub fn stored(&self) -> BTreeMap<String, Vec<u8>> {
        self.kv.clone()
    }

    /// The plugin's recent calls, as the inspector shows them.
    pub fn trace(&self) -> Vec<TraceEntry> {
        self.instance
            .trace()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries()
    }

    /// Why the plugin was stopped (a trap, or a time or memory limit), if
    /// it was.
    pub fn stopped(&self) -> Option<String> {
        self.stopped.clone()
    }

    /// Calls into the plugin at the fake time, then takes in what it did.
    fn call(&mut self, f: impl FnOnce(&mut Instance) -> Result<(), CallError>) {
        if self.stopped.is_some() {
            return;
        }
        self.instance.set_now(self.now);
        match f(&mut self.instance) {
            Ok(()) => {}
            Err(CallError::Plugin(err)) => self.notifications.push((Level::Error, err)),
            Err(CallError::Trap(reason)) => self.stopped = Some(reason),
        }
        for effect in self.instance.take_effects() {
            self.apply(effect);
        }
    }

    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::Notify(level, text) => self.notifications.push((level, text)),
            Effect::Command(spec) => {
                self.commands.retain(|c| c.id != spec.id);
                self.commands.push(spec);
            }
            Effect::KvSet(key, Some(value)) => {
                self.kv.insert(key, value);
            }
            Effect::KvSet(key, None) => {
                self.kv.remove(&key);
            }
            Effect::Decor(change) => self.decor.push(change),
            Effect::Status(slot, Some(item)) => {
                self.status.insert(slot, item);
            }
            Effect::Status(slot, None) => {
                self.status.remove(&slot);
            }
            Effect::Panel(id, Some(panel)) => {
                self.panels.insert(id, panel);
            }
            Effect::Panel(id, None) => {
                self.panels.remove(&id);
            }
            Effect::Confirm { id, .. } => self.confirm = Some(id),
            Effect::Prompt { id, .. } => self.prompt = Some(id),
            Effect::Exec {
                request,
                session,
                command,
                ..
            } => {
                let label = self
                    .sessions
                    .iter()
                    .find(|s| s.id == session)
                    .map_or_else(String::new, |s| s.label.clone());
                let result = if !self.approve {
                    Err("denied by the user".to_string())
                } else {
                    self.fakes
                        .iter()
                        .rev()
                        .find(|f| command.starts_with(&f.prefix))
                        .map_or_else(
                            || Err(format!("no fake output for `{command}` (on_exec)")),
                            |f| f.result.clone(),
                        )
                };
                self.execs.push((label, command));
                self.answers.push(exec_done_event(request, result));
            }
            Effect::Watch { request, session } => {
                let result = if self.approve {
                    if !self.watched.contains(&session) {
                        self.watched.push(session);
                    }
                    Ok(())
                } else {
                    Err("denied by the user".to_string())
                };
                self.answers.push(watch_done_event(request, result));
            }
            Effect::Unwatch { session } => self.watched.retain(|s| *s != session),
            Effect::SendPassword { request, session } => {
                let result = self.password_answer(session);
                self.answers.push(password_sent_event(request, result));
            }
            Effect::SyncHosts {
                request,
                group,
                via,
                entries,
            } => {
                let result = self
                    .sync_result
                    .take()
                    .unwrap_or_else(|| Ok(self.sync_counts(&group, &entries)));
                if result.is_ok() {
                    self.synced.push((group, via, entries));
                }
                self.answers.push(synced_event(request, result));
            }
            Effect::SetBackdrop { backdrop, opacity } => self.backdrop = Some((backdrop, opacity)),
            Effect::SendInput {
                request,
                session,
                text,
            } => {
                let result = if !self.sessions.iter().any(|s| s.id == session) {
                    Err("the session is closed".to_string())
                } else if !self.approve {
                    Err("denied by the user".to_string())
                } else {
                    self.typed.push((session, text));
                    Ok(())
                };
                self.answers.push(input_sent_event(request, result));
            }
            Effect::ListHosts { request } => {
                let result = if self.vault_locked {
                    Err("the vault is locked".to_string())
                } else {
                    Ok(self.saved_hosts.clone())
                };
                self.answers.push(hosts_listed_event(request, result));
            }
            Effect::Fetch { request, fetch } => {
                let result = self
                    .http
                    .iter()
                    .rev()
                    .find(|(prefix, _)| fetch.url.starts_with(prefix.as_str()))
                    .map(|(_, result)| result.clone())
                    .unwrap_or_else(|| Err(format!("no fake server for {}", fetch.url)));
                self.fetches.push(fetch);
                self.answers.push(http_done_event(request, result));
            }
            Effect::PickOpen { request, .. } => {
                let result = self.open_file.take().ok_or_else(|| "cancelled".to_string());
                self.answers.push(file_picked_event(request, result));
            }
            Effect::PickSave {
                request,
                name,
                data,
            } => {
                self.saved_files.push((name.clone(), data));
                self.answers.push(file_saved_event(request, Ok(name)));
            }
            Effect::RequestPassword { request, host, .. } => {
                let event = match self.credentials.get(&host) {
                    None => credential_event(request, Err(format!("no saved host {host}"))),
                    Some(_) if !self.approve => {
                        credential_event(request, Err("denied by the user".into()))
                    }
                    Some((user, password)) => {
                        credential_event(request, Ok((user.clone(), password.as_str())))
                    }
                };
                self.answers.push(event);
            }
            Effect::Sftp {
                request,
                session,
                op,
            } => {
                let kind = op.kind();
                let result = if self.approve {
                    self.servers.sftp(session, op)
                } else {
                    Err("denied by the user".to_string())
                };
                self.answers.push(sftp_event(request, kind, result));
            }
            Effect::ListForwards { request } => {
                let result = if self.vault_locked {
                    Err("the vault is locked".to_string())
                } else {
                    Ok(self.servers.forwards.clone())
                };
                self.answers.push(forwards_listed_event(request, result));
            }
            Effect::SwitchForward { request, rule, on } => {
                let result = self.servers.switch_forward(rule, on, self.approve);
                self.answers.push(forward_done_event(request, result));
            }
            Effect::CreateForward { request, rule } => {
                let result = self.servers.create_forward(rule, self.approve);
                self.answers.push(forward_created_event(request, result));
            }
            Effect::ListSnippets { request } => {
                let result = Ok(self.servers.snippets.clone());
                self.answers.push(snippets_listed_event(request, result));
            }
            Effect::SaveSnippet { request, draft } => {
                let result = self.servers.save_snippet(draft);
                self.answers.push(snippet_saved_event(request, result));
            }
            Effect::RemoveSnippet { request, id } => {
                let result = self.servers.remove_snippet(id);
                self.answers.push(snippet_removed_event(request, result));
            }
        }
    }
}

fn panel_value(panel: &Panel) -> Value {
    let widgets: Vec<Value> = panel.widgets.iter().map(widget_value).collect();
    json!({ "title": panel.title, "widgets": widgets })
}

fn widget_value(widget: &Widget) -> Value {
    match widget {
        Widget::Heading(text) => json!({ "heading": text }),
        Widget::Text(text) => json!({ "text": text }),
        Widget::Stat { label, value } => json!({ "stat": { "label": label, "value": value } }),
        Widget::Bar {
            label,
            value,
            fraction,
        } => json!({ "bar": { "label": label, "value": value, "fraction": fraction } }),
        Widget::Chart { label, points } => json!({ "chart": { "label": label, "points": points } }),
        Widget::Button { id, label } => json!({ "button": { "id": id, "label": label } }),
        Widget::Input { id, label, value } => {
            json!({ "input": { "id": id, "label": label, "value": value } })
        }
        Widget::Toggle { id, label, on } => {
            json!({ "toggle": { "id": id, "label": label, "on": on } })
        }
        Widget::Separator => json!("separator"),
        Widget::Rows(rows) => {
            let rows: Vec<Value> = rows
                .iter()
                .map(|r| {
                    json!({ "id": r.id, "title": r.title, "detail": r.detail, "trailing": r.trailing })
                })
                .collect();
            json!({ "rows": rows })
        }
        Widget::Image(i) => {
            json!({ "image": { "path": i.path, "width": i.width, "height": i.height } })
        }
    }
}
