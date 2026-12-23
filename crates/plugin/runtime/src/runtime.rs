//! The sandbox: one wasmtime store per plugin, with time and memory
//! limits, minimal WASI, and host functions that check permissions and
//! record what the plugin asked for as [`Effect`]s.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result};
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Store, Trap, UpdateDeadline};
use wasmtime_wasi::cli::OutputFile;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::log::append_line;
use crate::{NetworkRules, Permission};

/// The plugin world, generated from the WIT of the API version Hexa runs.
pub(crate) mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/v0.7",
        world: "plugin",
        additional_derives: [PartialEq],
    });
}

mod host;

pub use bindings::WorldState;
pub use bindings::hexa::plugin::events::Event;
pub use bindings::hexa::plugin::theme::Colors as ThemeColors;
pub use bindings::hexa::plugin::types::{Level, Particles, Sprite};

use crate::{
    ForwardInfo, LocalSource, NewForward, Panel, RemoteOutput, SessionInfo, SftpKind, SftpOp,
    SftpReply, SnippetDraft, SnippetInfo, StatusItem, Timers, Trace, TraceEntry, TraceKind,
};

/// Time a call may run before it is stopped.
pub const INIT_BUDGET: Duration = Duration::from_secs(1);
pub const COMMAND_BUDGET: Duration = Duration::from_millis(200);
pub const TICK_BUDGET: Duration = Duration::from_millis(5);
/// Linear memory a plugin may hold.
pub const MEMORY_LIMIT: usize = 64 << 20;
/// Total bytes of keys and values a plugin may keep in storage.
pub const KV_LIMIT: usize = 1 << 20;

/// The shared wasmtime engine, created when the first plugin loads.
pub struct Engine {
    inner: wasmtime::Engine,
}

impl Engine {
    /// The engine, started on first use along with the thread that
    /// advances its epoch every millisecond (the clock behind time limits).
    pub fn shared() -> Result<&'static Engine> {
        static ENGINE: OnceLock<std::result::Result<Engine, String>> = OnceLock::new();
        ENGINE
            .get_or_init(|| {
                let mut config = wasmtime::Config::new();
                config.epoch_interruption(true);
                let inner = wasmtime::Engine::new(&config).map_err(|e| e.to_string())?;
                let ticker = inner.weak();
                std::thread::Builder::new()
                    .name("plugin-epoch".into())
                    .spawn(move || {
                        while let Some(engine) = ticker.upgrade() {
                            engine.increment_epoch();
                            drop(engine);
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    })
                    .map_err(|e| e.to_string())?;
                Ok(Engine { inner })
            })
            .as_ref()
            .map_err(|e| anyhow::anyhow!("starting the plugin engine: {e}"))
    }
}

/// What a plugin is allowed and given when it starts.
pub struct HostCtx {
    pub plugin_id: String,
    pub granted: BTreeSet<Permission>,
    /// The plugin's stored values; `None` while the vault is locked.
    pub kv: Option<BTreeMap<String, Vec<u8>>>,
    /// Where `host.log` lines and the plugin's stdout/stderr go.
    pub log_path: PathBuf,
    /// Where `local.stats()` reads from; `None` makes it fail.
    pub local: Option<Arc<dyn LocalSource>>,
    /// The manifest's `network` list and `network-ask`.
    pub network: NetworkRules,
    /// The plugin's private folder for `files`; `None` makes those calls
    /// fail.
    pub files_dir: Option<PathBuf>,
    /// The plugin's own folder, where panel images come from; `None`
    /// refuses image widgets.
    pub plugin_dir: Option<PathBuf>,
}

/// An `http.fetch` request, checked: an allowed https URL, a known method,
/// a body within [`crate::HTTP_BODY_MAX`].
#[derive(Clone, Debug, PartialEq)]
pub struct Fetch {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// `host:port` when the server isn't on the manifest's list and the
    /// user has to approve it (`network-ask`).
    pub origin: Option<String>,
    /// The public key the server must have, as curl's `sha256//` pin; set
    /// by Hexa for a server the user approved.
    pub pin: Option<String>,
}

