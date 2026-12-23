//! The plugin host as a GPUI entity: starts enabled plugins, drains their
//! effects on the UI thread, and offers what the app shows (palette
//! commands, notifications, decorations, the Plugins page).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

mod server;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use gpui_kit::*;
use hexa_store::{ForwardRule, NetGrant, Store, SyncedHost};

pub use server::ForwardReport;

use crate::Permission;
use crate::catalog::{Catalog, CatalogDone, Downloader};
use crate::cert::Probe;
use crate::decor::DecorState;
use crate::dev::DevWatcher;
use crate::exec::{Approval, Capability, GateDecision, GrantKey, HostGate, Pending as ExecPending};
use crate::http::{Fetcher, Prober, curl_fetch, curl_probe};
use crate::registry::{Installed, Pending, Registry};
use crate::terminal::{OutputTap, Watchers};
use crate::ui_state::UiState;
use crate::worker::{Request, Stats, Status, Worker};
use hexa_plugin_runtime::{
    Backdrop, Effect, Event, HostCtx, HostEntry, Level, LocalSource, RemoteOutput, SessionInfo,
    SessionKind, SyncSummary, SystemSource, TraceEntry, WorldState, exec_done_event,
    password_sent_event, session_activated_event, session_opened_event, synced_event,
    terminal_output_event, watch_done_event,
};
use hexa_plugin_runtime::{
    CatalogEntry, FILE_MAX, Fetch, FetchResponse, HTTP_IN_FLIGHT, SUPPORTED_APIS, SavedHostInfo,
    append_line, credential_event, file_picked_event, file_saved_event, hosts_listed_event,
    http_done_event, input_sent_event, newer, parse_schemes, theme_changed_event,
};
use hexa_session::WeakConnection;

/// What a request to a server the user denied gets.
fn denied(origin: &str) -> String {
    format!("the user denied access to {origin}")
}

/// How often the host collects what plugins produced.
const POLL: Duration = Duration::from_millis(50);

/// How often development folders are checked for a new build.
const DEV_CHECK: Duration = Duration::from_millis(500);

/// A palette entry from a plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginCommand {
    pub plugin_id: String,
    pub plugin_name: String,
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    /// The shortcut the plugin suggests.
    pub shortcut: Option<String>,
}

/// The commands every running plugin registered.
#[derive(Default)]
pub struct CommandBook {
    commands: Vec<PluginCommand>,
}

impl CommandBook {
    /// Records a `Command` effect; other effects are ignored.
    pub fn apply(&mut self, plugin_id: &str, plugin_name: &str, effect: &Effect) {
        let Effect::Command(spec) = effect else {
            return;
        };
        self.commands
            .retain(|c| !(c.plugin_id == plugin_id && c.id == spec.id));
        self.commands.push(PluginCommand {
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            id: spec.id.clone(),
            title: spec.title.clone(),
            keywords: spec.keywords.clone(),
            shortcut: spec.shortcut.clone(),
        });
        self.commands
            .sort_by(|a, b| (&a.plugin_name, &a.title).cmp(&(&b.plugin_name, &b.title)));
    }

    pub fn list(&self) -> Vec<PluginCommand> {
        self.commands.clone()
    }

    pub fn remove_plugin(&mut self, plugin_id: &str) {
        self.commands.retain(|c| c.plugin_id != plugin_id);
    }
}

/// What the host tells the window.
#[derive(Clone, Debug)]
pub enum PluginHostEvent {
    /// Show a notification.
    Notify(Level, String),
    /// Ask the user yes or no; answer with [`PluginHost::answer_confirm`].
    Confirm {
        plugin_id: String,
        plugin_name: String,
        id: u32,
        title: String,
        text: String,
    },
    /// Ask the user for a line of text; answer with
    /// [`PluginHost::answer_prompt`].
    Prompt {
        plugin_id: String,
        plugin_name: String,
        id: u32,
        title: String,
        label: String,
        default: String,
    },
    /// Ask whether the plugin may use `capability` on a server; answer
    /// with [`PluginHost::answer_host`].
    ApproveHost {
        plugin_id: String,
        plugin_name: String,
        host_label: String,
        key: GrantKey,
        capability: Capability,
        /// What the session is: a local shell or serial port gets its own
        /// warning, and only "once".
        kind: SessionKind,
    },
    /// A plugin with `network-ask` wants a server the user hasn't answered
    /// for; answer with [`PluginHost::answer_server`].
    ApproveServer {
        plugin_id: String,
        plugin_name: String,
        /// `host:port`.
        origin: String,
        /// The SHA-256 of the server's certificate, `AB:CD:…`.
        fingerprint: String,
    },
    /// Type the session's login password at its prompt; answer with
    /// [`PluginHost::answer_password`]. Only sent for a watched session.
    SendPassword {
        plugin_id: String,
        request: u32,
        session: u64,
    },
    /// A plugin's `hosts.sync` changed the host list: tell the user and
    /// show the new hosts. The host already answered the plugin.
    HostsSynced {
        plugin_name: String,
        summary: SyncSummary,
    },
    /// A plugin set the window backdrop: save it as the user's setting and
    /// apply it to every window. `opacity` is already checked.
    SetBackdrop {
        plugin_name: String,
        backdrop: Backdrop,
        opacity: f32,
    },
    /// Type `text` into the session; answer with
    /// [`PluginHost::answer_input`]. Sent once the user allowed the host.
    SendInput {
        plugin_id: String,
        request: u32,
        session: u64,
        text: String,
    },
    /// Show the open dialog; answer with [`PluginHost::answer_pick_open`].
    PickOpen {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        title: String,
    },
    /// Show the save dialog for `data`; answer with
    /// [`PluginHost::answer_pick_save`].
    PickSave {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        name: String,
        data: Vec<u8>,
    },
    /// The catalog package for `id` was downloaded and checked; the
    /// Plugins page that asked for it installs it from `path`.
    PackageReady { id: String, path: PathBuf },
    /// Ask the user whether the plugin may have this saved host's
    /// password; answer with [`PluginHost::answer_credential`].
    RequestPassword {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        host_id: i64,
        host_label: String,
        reason: String,
    },
    /// Start or stop a saved rule. The window that can do it takes the
    /// request with [`PluginHost::take_switch`] and answers with
    /// [`PluginHost::answer_switch`]; if none does, the host answers.
    SwitchForward {
        plugin_id: String,
        request: u32,
        rule: ForwardRule,
        on: bool,
    },
    /// A plugin asked how the forwards are doing: every window reports its
    /// own with [`PluginHost::report_forwards`] while it handles this.
    ReportForwards,
    /// A plugin added, changed or removed snippets: show them.
    SnippetsChanged,
    /// Ask the user whether to save a rule a plugin suggests; answer with
    /// [`PluginHost::answer_new_forward`].
    ConfirmForward {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        host_label: String,
        rule: ForwardRule,
    },
}

