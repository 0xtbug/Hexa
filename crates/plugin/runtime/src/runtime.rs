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

mod effect;
mod event;
mod host;

pub use effect::{
    CommandSpec, DecorChange, Effect, Fetch, FetchResponse, HostEntry, MenuPick, OutputStream,
    SavedHostInfo, SocketData, SyncSummary,
};
use event::event_name;
pub use event::{
    clipboard_read_event, credential_event, exec_done_event, file_picked_event, file_saved_event,
    forward_created_event, forward_done_event, forwards_listed_event, host_edited_event,
    hosts_listed_event, http_done_event, input_sent_event, intercept_done_event,
    line_changed_event, line_entered_event, menu_picked_event, message_event, password_sent_event,
    program_done_event, program_exited_event, program_output_event, session_activated_event,
    session_close_done_event, session_failed_event, session_open_done_event, session_opened_event,
    sftp_event, snippet_removed_event, snippet_saved_event, snippets_listed_event,
    socket_closed_event, socket_data_event, socket_opened_event, synced_event,
    terminal_input_event, terminal_opened_event, terminal_output_event, theme_changed_event,
    watch_done_event,
};

/// The plugin world, generated from the WIT of the API version Hexa runs.
pub(crate) mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/v0.9",
        world: "plugin",
        additional_derives: [PartialEq],
    });
}

pub use bindings::WorldState;
pub use bindings::hexa::plugin::events::Event;
pub use bindings::hexa::plugin::theme::Colors as ThemeColors;
pub use bindings::hexa::plugin::types::{Level, Particles, Sprite};

use crate::{LocalSource, SessionInfo, Timers, Trace, TraceEntry, TraceKind};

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
    /// The manifest's `programs` list.
    pub programs: Vec<String>,
    /// The plugin's private folder for `files`; `None` makes those calls
    /// fail.
    pub files_dir: Option<PathBuf>,
    /// The plugin's own folder, where panel images come from; `None`
    /// refuses image widgets.
    pub plugin_dir: Option<PathBuf>,
}

/// Most entries one `hosts.sync` may carry.
pub const MAX_SYNC_ENTRIES: usize = 2000;

/// Entered lines a plugin may still answer.
const LINES_KEPT: usize = 64;
/// Most text one `clipboard.write` takes.
pub const CLIPBOARD_MAX: usize = 1024 * 1024;

/// Most bytes one `messages` call may carry.
pub const MESSAGE_MAX: usize = 64 * 1024;

fn plugin_error(result: &Result<(), String>) -> Option<String> {
    result.as_ref().err().cloned()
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
    /// The ids of the tabs the plugin has set.
    pub(crate) tabs: BTreeSet<String>,
    /// Sockets open or opening. A closed one leaves when the plugin is told
    /// (or closes it itself), so sending to it fails from then on.
    pub(crate) sockets: BTreeSet<u32>,
    /// Programs started and not known to have ended; `run` counts too.
    pub(crate) programs: BTreeSet<u32>,
    /// Terminals the plugin opened, until they close, and whether the
    /// plugin itself is the other end.
    pub(crate) terminals: BTreeMap<u64, bool>,
    /// The same for requests that aren't answered yet.
    pub(crate) opening: BTreeMap<u32, bool>,
    /// Lines the plugin was asked about and hasn't settled.
    pub(crate) lines: BTreeSet<u32>,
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
            tabs: BTreeSet::new(),
            sockets: BTreeSet::new(),
            programs: BTreeSet::new(),
            terminals: BTreeMap::new(),
            opening: BTreeMap::new(),
            lines: BTreeSet::new(),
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
        let state = self.store.data_mut();
        match &event {
            Event::SocketOpened((socket, Err(_))) | Event::SocketClosed((socket, _)) => {
                state.sockets.remove(socket);
            }
            Event::ProgramDone((id, _)) | Event::ProgramExited((id, _)) => {
                state.programs.remove(id);
            }
            Event::TerminalOpened((request, result)) => {
                if let Some(own) = state.opening.remove(request)
                    && let Ok(session) = result
                {
                    state.terminals.insert(*session, own);
                }
            }
            Event::TerminalClosed(session) => {
                state.terminals.remove(session);
            }
            Event::LineEntered((id, _)) => {
                // Lines the plugin never answered went through long ago.
                while state.lines.len() >= LINES_KEPT {
                    state.lines.pop_first();
                }
                state.lines.insert(*id);
            }
            _ => {}
        }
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