/// What an `http.fetch` got back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FetchResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A saved host as `hosts.list` gives it: no credentials.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedHostInfo {
    pub id: u64,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
    pub group: Option<String>,
    pub tags: Vec<String>,
}

/// Most entries one `hosts.sync` may carry.
pub const MAX_SYNC_ENTRIES: usize = 2000;

/// A host a plugin lists in `hosts.sync`, after its fields were cut to the
/// host form's limits.
#[derive(Clone, Debug, PartialEq)]
pub struct HostEntry {
    /// Stable within the group; matches entries between syncs.
    pub key: String,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
    pub tags: Vec<String>,
}

/// What a `hosts.sync` changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
}

/// A palette command a plugin registered.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSpec {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    /// The suggested shortcut, checked by [`crate::plugin_shortcut`].
    pub shortcut: Option<String>,
}

/// A decorations call, applied by the UI's decoration layer.
#[derive(Clone, Debug, PartialEq)]
pub enum DecorChange {
    StartParticles(Particles),
    Spawn {
        id: u32,
        sprite: Sprite,
        x: f32,
        y: f32,
    },
    Play {
        id: u32,
        frames: Vec<u32>,
        fps: u32,
    },
    MoveTo {
        id: u32,
        x: f32,
        y: f32,
        speed: f32,
    },
    Remove(u32),
    Clear,
}

/// Something a plugin asked the host to do, collected during a call.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Notify(Level, String),
    Command(CommandSpec),
    /// Store (or with `None`, remove) a value; the UI persists it.
    KvSet(String, Option<Vec<u8>>),
    Decor(DecorChange),
    /// Set (or with `None`, remove) the status item in a slot (0 to 2).
    Status(u8, Option<StatusItem>),
    /// Set (or with `None`, remove) the plugin's panel with this id.
    Panel(String, Option<Panel>),
    /// Ask yes or no; answered with `Event::Confirmed(id, …)`.
    Confirm {
        id: u32,
        title: String,
        text: String,
    },
    /// Ask for a line of text; answered with `Event::Prompted(id, …)`.
    Prompt {
        id: u32,
        title: String,
        label: String,
        default: String,
    },
    /// Run a command on an SSH session; answered with `Event::ExecDone`
    /// (see [`exec_done_event`]).
    Exec {
        request: u32,
        session: u64,
        command: String,
        timeout_ms: u32,
    },
    /// Start sending a session's output; answered with `watch-done` (see
    /// [`watch_done_event`]) once the user approved the host.
    Watch {
        request: u32,
        session: u64,
    },
    Unwatch {
        session: u64,
    },
    /// Type the session's login password if a prompt is showing; answered
    /// with `password-sent`. Names the session only: the plugin never holds
    /// the password.
    SendPassword {
        request: u32,
        session: u64,
    },
    /// Make the plugin's group `group` hold exactly `entries`; answered
    /// with `synced`.
    SyncHosts {
        request: u32,
        group: String,
        via: Option<u64>,
        entries: Vec<HostEntry>,
    },
    /// Set every window's backdrop, saved as the user's setting. `opacity`
    /// is already checked and raised to [`crate::MIN_OPACITY`].
    SetBackdrop {
        backdrop: crate::Backdrop,
        opacity: f32,
    },
    /// Type `text` into a session once the host is approved; answered with
    /// `input-sent`.
    SendInput {
        request: u32,
        session: u64,
        text: String,
    },
    /// List saved hosts; answered with `hosts-listed`.
    ListHosts {
        request: u32,
    },
    /// Send an HTTP request; answered with `http-done`.
    Fetch {
        request: u32,
        fetch: Fetch,
    },
    /// Show the open dialog; answered with `file-picked`.
    PickOpen {
        request: u32,
        title: String,
    },
    /// Show the save dialog for `data`; answered with `file-saved`.
    PickSave {
        request: u32,
        name: String,
        data: Vec<u8>,
    },
    /// Ask the user for a saved host's password; answered with
    /// `credential`.
    RequestPassword {
        request: u32,
        host: u64,
        reason: String,
    },
    /// Work on files of the session's server once the host is approved;
    /// answered with [`sftp_event`].
    Sftp {
        request: u32,
        session: u64,
        op: SftpOp,
    },
    /// List the forwarding rules; answered with `forwards-listed`.
    ListForwards {
        request: u32,
    },
    /// Start or stop a saved rule once its host is approved; answered with
    /// `forward-done`.
    SwitchForward {
        request: u32,
        rule: u64,
        on: bool,
    },
    /// Save a rule if the user confirms it; answered with
    /// `forward-created`.
    CreateForward {
        request: u32,
        rule: NewForward,
    },
    /// List snippets; answered with `snippets-listed`.
    ListSnippets {
        request: u32,
    },
    /// Answered with `snippet-saved`.
    SaveSnippet {
        request: u32,
        draft: SnippetDraft,
    },
    /// Answered with `snippet-removed`.
    RemoveSnippet {
        request: u32,
        id: u64,
    },
}