/// A finished `http.fetch`: plugin id, request id, result.
type FetchResult = (String, u32, Result<FetchResponse, String>);
/// A plugin, and a server (`host:port`) the user hasn't answered for yet.
type ServerKey = (String, String);
type ProbeResult = (ServerKey, Result<Probe, String>);

/// A finished command: plugin id, request id, result.
type ExecResult = (String, u32, Result<RemoteOutput, String>);

/// Every installed plugin and the threads of the enabled ones.
pub struct PluginHost {
    store: Rc<Store>,
    registry: Registry,
    workers: HashMap<String, Worker>,
    /// The last status seen per plugin, to report a crash once.
    seen: HashMap<String, Status>,
    book: CommandBook,
    decor: DecorState,
    ui: UiState,
    /// Plugin folders that couldn't be read, with the reason.
    problems: Vec<(PathBuf, String)>,
    /// Whether stored values were already handed to the plugins.
    kv_sent: bool,
    animations: bool,
    gate: HostGate,
    /// The open sessions as the app last reported them.
    sessions: Vec<SessionInfo>,
    active_session: Option<u64>,
    connections: HashMap<u64, WeakConnection>,
    /// Commands run on the session runtime and report back here.
    exec_done: (mpsc::Sender<ExecResult>, mpsc::Receiver<ExecResult>),
    /// Plugins reading sessions' output.
    watchers: Watchers,
    dev_watcher: DevWatcher,
    last_dev_check: Instant,
    /// Plugins' private folders live under here, one per id.
    plugin_data: PathBuf,
    fetcher: Fetcher,
    /// Requests run on their own threads and report back here.
    fetch_done: (mpsc::Sender<FetchResult>, mpsc::Receiver<FetchResult>),
    /// Requests each plugin has in flight.
    fetching: HashMap<String, usize>,
    /// Input the user just allowed: plugin, request, session, text.
    allowed_input: Vec<(String, u32, u64, String)>,
    catalog: Catalog,
    prober: Prober,
    /// Certificates read for servers the user is asked about.
    probe_done: (mpsc::Sender<ProbeResult>, mpsc::Receiver<ProbeResult>),
    /// Requests waiting for the user to answer for their server.
    server_waiting: HashMap<ServerKey, Vec<(u32, Fetch)>>,
    /// Servers being asked about, with the key that will be pinned.
    server_asking: HashMap<ServerKey, Probe>,
    /// Servers the user denied, until the plugin restarts.
    server_denied: HashSet<ServerKey>,
    servers: server::Servers,
}

impl EventEmitter<PluginHostEvent> for PluginHost {}