/// `session-activated`: the active session changed (`None`: none is).
pub fn session_activated_event(session: Option<&SessionInfo>) -> Event {
    Event::SessionActivated(session.map(host::session))
}

pub fn session_opened_event(session: &SessionInfo) -> Event {
    Event::SessionOpened(host::session(session))
}

fn plugin_error(result: &Result<(), String>) -> Option<String> {
    result.as_ref().err().cloned()
}

fn event_name(event: &Event) -> &'static str {
    match event {
        Event::Timer(_) => "timer",
        Event::SessionActivated(_) => "session-activated",
        Event::SessionOpened(_) => "session-opened",
        Event::SessionClosed(_) => "session-closed",
        Event::ExecDone(_) => "exec-done",
        Event::Click(_) => "click",
        Event::InputChanged(_) => "input-changed",
        Event::Toggled(_) => "toggled",
        Event::StatusClicked(_) => "status-clicked",
        Event::Confirmed(_) => "confirmed",
        Event::Prompted(_) => "prompted",
        Event::WatchDone(_) => "watch-done",
        Event::TerminalOutput(_) => "terminal-output",
        Event::PasswordSent(_) => "password-sent",
        Event::Synced(_) => "synced",
        Event::InputSent(_) => "input-sent",
        Event::HostsListed(_) => "hosts-listed",
        Event::HttpDone(_) => "http-done",
        Event::FilePicked(_) => "file-picked",
        Event::FileSaved(_) => "file-saved",
        Event::Credential(_) => "credential",
        Event::SessionFailed(_) => "session-failed",
        Event::HostSelected(_) => "host-selected",
        Event::ThemeChanged(_) => "theme-changed",
        Event::SftpListed(_) => "sftp-listed",
        Event::SftpStatDone(_) => "sftp-stat-done",
        Event::SftpReadDone(_) => "sftp-read-done",
        Event::SftpDone(_) => "sftp-done",
        Event::ForwardsListed(_) => "forwards-listed",
        Event::ForwardDone(_) => "forward-done",
        Event::ForwardCreated(_) => "forward-created",
        Event::SnippetsListed(_) => "snippets-listed",
        Event::SnippetSaved(_) => "snippet-saved",
        Event::SnippetRemoved(_) => "snippet-removed",
    }
}

fn push_trace(
    trace: &Mutex<Trace>,
    kind: TraceKind,
    name: &str,
    detail: String,
    result: Result<(), String>,
    micros: u64,
) {
    trace
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(TraceEntry {
            at: SystemTime::now(),
            kind,
            name: name.to_string(),
            detail,
            result,
            micros,
        });
}

/// The event that tells a plugin how its `remote.exec` request ended.
pub fn exec_done_event(request: u32, result: Result<RemoteOutput, String>) -> Event {
    use bindings::hexa::plugin::remote::Output;
    Event::ExecDone((
        request,
        result.map(|o| Output {
            exit_code: o.exit_code,
            stdout: o.stdout,
            stderr: o.stderr,
        }),
    ))
}

/// The answer to `terminal.watch`.
pub fn watch_done_event(request: u32, result: Result<(), String>) -> Event {
    Event::WatchDone((request, result))
}

/// A batch of a watched session's output.
pub fn terminal_output_event(session: u64, text: String) -> Event {
    Event::TerminalOutput((session, text))
}

/// The answer to `terminal.send-password`.
pub fn password_sent_event(request: u32, result: Result<(), String>) -> Event {
    Event::PasswordSent((request, result))
}

/// The answer to `terminal.send-input`.
pub fn input_sent_event(request: u32, result: Result<(), String>) -> Event {
    Event::InputSent((request, result))
}

/// The answer to `hosts.list`.
pub fn hosts_listed_event(request: u32, result: Result<Vec<SavedHostInfo>, String>) -> Event {
    use bindings::hexa::plugin::hosts::SavedHost;
    let result = result.map(|hosts| {
        hosts
            .into_iter()
            .map(|h| SavedHost {
                id: h.id,
                label: h.label,
                address: h.address,
                port: h.port,
                username: h.username,
                group: h.group,
                tags: h.tags,
            })
            .collect()
    });
    Event::HostsListed((request, result))
}

/// The answer to `http.fetch`.
pub fn http_done_event(request: u32, result: Result<FetchResponse, String>) -> Event {
    use bindings::hexa::plugin::http::Response;
    let result = result.map(|r| Response {
        status: r.status,
        headers: r.headers,
        body: r.body,
    });
    Event::HttpDone((request, result))
}

/// The answer to `files.pick-open`: the file's name and bytes.
pub fn file_picked_event(request: u32, result: Result<(String, Vec<u8>), String>) -> Event {
    use bindings::hexa::plugin::files::Picked;
    Event::FilePicked((request, result.map(|(name, data)| Picked { name, data })))
}

/// The answer to `files.pick-save`: the chosen file's name.
pub fn file_saved_event(request: u32, result: Result<String, String>) -> Event {
    Event::FileSaved((request, result))
}

/// The answer to `secrets.request-password`. The password is copied into
/// the plugin; the caller's copy should be zeroized.
pub fn credential_event(request: u32, result: Result<(String, &str), String>) -> Event {
    use bindings::hexa::plugin::secrets::Credential;
    let result = result.map(|(username, password)| Credential {
        username,
        password: password.to_string(),
    });
    Event::Credential((request, result))
}

/// The answer to `hosts.sync`.
pub fn synced_event(request: u32, result: Result<SyncSummary, String>) -> Event {
    use bindings::hexa::plugin::hosts::Summary;
    Event::Synced((
        request,
        result.map(|s| Summary {
            added: s.added,
            updated: s.updated,
            removed: s.removed,
        }),
    ))
}

/// A session couldn't connect or lost its connection.
pub fn session_failed_event(session: u64, reason: String) -> Event {
    Event::SessionFailed((session, reason))
}

pub fn theme_changed_event(colors: ThemeColors) -> Event {
    Event::ThemeChanged(colors)
}