impl PluginHost {
    /// Reads the plugins folder in `data_dir` and starts the enabled ones.
    pub fn new(store: Rc<Store>, data_dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut host = PluginHost {
            store,
            registry: Registry::new(data_dir.clone()),
            workers: HashMap::new(),
            seen: HashMap::new(),
            book: CommandBook::default(),
            decor: DecorState::default(),
            ui: UiState::default(),
            problems: Vec::new(),
            kv_sent: false,
            animations: true,
            gate: HostGate::default(),
            sessions: Vec::new(),
            active_session: None,
            connections: HashMap::new(),
            exec_done: mpsc::channel(),
            watchers: Watchers::default(),
            dev_watcher: DevWatcher::default(),
            last_dev_check: Instant::now(),
            plugin_data: data_dir.join("plugin-data"),
            fetcher: Arc::new(curl_fetch),
            fetch_done: mpsc::channel(),
            fetching: HashMap::new(),
            allowed_input: Vec::new(),
            catalog: Catalog::new(data_dir.join("catalog")),
            prober: Arc::new(curl_probe),
            probe_done: mpsc::channel(),
            server_waiting: HashMap::new(),
            server_asking: HashMap::new(),
            server_denied: HashSet::new(),
            servers: server::Servers::default(),
        };
        host.rescan();
        host.kv_sent = host.store.can_read_sealed();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |host, cx| host.poll(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        host
    }

    /// Reads the plugin folders again without touching running plugins.
    fn scan(&mut self) {
        self.problems = self
            .registry
            .scan(&self.store)
            .into_iter()
            .map(|(dir, err)| (dir, format!("{err:#}")))
            .collect();
    }

    fn rescan(&mut self) {
        self.scan();
        let enabled: Vec<String> = self
            .registry
            .installed()
            .iter()
            .filter(|p| p.record.enabled)
            .map(|p| p.manifest.id.clone())
            .collect();
        for id in enabled {
            self.start(&id);
        }
    }

    /// The plugin's stored values, or `None` while the vault is locked.
    fn load_kv(&self, id: &str) -> Option<BTreeMap<String, Vec<u8>>> {
        if !self.store.can_read_sealed() {
            return None;
        }
        let rows = self.store.plugin_kv(id).ok()?;
        Some(
            rows.into_iter()
                .filter_map(|(key, value)| BASE64.decode(value).ok().map(|v| (key, v)))
                .collect(),
        )
    }

    fn start(&mut self, id: &str) {
        self.stop(id);
        let Some(plugin) = self.registry.get(id) else {
            return;
        };
        let ctx = HostCtx {
            plugin_id: id.to_string(),
            granted: plugin.granted(),
            kv: self.load_kv(id),
            log_path: self.registry.log_path(id),
            // The sampler only runs while a plugin allowed to read it does.
            local: plugin
                .granted()
                .contains(&Permission::LocalStats)
                .then(|| SystemSource::shared() as Arc<dyn LocalSource>),
            network: plugin.manifest.network_rules(),
            files_dir: plugin
                .granted()
                .contains(&Permission::Files)
                .then(|| self.plugin_data.join(id)),
            plugin_dir: Some(plugin.dir.clone()),
        };
        let worker = Worker::spawn(
            id.to_string(),
            plugin.manifest.name.clone(),
            plugin.wasm.clone(),
            ctx,
            self.registry.cache_dir(),
        );
        if plugin.granted().contains(&Permission::Sessions) {
            worker.send(Request::Sessions {
                active: self.active_session,
                list: self.sessions.clone(),
            });
        }
        if plugin.dev {
            self.dev_watcher.watch(
                id,
                vec![plugin.wasm.clone(), plugin.dir.join("plugin.toml")],
            );
        }
        for capability in Capability::ALL {
            let saved = self
                .store
                .host_grants(id, capability.as_str())
                .unwrap_or_default();
            self.gate.set_saved(id, capability, saved);
        }
        if let Some(colors) = &self.servers.theme {
            worker.send(Request::Event(theme_changed_event(*colors)));
        }
        self.workers.insert(id.to_string(), worker);
        self.seen.remove(id);
        self.load_themes(id);
    }

    /// Lists the plugin's color schemes when the user let it change the
    /// look; problems go to the plugin's log, since its code isn't running
    /// yet to hear about them.
    fn load_themes(&self, id: &str) {
        let Some(plugin) = self.registry.get(id) else {
            return;
        };
        if plugin.manifest.themes.is_empty() || !plugin.granted().contains(&Permission::Appearance)
        {
            return;
        }
        let log = self.registry.log_path(id);
        let mut schemes = Vec::new();
        for path in &plugin.manifest.themes {
            let read = std::fs::read_to_string(plugin.dir.join(path))
                .map_err(|err| err.to_string())
                .and_then(|text| parse_schemes(&text));
            match read {
                Ok(found) => schemes.extend(found.into_iter().map(|s| {
                    hexa_terminal::Scheme::new(
                        &s.name,
                        s.background,
                        s.foreground,
                        s.cursor,
                        s.ansi,
                    )
                })),
                Err(err) => append_line(&log, &format!("Warn: theme {path}: {err}")),
            }
        }
        for name in hexa_terminal::register_plugin_schemes(id, schemes) {
            append_line(
                &log,
                &format!("Warn: theme {name:?} skipped: another scheme has that name"),
            );
        }
    }

    fn stop(&mut self, id: &str) {
        self.workers.remove(id);
        self.fetching.remove(id);
        hexa_terminal::unregister_plugin_schemes(id);
        self.book.remove_plugin(id);
        self.decor.remove_plugin(id);
        self.ui.remove_plugin(id);
        self.gate.forget_plugin(id);
        self.watchers.forget_plugin(id);
        self.forget_servers(id);
        self.dev_watcher.unwatch(id);
    }

    fn name_of(&self, id: &str) -> String {
        self.registry
            .get(id)
            .map_or_else(|| id.to_string(), |p| p.manifest.name.clone())
    }

    /// Applies what the plugins produced since the last poll.
    fn poll(&mut self, cx: &mut Context<Self>) {
        // Before new requests are read, so every window has had its turn at
        // the ones sent out in an earlier poll.
        self.settle_forwards();
        let mut changed = false;
        let ids: Vec<String> = self.workers.keys().cloned().collect();
        for id in ids {
            let Some(worker) = self.workers.get(&id) else {
                continue;
            };
            let effects = worker.drain();
            let status = worker.status();
            let name = self.name_of(&id);
            for effect in effects {
                changed = true;
                self.book.apply(&id, &name, &effect);
                match effect {
                    Effect::Notify(level, text) => cx.emit(PluginHostEvent::Notify(level, text)),
                    Effect::KvSet(key, value) => {
                        let encoded = value.map(|v| BASE64.encode(v));
                        if let Err(err) = self.store.set_plugin_kv(&id, &key, encoded.as_deref()) {
                            cx.emit(PluginHostEvent::Notify(
                                Level::Error,
                                format!("{name}: {err:#}"),
                            ));
                        }
                    }
                    Effect::Decor(change) => self.decor.apply(&id, change),
                    Effect::Command(_) => {}
                    Effect::Status(..) | Effect::Panel(..) => self.ui.apply(&id, &name, &effect),
                    Effect::Confirm {
                        id: dialog,
                        title,
                        text,
                    } => {
                        cx.emit(PluginHostEvent::Confirm {
                            plugin_id: id.clone(),
                            plugin_name: name.clone(),
                            id: dialog,
                            title,
                            text,
                        });
                    }
                    Effect::Prompt {
                        id: dialog,
                        title,
                        label,
                        default,
                    } => cx.emit(PluginHostEvent::Prompt {
                        plugin_id: id.clone(),
                        plugin_name: name.clone(),
                        id: dialog,
                        title,
                        label,
                        default,
                    }),
                    Effect::Exec {
                        request,
                        session,
                        command,
                        timeout_ms,
                    } => self.request_exec(&id, &name, request, session, &command, timeout_ms, cx),
                    Effect::Watch { request, session } => {
                        self.request_watch(&id, &name, request, session, cx);
                        changed = true;
                    }
                    Effect::Unwatch { session } => {
                        self.watchers.unwatch(&id, session);
                        changed = true;
                    }
                    Effect::SendPassword { request, session } => {
                        if !self.sessions.iter().any(|s| s.id == session) {
                            self.send_event(
                                &id,
                                password_sent_event(request, Err("the session is closed".into())),
                            );
                        } else if self.watchers.is_watching(&id, session) {
                            cx.emit(PluginHostEvent::SendPassword {
                                plugin_id: id.clone(),
                                request,
                                session,
                            });
                        } else {
                            self.send_event(
                                &id,
                                password_sent_event(
                                    request,
                                    Err("the session isn't watched".into()),
                                ),
                            );
                        }
                    }
                    Effect::SyncHosts {
                        request,
                        group,
                        via,
                        entries,
                    } => {
                        self.sync_hosts(&id, &name, request, &group, via, &entries, cx);
                        changed = true;
                    }
                    Effect::SetBackdrop { backdrop, opacity } => {
                        cx.emit(PluginHostEvent::SetBackdrop {
                            plugin_name: name.clone(),
                            backdrop,
                            opacity,
                        });
                    }
                    Effect::SendInput {
                        request,
                        session,
                        text,
                    } => self.request_input(&id, &name, request, session, text, cx),
                    Effect::ListHosts { request } => {
                        let result = self.saved_hosts();
                        self.send_event(&id, hosts_listed_event(request, result));
                    }
                    Effect::Fetch { request, fetch } => self.spawn_fetch(&id, request, fetch),
                    Effect::PickOpen { request, title } => cx.emit(PluginHostEvent::PickOpen {
                        plugin_id: id.clone(),
                        plugin_name: name.clone(),
                        request,
                        title,
                    }),
                    Effect::PickSave {
                        request,
                        name: file,
                        data,
                    } => cx.emit(PluginHostEvent::PickSave {
                        plugin_id: id.clone(),
                        plugin_name: name.clone(),
                        request,
                        name: file,
                        data,
                    }),
                    Effect::RequestPassword {
                        request,
                        host,
                        reason,
                    } => self.request_password(&id, &name, request, host, reason, cx),
                    Effect::Sftp {
                        request,
                        session,
                        op,
                    } => self.request_sftp(&id, &name, request, session, op, cx),
                    Effect::ListForwards { request } => self.list_forwards(&id, request, cx),
                    Effect::SwitchForward { request, rule, on } => {
                        self.request_switch(&id, &name, request, rule, on, cx);
                    }
                    Effect::CreateForward { request, rule } => {
                        self.request_new_forward(&id, &name, request, rule, cx);
                    }
                    Effect::ListSnippets { request } => self.list_snippets(&id, request),
                    Effect::SaveSnippet { request, draft } => {
                        self.save_snippet(&id, &name, request, draft, cx);
                    }
                    Effect::RemoveSnippet {
                        request,
                        id: snippet,
                    } => {
                        self.remove_snippet(&id, request, snippet, cx);
                    }
                }
            }
            if self.seen.get(&id) != Some(&status) {
                changed = true;
                if let Status::Crashed(reason) = &status {
                    self.book.remove_plugin(&id);
                    self.decor.remove_plugin(&id);
                    self.ui.remove_plugin(&id);
                    self.gate.forget_plugin(&id);
                    self.watchers.forget_plugin(&id);
                    self.forget_servers(&id);
                    cx.emit(PluginHostEvent::Notify(
                        Level::Error,
                        hexa_i18n::tf!("{} stopped: {}", "{} berhenti: {}", name, reason),
                    ));
                }
                self.seen.insert(id.clone(), status);
            }
        }
        for (plugin_id, session, text) in self.watchers.take_ready(Instant::now()) {
            self.send_event(&plugin_id, terminal_output_event(session, text));
        }
        for done in self.catalog.poll() {
            changed = true;
            match done {
                CatalogDone::Refreshed => {}
                CatalogDone::Ready { id, path } => {
                    cx.emit(PluginHostEvent::PackageReady { id, path });
                }
                CatalogDone::Failed { id, error } => cx.emit(PluginHostEvent::Notify(
                    Level::Error,
                    hexa_i18n::tf!("{}: {}", "{}: {}", id, error),
                )),
            }
        }
        for (plugin_id, request, session, text) in std::mem::take(&mut self.allowed_input) {
            self.start_input(&plugin_id, request, session, text, cx);
        }
        self.finish_server_work(cx);
        let fetched: Vec<FetchResult> = self.fetch_done.1.try_iter().collect();
        for (plugin_id, request, result) in fetched {
            if let Some(n) = self.fetching.get_mut(&plugin_id) {
                *n = n.saturating_sub(1);
            }
            self.send_event(&plugin_id, http_done_event(request, result));
        }
        let probed: Vec<ProbeResult> = self.probe_done.1.try_iter().collect();
        for (key, result) in probed {
            match result {
                Ok(probe) => {
                    let fingerprint = probe.fingerprint.clone();
                    self.server_asking.insert(key.clone(), probe);
                    cx.emit(PluginHostEvent::ApproveServer {
                        plugin_name: self.name_of(&key.0),
                        plugin_id: key.0,
                        origin: key.1,
                        fingerprint,
                    });
                }
                Err(why) => self.fail_waiting(&key, &why),
            }
        }
        let finished: Vec<ExecResult> = self.exec_done.1.try_iter().collect();
        for (plugin_id, request, result) in finished {
            self.send_event(&plugin_id, exec_done_event(request, result));
            if let Some(next) = self.gate.finished(&plugin_id) {
                self.spawn_exec(next);
            }
        }
        if self.last_dev_check.elapsed() >= DEV_CHECK {
            self.last_dev_check = Instant::now();
            let rebuilt = self
                .dev_watcher
                .changed(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok());
            if !rebuilt.is_empty() {
                changed = true;
                self.reload_dev(&rebuilt, cx);
            }
        }
        if self.ui.take_ready_panels(Instant::now()) > 0 {
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments, reason = "one effect's fields")]
    fn request_exec(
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

    fn spawn_exec(&self, pending: ExecPending) {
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
    fn request_input(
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
    fn start_input(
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

    /// Every saved host without credentials, for `hosts.list`.
    fn saved_hosts(&self) -> Result<Vec<SavedHostInfo>, String> {
        if !self.store.can_read_sealed() {
            return Err("the vault is locked".into());
        }
        let groups: HashMap<i64, String> = self
            .store
            .groups()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|g| (g.id, g.name))
            .collect();
        let hosts = self.store.hosts().map_err(|e| e.to_string())?;
        Ok(hosts
            .into_iter()
            .map(|h| SavedHostInfo {
                id: h.id as u64,
                label: h.label,
                address: h.address,
                port: h.port,
                username: h.username,
                group: h.group_id.and_then(|g| groups.get(&g).cloned()),
                tags: h.tags,
            })
            .collect())
    }

    /// Replaces how `http.fetch` runs, for tests.
    pub fn set_fetcher(&mut self, fetcher: Fetcher) {
        self.fetcher = fetcher;
    }

    fn spawn_fetch(&mut self, plugin_id: &str, request: u32, mut fetch: Fetch) {
        let in_flight = self.fetching.entry(plugin_id.to_string()).or_default();
        if *in_flight >= HTTP_IN_FLIGHT {
            self.send_event(
                plugin_id,
                http_done_event(
                    request,
                    Err(format!("at most {HTTP_IN_FLIGHT} requests at a time")),
                ),
            );
            return;
        }
        // Counted from here, waiting for the user included, until it ends.
        *in_flight += 1;
        let Some(origin) = fetch.origin.clone() else {
            return self.run_fetch(plugin_id, request, fetch);
        };
        let key = (plugin_id.to_string(), origin.clone());
        if self.server_denied.contains(&key) {
            return self.fetch_failed(plugin_id, request, &denied(&origin));
        }
        // The grants are sealed: with the vault locked, no server is known.
        if !self.store.can_read_sealed() {
            return self.fetch_failed(plugin_id, request, "the vault is locked");
        }
        let pinned = self
            .store
            .net_grants(plugin_id)
            .unwrap_or_default()
            .into_iter()
            .find(|g| g.origin == origin);
        if let Some(grant) = pinned {
            fetch.pin = Some(grant.pin);
            return self.run_fetch(plugin_id, request, fetch);
        }
        let waiting = self.server_waiting.entry(key.clone()).or_default();
        waiting.push((request, fetch));
        if waiting.len() > 1 {
            // Its certificate is already being read, or the user asked.
            return;
        }
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("http: reading the certificate of {origin}"),
        );
        let prober = self.prober.clone();
        let done = self.probe_done.0.clone();
        std::thread::spawn(move || {
            let result = prober(&key.1);
            let _ = done.send((key, result));
        });
    }

    /// Runs an allowed request on its own thread.
    fn run_fetch(&self, plugin_id: &str, request: u32, fetch: Fetch) {
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("http: {} {}", fetch.method, fetch.url),
        );
        let fetcher = self.fetcher.clone();
        let done = self.fetch_done.0.clone();
        let plugin_id = plugin_id.to_string();
        std::thread::spawn(move || {
            let result = fetcher(&fetch);
            let _ = done.send((plugin_id, request, result));
        });
    }

    /// Ends a counted request that never ran.
    fn fetch_failed(&mut self, plugin_id: &str, request: u32, why: &str) {
        if let Some(n) = self.fetching.get_mut(plugin_id) {
            *n = n.saturating_sub(1);
        }
        self.send_event(plugin_id, http_done_event(request, Err(why.to_string())));
    }

    fn fail_waiting(&mut self, key: &ServerKey, why: &str) {
        for (request, _) in self.server_waiting.remove(key).unwrap_or_default() {
            self.fetch_failed(&key.0, request, why);
        }
    }

    /// The user's answer for a server a plugin asked to reach: allowing
    /// pins its key and runs the waiting requests; denying fails them and
    /// later ones until the plugin restarts.
    pub fn answer_server(&mut self, plugin_id: &str, origin: &str, allow: bool) {
        let key = (plugin_id.to_string(), origin.to_string());
        let Some(probe) = self.server_asking.remove(&key) else {
            return;
        };
        if !allow {
            self.server_denied.insert(key.clone());
            append_line(
                &self.registry.log_path(plugin_id),
                &format!("http: the user denied {origin}"),
            );
            return self.fail_waiting(&key, &denied(origin));
        }
        if let Err(err) = self.store.grant_net(plugin_id, origin, &probe.pin) {
            return self.fail_waiting(&key, &format!("couldn't save the server: {err:#}"));
        }
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("http: the user allowed {origin} ({})", probe.fingerprint),
        );
        for (request, mut fetch) in self.server_waiting.remove(&key).unwrap_or_default() {
            fetch.pin = Some(probe.pin.clone());
            self.run_fetch(plugin_id, request, fetch);
        }
    }

    /// Servers the user allowed the plugin to reach, for the Plugins page.
    pub fn server_grants(&self, plugin_id: &str) -> Vec<NetGrant> {
        self.store.net_grants(plugin_id).unwrap_or_default()
    }

    pub fn revoke_server(&mut self, plugin_id: &str, grant: i64, cx: &mut Context<Self>) {
        if let Err(err) = self.store.revoke_net(plugin_id, grant) {
            cx.emit(PluginHostEvent::Notify(Level::Error, format!("{err:#}")));
        }
        cx.notify();
    }

    /// Drops what the plugin was waiting for or was refused, when it stops.
    fn forget_servers(&mut self, plugin_id: &str) {
        self.server_waiting.retain(|(p, _), _| p != plugin_id);
        self.server_asking.retain(|(p, _), _| p != plugin_id);
        self.server_denied.retain(|(p, _)| p != plugin_id);
        self.servers.forget_plugin(plugin_id);
    }

    /// Replaces how certificates are read; tests use a fake.
    pub fn set_prober(&mut self, prober: Prober) {
        self.prober = prober;
    }

    #[allow(clippy::too_many_arguments, reason = "one effect's fields")]
    fn request_password(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        host: u64,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        let found = i64::try_from(host)
            .ok()
            .and_then(|id| self.store.host(id).ok().flatten());
        let Some(saved) = found else {
            self.send_event(
                plugin_id,
                credential_event(request, Err(format!("no saved host {host}"))),
            );
            return;
        };
        cx.emit(PluginHostEvent::RequestPassword {
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            request,
            host_id: saved.id,
            host_label: saved.label,
            reason,
        });
    }

    /// The user's answer to a password request: the login name and
    /// password, or why not.
    pub fn answer_credential(
        &self,
        plugin_id: &str,
        request: u32,
        result: Result<(String, &str), String>,
    ) {
        self.send_event(plugin_id, credential_event(request, result));
    }

    /// The file the user opened for a plugin, or why not. Files over
    /// [`FILE_MAX`] are refused here.
    pub fn answer_pick_open(
        &self,
        plugin_id: &str,
        request: u32,
        result: Result<(String, Vec<u8>), String>,
    ) {
        let result = result.and_then(|(name, data)| {
            if data.len() > FILE_MAX {
                Err("the file is over 8 MB".to_string())
            } else {
                Ok((name, data))
            }
        });
        self.send_event(plugin_id, file_picked_event(request, result));
    }

    /// Where the user saved a plugin's file (its name only), or why not.
    pub fn answer_pick_save(&self, plugin_id: &str, request: u32, result: Result<String, String>) {
        self.send_event(plugin_id, file_saved_event(request, result));
    }

    fn request_watch(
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
    fn start_watch(&mut self, plugin_id: &str, request: u32, session: u64) {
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

    /// Runs a plugin's `hosts.sync` on the store. New hosts connect
    /// through the saved host of session `via`, none for a quick
    /// connection. Done here rather than in a window, so the plugin gets
    /// its answer even while no window is active.
    #[allow(clippy::too_many_arguments, reason = "one effect's fields")]
    fn sync_hosts(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        group: &str,
        via: Option<u64>,
        entries: &[HostEntry],
        cx: &mut Context<Self>,
    ) {
        let jump_host = via
            .and_then(|session| self.sessions.iter().find(|s| s.id == session))
            .and_then(|session| session.host_id);
        let hosts: Vec<SyncedHost> = entries
            .iter()
            .map(|e| SyncedHost {
                key: e.key.clone(),
                label: e.label.clone(),
                address: e.address.clone(),
                port: e.port,
                username: e.username.clone(),
                tags: e.tags.clone(),
            })
            .collect();
        let result = self
            .store
            .sync_plugin_hosts(plugin_id, group, jump_host, &hosts)
            .map(|counts| SyncSummary {
                added: counts.added,
                updated: counts.updated,
                removed: counts.removed,
            })
            .map_err(|err| format!("{err:#}"));
        if let Ok(summary) = &result {
            cx.emit(PluginHostEvent::HostsSynced {
                plugin_name: plugin_name.to_string(),
                summary: *summary,
            });
        }
        self.send_event(plugin_id, synced_event(request, result));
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
            self.gate.forget_once(plugin_id, capability, session.id);
        }
        Ok(())
    }

    /// Status items and panels the plugins show.
    pub fn ui(&self) -> &UiState {
        &self.ui
    }

    fn send_event(&self, plugin_id: &str, event: Event) {
        if let Some(worker) = self.workers.get(plugin_id) {
            worker.send(Request::Event(event));
        }
    }

    pub fn answer_confirm(&self, plugin_id: &str, id: u32, yes: bool) {
        self.send_event(plugin_id, Event::Confirmed((id, yes)));
    }

    /// `None` when the prompt was cancelled.
    pub fn answer_prompt(&self, plugin_id: &str, id: u32, value: Option<String>) {
        self.send_event(plugin_id, Event::Prompted((id, value)));
    }

    pub fn click(&self, plugin_id: &str, widget_id: &str) {
        self.send_event(plugin_id, Event::Click(widget_id.to_string()));
    }

    pub fn input_changed(&self, plugin_id: &str, widget_id: &str, value: &str) {
        self.send_event(
            plugin_id,
            Event::InputChanged((widget_id.to_string(), value.to_string())),
        );
    }

    pub fn toggled(&self, plugin_id: &str, widget_id: &str, on: bool) {
        self.send_event(plugin_id, Event::Toggled((widget_id.to_string(), on)));
    }

    pub fn status_clicked(&self, plugin_id: &str, slot: u8) {
        self.send_event(plugin_id, Event::StatusClicked(slot));
    }

    pub fn commands(&self) -> Vec<PluginCommand> {
        self.book.list()
    }

    pub fn run_command(&self, plugin_id: &str, id: &str) {
        if let Some(worker) = self.workers.get(plugin_id) {
            worker.send(Request::RunCommand(id.to_string()));
        }
    }

    /// The vault opened: hand each plugin its stored values, once.
    pub fn vault_unlocked(&mut self) {
        if self.kv_sent || !self.store.can_read_sealed() {
            return;
        }
        self.kv_sent = true;
        let ids: Vec<String> = self.workers.keys().cloned().collect();
        for id in ids {
            let kv = self.load_kv(&id).unwrap_or_default();
            if let Some(worker) = self.workers.get(&id) {
                worker.send(Request::KvUnlocked(kv));
            }
        }
    }

    /// Starts a plugin again, after a crash.
    pub fn restart(&mut self, id: &str, cx: &mut Context<Self>) {
        self.start(id);
        cx.notify();
    }

    pub fn installed(&self) -> &[Installed] {
        self.registry.installed()
    }

    /// Folders that couldn't be read as plugins, with the reason.
    pub fn problems(&self) -> &[(PathBuf, String)] {
        &self.problems
    }

    /// `None` for a disabled plugin.
    pub fn status(&self, id: &str) -> Option<Status> {
        self.workers.get(id).map(Worker::status)
    }

    pub fn stats(&self, id: &str) -> Option<Stats> {
        self.workers.get(id).map(Worker::stats)
    }

    pub fn prepare_install(&self, source: &Path) -> Result<Pending> {
        self.registry.prepare_install(source)
    }

    /// Installs an approved plugin and starts it.
    pub fn commit_install(
        &mut self,
        pending: Pending,
        approved: BTreeSet<Permission>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let id = pending.manifest.id.clone();
        self.stop(&id);
        self.registry
            .commit_install(pending, approved, &self.store)?;
        self.start(&id);
        cx.notify();
        Ok(())
    }

    /// Removes an installed plugin, or unloads a development one (an
    /// installed plugin it shadowed comes back).
    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        let dev = self.registry.get(id).is_some_and(|p| p.dev);
        self.stop(id);
        self.registry.remove(id, &self.store)?;
        if !dev {
            // Its private folder goes with it; a dev unload keeps it for the
            // installed copy.
            let folder = self.plugin_data.join(id);
            if folder.exists() {
                std::fs::remove_dir_all(&folder)?;
            }
        }
        if dev {
            self.scan();
            if self.registry.get(id).is_some_and(|p| p.record.enabled) {
                self.start(id);
            }
        }
        cx.notify();
        Ok(())
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) -> Result<()> {
        self.registry.set_enabled(id, enabled, &self.store)?;
        if enabled {
            self.start(id);
        } else {
            self.stop(id);
        }
        cx.notify();
        Ok(())
    }

    /// Development plugins were built again: restart them. One that now
    /// asks for more permissions stays off until it is turned on again,
    /// which asks the user.
    fn reload_dev(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.scan();
        for id in ids {
            let name = self.name_of(id);
            if self.registry.ungranted(id).is_empty() {
                self.start(id);
                cx.emit(PluginHostEvent::Notify(
                    Level::Info,
                    hexa_i18n::tf!("{} reloaded", "{} dimuat ulang", name),
                ));
                continue;
            }
            self.stop(id);
            let _ = self.registry.set_enabled(id, false, &self.store);
            cx.emit(PluginHostEvent::Notify(
                Level::Warning,
                hexa_i18n::tf!(
                    "{} asks for new permissions: turn it on again on the Plugins page",
                    "{} meminta izin baru: nyalakan lagi di halaman Plugins",
                    name
                ),
            ));
        }
    }

    /// Loads a plugin from its source folder (development mode) and
    /// returns its id. It doesn't start: turning it on asks for its
    /// permissions first.
    pub fn load_dev(&mut self, folder: &Path, cx: &mut Context<Self>) -> Result<String> {
        let id = self.registry.add_dev(folder, &self.store)?;
        self.stop(&id);
        self.scan();
        let _ = self.registry.set_enabled(&id, false, &self.store);
        cx.notify();
        Ok(id)
    }

    /// The plugin's recent calls, oldest first.
    pub fn trace(&self, id: &str) -> Vec<TraceEntry> {
        self.workers.get(id).map(Worker::trace).unwrap_or_default()
    }

    /// The last `lines` lines of the plugin's log.
    pub fn log_tail(&self, id: &str, lines: usize) -> Vec<String> {
        let text = std::fs::read_to_string(self.registry.log_path(id)).unwrap_or_default();
        let all: Vec<&str> = text.lines().collect();
        all[all.len().saturating_sub(lines)..]
            .iter()
            .map(|l| l.to_string())
            .collect()
    }

    /// Permissions the plugin asks for that the user hasn't approved.
    pub fn ungranted(&self, id: &str) -> BTreeSet<Permission> {
        self.registry.ungranted(id)
    }

    /// Records approved permissions; a running plugin restarts with them.
    pub fn grant(
        &mut self,
        id: &str,
        approved: BTreeSet<Permission>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.registry.grant(id, approved, &self.store)?;
        if self.workers.contains_key(id) {
            self.start(id);
        }
        cx.notify();
        Ok(())
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.registry.plugins_dir()
    }

    /// The catalog: its index, whether it is loading, and downloads.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Fetches the catalog's index again.
    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.catalog.refresh();
        cx.notify();
    }