/// The answer to an `sftp` call of this `kind`.
pub fn sftp_event(request: u32, kind: SftpKind, result: Result<SftpReply, String>) -> Event {
    // An answer of the wrong shape would be a bug in the host; the plugin
    // still gets one.
    let odd = || "Hexa gave an unexpected answer".to_string();
    match kind {
        SftpKind::List => Event::SftpListed((
            request,
            result.and_then(|reply| match reply {
                SftpReply::Entries(entries) => {
                    Ok(entries.into_iter().map(host::sftp_entry).collect())
                }
                _ => Err(odd()),
            }),
        )),
        SftpKind::Stat => Event::SftpStatDone((
            request,
            result.and_then(|reply| match reply {
                SftpReply::Entry(entry) => Ok(host::sftp_entry(entry)),
                _ => Err(odd()),
            }),
        )),
        SftpKind::Read => Event::SftpReadDone((
            request,
            result.and_then(|reply| match reply {
                SftpReply::Data(data) => Ok(data),
                _ => Err(odd()),
            }),
        )),
        SftpKind::Change => Event::SftpDone((request, result.map(|_| ()))),
    }
}

/// The answer to `forwards.list`.
pub fn forwards_listed_event(request: u32, result: Result<Vec<ForwardInfo>, String>) -> Event {
    let result = result.map(|rules| rules.into_iter().map(host::forward_rule).collect());
    Event::ForwardsListed((request, result))
}

/// The answer to `forwards.start` and `forwards.stop`.
pub fn forward_done_event(request: u32, result: Result<(), String>) -> Event {
    Event::ForwardDone((request, result))
}

/// The answer to `forwards.create`: the new rule's id.
pub fn forward_created_event(request: u32, result: Result<u64, String>) -> Event {
    Event::ForwardCreated((request, result))
}

/// The answer to `snippets.list`.
pub fn snippets_listed_event(request: u32, result: Result<Vec<SnippetInfo>, String>) -> Event {
    let result = result.map(|list| list.into_iter().map(host::snippet).collect());
    Event::SnippetsListed((request, result))
}

/// The answer to `snippets.save`: the snippet's id.
pub fn snippet_saved_event(request: u32, result: Result<u64, String>) -> Event {
    Event::SnippetSaved((request, result))
}

/// The answer to `snippets.remove`.
pub fn snippet_removed_event(request: u32, result: Result<(), String>) -> Event {
    Event::SnippetRemoved((request, result))
}

/// Why a call into a plugin failed.
#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// The plugin returned an error; it keeps running.
    Plugin(String),
    /// The plugin trapped, ran out of time or memory, or panicked; it can't
    /// be called again.
    Trap(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plugin(msg) | Self::Trap(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for CallError {}

/// Caps linear memory and remembers how much is in use.
struct Limits {
    memory: usize,
}

impl wasmtime::ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > MEMORY_LIMIT {
            return Ok(false);
        }
        self.memory = desired;
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= 100_000)
    }
}

pub(crate) struct State {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: Limits,
    ctx: HostCtx,
    effects: Vec<Effect>,
    /// When the running call must stop.
    deadline: Instant,
    next_sprite: u32,
    /// Sprite positions as the UI last drew them, for `position`.
    positions: HashMap<u32, (f32, f32)>,
    pub(crate) timers: Timers,
    /// The last id handed out for a dialog.
    pub(crate) next_dialog: u32,
    /// The caller's clock at the start of the current call: real time in
    /// the worker, fake time in the test harness.
    pub(crate) now: Instant,
    /// The open sessions as the host last told us.
    pub(crate) sessions: Vec<SessionInfo>,
    pub(crate) active_session: Option<u64>,
    /// The last id handed out for a request answered by an event: exec,
    /// watch, send-password and sync share it.
    pub(crate) next_exec: u32,
    /// Recent calls both ways, for the inspector.
    trace: Arc<Mutex<Trace>>,
    /// The ids of the panels the plugin shows now.
    pub(crate) panels: BTreeSet<String>,
}

impl State {
    pub(crate) fn allowed(&self, permission: Permission) -> Result<(), String> {
        if self.ctx.granted.contains(&permission) {
            Ok(())
        } else {
            Err(format!("permission '{}' not granted", permission.as_str()))
        }
    }

    /// Records a call the plugin made into Hexa.
    pub(crate) fn record(&self, name: &str, detail: String, result: Result<(), String>) {
        push_trace(&self.trace, TraceKind::Call, name, detail, result, 0);
    }

    /// A line in the plugin's own log.
    /// The private folder, once `files` is granted.
    pub(crate) fn files_root(&self) -> Result<PathBuf, String> {
        self.allowed(Permission::Files)?;
        self.ctx
            .files_dir
            .clone()
            .ok_or_else(|| "files are unavailable here".to_string())
    }

    /// The plugin's folder, for panel images.
    pub(crate) fn plugin_dir(&self) -> Option<&std::path::Path> {
        self.ctx.plugin_dir.as_deref()
    }

    pub(crate) fn warn(&self, text: &str) {
        append_line(&self.ctx.log_path, &format!("warning: {text}"));
    }

    fn decor(&mut self, change: DecorChange) {
        if self.allowed(Permission::Decorations).is_ok() {
            self.effects.push(Effect::Decor(change));
        }
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// Compiles `wasm`, or loads it from `cache_dir` when compiled before.
/// Returns the component and the SHA-256 of the file, hex.
pub fn load_component(
    engine: &Engine,
    wasm: &Path,
    cache_dir: &Path,
) -> Result<(Component, String)> {
    crate::cache::load(&engine.inner, wasm, cache_dir)
}

/// A running plugin.
pub struct Instance {
    store: Store<State>,
    plugin: bindings::Plugin,
    cpu: Duration,
    /// Set once a call trapped: a component instance can't be re-entered.
    dead: bool,
}

impl Instance {
    pub fn new(engine: &Engine, component: &Component, ctx: HostCtx) -> Result<Instance> {
        let mut linker = Linker::<State>::new(&engine.inner);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).map_err(|e| anyhow::anyhow!("{e}"))?;
        bindings::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .map_err(|e| anyhow::anyhow!("{e}"))?;

        let mut wasi = WasiCtx::builder();
        if let Some(dir) = ctx.log_path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&ctx.log_path)
            .with_context(|| format!("opening {}", ctx.log_path.display()))?;
        let out = OutputFile::new(log);
        wasi.stdout(out.clone()).stderr(out);

        let state = State {
            wasi: wasi.build(),
            table: ResourceTable::new(),
            limits: Limits { memory: 0 },
            ctx,
            panels: BTreeSet::new(),
            effects: Vec::new(),
            deadline: Instant::now() + INIT_BUDGET,
            next_sprite: 0,
            positions: HashMap::new(),
            timers: Timers::default(),
            next_dialog: 0,
            now: Instant::now(),
            sessions: Vec::new(),
            active_session: None,
            next_exec: 0,
            trace: Arc::default(),
        };
        let mut store = Store::new(&engine.inner, state);
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(|state| {
            if Instant::now() >= state.data().deadline {
                Ok(UpdateDeadline::Interrupt)
            } else {
                Ok(UpdateDeadline::Continue(1))
            }
        });
        let plugin = bindings::Plugin::instantiate(&mut store, component, &linker)
            .map_err(|e| anyhow::anyhow!("starting the plugin: {e}"))?;
        Ok(Instance {
            store,
            plugin,
            cpu: Duration::ZERO,
            dead: false,
        })
    }

    /// The calls the plugin made and was given, newest last.
    pub fn trace(&self) -> &Arc<Mutex<Trace>> {
        &self.store.data().trace
    }