    /// Fetches the index if it is over an hour old (the page opened).
    pub fn refresh_catalog_if_stale(&mut self, cx: &mut Context<Self>) {
        self.catalog.refresh_if_stale();
        cx.notify();
    }

    /// Downloads `id` from the catalog; [`PluginHostEvent::PackageReady`]
    /// follows.
    pub fn download_from_catalog(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        self.catalog.download(id).map_err(anyhow::Error::msg)?;
        cx.notify();
        Ok(())
    }

    /// Uses another index URL, key and downloader, for tests.
    pub fn set_catalog_source(&mut self, url: &str, key: &str, downloader: Downloader) {
        self.catalog.set_downloader(downloader);
        self.catalog.set_source(url, key);
    }

    /// Whether the catalog vouches for this pending install: same id,
    /// version and `plugin.wasm`.
    pub fn catalog_vouches(&self, pending: &Pending) -> bool {
        self.catalog.index().is_some_and(|index| {
            index.vouches_for(
                &pending.manifest.id,
                &pending.manifest.version,
                &pending.wasm_hash,
            )
        })
    }

    /// Whether the installed plugin `id` is the build the catalog lists.
    pub fn verified(&self, id: &str) -> bool {
        let Some(plugin) = self.registry.get(id) else {
            return false;
        };
        self.catalog.index().is_some_and(|index| {
            index.vouches_for(id, &plugin.manifest.version, &plugin.record.wasm_hash)
        })
    }