    /// Runs `f` within `budget` and records it in the trace as `name`.
    /// `failed` says whether the plugin's own answer was an error.
    fn call<R>(
        &mut self,
        name: &str,
        budget: Duration,
        failed: impl Fn(&R) -> Option<String>,
        f: impl FnOnce(&bindings::Plugin, &mut Store<State>) -> wasmtime::Result<R>,
    ) -> Result<R, CallError> {
        if self.dead {
            return Err(CallError::Trap("the plugin has stopped".into()));
        }
        let started = Instant::now();
        self.store.data_mut().deadline = started + budget;
        self.store.set_epoch_deadline(1);
        let result = f(&self.plugin, &mut self.store);
        let took = started.elapsed();
        self.cpu += took;
        let outcome = match &result {
            Ok(value) => failed(value).map_or(Ok(()), Err),
            Err(err) => Err(format!("{err:#}")),
        };
        push_trace(
            &self.store.data().trace,
            TraceKind::Event,
            name,
            String::new(),
            outcome,
            u64::try_from(took.as_micros()).unwrap_or(u64::MAX),
        );
        result.map_err(|err| {
            self.dead = true;
            let reason = match err.downcast_ref::<Trap>() {
                Some(Trap::Interrupt) => {
                    format!("took longer than {} ms", budget.as_millis())
                }
                Some(trap) => trap.to_string(),
                None => format!("{err:#}"),
            };
            append_line(
                &self.store.data().ctx.log_path,
                &format!("stopped: {reason}"),
            );
            CallError::Trap(reason)
        })
    }

    pub fn call_init(&mut self) -> Result<(), CallError> {
        self.call("init", INIT_BUDGET, plugin_error, |p, s| p.call_init(s))?
            .map_err(CallError::Plugin)
    }

    pub fn call_run_command(&mut self, id: &str) -> Result<(), CallError> {
        self.call("run-command", COMMAND_BUDGET, plugin_error, |p, s| {
            p.call_run_command(s, id)
        })?
        .map_err(CallError::Plugin)
    }

    pub fn call_tick(&mut self, state: WorldState) -> Result<(), CallError> {
        self.call("tick", TICK_BUDGET, |_| None, |p, s| p.call_tick(s, state))
    }

    pub fn call_event(&mut self, event: Event) -> Result<(), CallError> {
        let name = format!("on-event:{}", event_name(&event));
        self.call(
            &name,
            COMMAND_BUDGET,
            |_| None,
            |p, s| p.call_on_event(s, &event),
        )
    }

    /// The open sessions for `sessions.active()` and `sessions.all()`.
    pub fn set_sessions(&mut self, active: Option<u64>, list: Vec<SessionInfo>) {
        let state = self.store.data_mut();
        state.active_session = active;
        state.sessions = list;
    }

    /// The time the next calls see, for timers.
    pub fn set_now(&mut self, now: Instant) {
        self.store.data_mut().now = now;
    }

    /// The plugin's timers due at `now`, earliest first.
    pub fn due_timers(&mut self, now: Instant) -> Vec<u32> {
        self.store.data_mut().timers.take_due(now)
    }

    /// When the plugin's next timer is due.
    pub fn next_timer(&self) -> Option<Instant> {
        self.store.data().timers.next_due()
    }

    /// Where the UI drew each sprite, read back by `decorations.position`.
    pub fn set_positions(&mut self, positions: HashMap<u32, (f32, f32)>) {
        self.store.data_mut().positions = positions;
    }

    /// The stored values, after the vault was unlocked.
    pub fn set_kv(&mut self, kv: BTreeMap<String, Vec<u8>>) {
        self.store.data_mut().ctx.kv = Some(kv);
    }

    /// The vault locked: stored values can't be read until [`Self::set_kv`].
    pub fn lock_kv(&mut self) {
        self.store.data_mut().ctx.kv = None;
    }

    /// Changes what the plugin may do from its next call on.
    pub fn set_granted(&mut self, granted: BTreeSet<Permission>) {
        self.store.data_mut().ctx.granted = granted;
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.store.data_mut().effects)
    }

    pub fn memory_bytes(&self) -> usize {
        self.store.data().limits.memory
    }

    pub fn cpu_time(&self) -> Duration {
        self.cpu
    }
}