    /// The catalog's newer release of installed plugin `id`, if any.
    pub fn update_for(&self, id: &str) -> Option<CatalogEntry> {
        let plugin = self.registry.get(id)?;
        let entry = self.catalog.index()?.entry(id)?;
        (newer(&entry.version, &plugin.manifest.version)
            && SUPPORTED_APIS.contains(&entry.api.as_str()))
        .then(|| entry.clone())
    }

    /// The plugin's own folder, where its panel images are.
    pub fn plugin_dir(&self, id: &str) -> Option<PathBuf> {
        self.registry.get(id).map(|p| p.dir.clone())
    }

    pub fn log_path(&self, id: &str) -> PathBuf {
        self.registry.log_path(id)
    }

    /// Turns decorations on or off (the Animations setting).
    pub fn set_animations(&mut self, on: bool, cx: &mut Context<Self>) {
        self.animations = on;
        cx.notify();
    }

    /// Whether the decoration layer has anything to draw.
    pub fn decorating(&self) -> bool {
        self.animations && self.decor.is_active()
    }

    pub fn decor(&self) -> &DecorState {
        &self.decor
    }

    /// Moves decorations on and, given a `tick`, asks the plugins with
    /// decorations what to do next.
    pub fn advance_decor(&mut self, dt: Duration, size: (f32, f32), tick: Option<WorldState>) {
        self.decor.advance(dt, size);
        let Some(world) = tick else {
            return;
        };
        for id in self.decor.active_plugins() {
            if let Some(worker) = self.workers.get(&id) {
                worker.send(Request::Tick(world, self.decor.positions(&id)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexa_plugin_runtime::CommandSpec;

    fn register(id: &str, title: &str) -> Effect {
        Effect::Command(CommandSpec {
            id: id.into(),
            title: title.into(),
            keywords: vec!["k".into()],
            shortcut: None,
        })
    }

    // `gpui_kit::*` brings GPUI's own `test` attribute; use the built-in one.
    #[core::prelude::v1::test]
    fn book_collects_registered_commands() {
        let mut book = CommandBook::default();
        book.apply("a", "A", &register("a.one", "One"));
        book.apply("b", "B", &register("b.one", "One"));
        let list = book.list();
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0],
            PluginCommand {
                plugin_id: "a".into(),
                plugin_name: "A".into(),
                id: "a.one".into(),
                title: "One".into(),
                keywords: vec!["k".into()],
                shortcut: None,
            }
        );
    }

    #[core::prelude::v1::test]
    fn reregistering_same_id_replaces() {
        let mut book = CommandBook::default();
        book.apply("a", "A", &register("a.one", "One"));
        book.apply("a", "A", &register("a.one", "Uno"));
        let list = book.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Uno");
    }

    #[core::prelude::v1::test]
    fn removing_plugin_drops_its_commands() {
        let mut book = CommandBook::default();
        book.apply("a", "A", &register("a.one", "One"));
        book.apply("b", "B", &register("b.one", "One"));
        book.remove_plugin("a");
        let list = book.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].plugin_id, "b");
    }
}
