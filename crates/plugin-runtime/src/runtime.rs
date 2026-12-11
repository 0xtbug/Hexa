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

use crate::Permission;
use crate::log::append_line;

/// The frozen 0.1 world.
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/v0.1",
        world: "plugin",
        additional_derives: [PartialEq],
    });
}

/// The 0.2 world. Its host traits forward to the 0.1 ones where the
/// interfaces are the same (see `v2.rs`).
pub(crate) mod bindings_v2 {
    wasmtime::component::bindgen!({
        path: "wit/v0.2",
        world: "plugin",
        additional_derives: [PartialEq],
    });
}

mod v2;

pub use bindings::WorldState;
pub use bindings::hexa::plugin::types::{Level, Particles, Sprite};
use bindings::hexa::plugin::{commands, decorations, host, storage, types};
pub use bindings_v2::hexa::plugin::events::Event;

use crate::{
    ApiVersion, LocalSource, Panel, RemoteOutput, SessionInfo, StatusItem, Timers, Trace,
    TraceEntry, TraceKind,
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
    /// Which world the plugin is instantiated as.
    pub api: ApiVersion,
    pub granted: BTreeSet<Permission>,
    /// The plugin's stored values; `None` while the vault is locked.
    pub kv: Option<BTreeMap<String, Vec<u8>>>,
    /// Where `host.log` lines and the plugin's stdout/stderr go.
    pub log_path: PathBuf,
    /// Where `local.stats()` reads from; `None` makes it fail.
    pub local: Option<Arc<dyn LocalSource>>,
}

/// A palette command a plugin registered.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSpec {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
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
    /// Replace (or with `None`, remove) the plugin's panel.
    Panel(Option<Panel>),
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
}

/// `session-activated`: the active session changed (`None`: none is).
pub fn session_activated_event(session: Option<&SessionInfo>) -> Event {
    Event::SessionActivated(session.map(v2::session))
}

pub fn session_opened_event(session: &SessionInfo) -> Event {
    Event::SessionOpened(v2::session(session))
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
    use bindings_v2::hexa::plugin::remote::Output;
    Event::ExecDone((
        request,
        result.map(|o| Output {
            exit_code: o.exit_code,
            stdout: o.stdout,
            stderr: o.stderr,
        }),
    ))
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
    /// The last id handed out for an exec request.
    pub(crate) next_exec: u32,
    /// Recent calls both ways, for the inspector.
    trace: Arc<Mutex<Trace>>,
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

impl types::Host for State {}

impl host::Host for State {
    fn log(&mut self, level: Level, text: String) {
        append_line(&self.ctx.log_path, &format!("{level:?}: {text}"));
    }

    fn notify(&mut self, level: Level, text: String) {
        self.effects.push(Effect::Notify(level, text));
    }
}

impl commands::Host for State {
    fn register(&mut self, cmd: commands::Command) -> Result<(), String> {
        self.allowed(Permission::Commands)?;
        self.effects.push(Effect::Command(CommandSpec {
            id: cmd.id,
            title: cmd.title,
            keywords: cmd.keywords,
        }));
        Ok(())
    }
}

impl storage::Host for State {
    fn get(&mut self, key: String) -> Option<Vec<u8>> {
        self.allowed(Permission::Storage).ok()?;
        self.ctx.kv.as_ref()?.get(&key).cloned()
    }

    fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        self.allowed(Permission::Storage)?;
        let kv = self
            .ctx
            .kv
            .as_mut()
            .ok_or_else(|| "storage is unavailable while the vault is locked".to_string())?;
        let used: usize = kv
            .iter()
            .filter(|(k, _)| **k != key)
            .map(|(k, v)| k.len() + v.len())
            .sum();
        if used + key.len() + value.len() > KV_LIMIT {
            return Err(format!("storage is limited to {KV_LIMIT} bytes per plugin"));
        }
        kv.insert(key.clone(), value.clone());
        self.effects.push(Effect::KvSet(key, Some(value)));
        Ok(())
    }

    fn remove(&mut self, key: String) {
        if self.allowed(Permission::Storage).is_err() {
            return;
        }
        if let Some(kv) = self.ctx.kv.as_mut()
            && kv.remove(&key).is_some()
        {
            self.effects.push(Effect::KvSet(key, None));
        }
    }
}

impl decorations::Host for State {
    fn start_particles(&mut self, p: Particles) {
        self.decor(DecorChange::StartParticles(p));
    }

    fn spawn_sprite(&mut self, sprite: Sprite, x: f32, y: f32) -> u32 {
        let id = self.next_sprite;
        self.next_sprite += 1;
        self.positions.insert(id, (x, y));
        self.decor(DecorChange::Spawn { id, sprite, x, y });
        id
    }

    fn play(&mut self, sprite: u32, frames: Vec<u32>, fps: u32) {
        self.decor(DecorChange::Play {
            id: sprite,
            frames,
            fps,
        });
    }

    fn move_to(&mut self, sprite: u32, x: f32, y: f32, speed: f32) {
        self.decor(DecorChange::MoveTo {
            id: sprite,
            x,
            y,
            speed,
        });
    }

    fn position(&mut self, sprite: u32) -> (f32, f32) {
        self.positions.get(&sprite).copied().unwrap_or((0.0, 0.0))
    }

    fn remove(&mut self, sprite: u32) {
        self.positions.remove(&sprite);
        self.decor(DecorChange::Remove(sprite));
    }

    fn clear(&mut self) {
        self.positions.clear();
        self.decor(DecorChange::Clear);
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

/// The instantiated world.
enum World {
    V0_1(bindings::Plugin),
    V0_2(bindings_v2::Plugin),
}

/// A running plugin.
pub struct Instance {
    store: Store<State>,
    plugin: World,
    cpu: Duration,
    /// Set once a call trapped: a component instance can't be re-entered.
    dead: bool,
}

impl Instance {
    pub fn new(engine: &Engine, component: &Component, ctx: HostCtx) -> Result<Instance> {
        let mut linker = Linker::<State>::new(&engine.inner);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).map_err(|e| anyhow::anyhow!("{e}"))?;
        let api = ctx.api;
        match api {
            ApiVersion::V0_1 => {
                bindings::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            }
            ApiVersion::V0_2 => {
                bindings_v2::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            }
        }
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
        let plugin = match api {
            ApiVersion::V0_1 => {
                bindings::Plugin::instantiate(&mut store, component, &linker).map(World::V0_1)
            }
            ApiVersion::V0_2 => {
                bindings_v2::Plugin::instantiate(&mut store, component, &linker).map(World::V0_2)
            }
        }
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
        f: impl FnOnce(&World, &mut Store<State>) -> wasmtime::Result<R>,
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
        self.call("init", INIT_BUDGET, plugin_error, |p, s| match p {
            World::V0_1(p) => p.call_init(s),
            World::V0_2(p) => p.call_init(s),
        })?
        .map_err(CallError::Plugin)
    }

    pub fn call_run_command(&mut self, id: &str) -> Result<(), CallError> {
        self.call(
            "run-command",
            COMMAND_BUDGET,
            plugin_error,
            |p, s| match p {
                World::V0_1(p) => p.call_run_command(s, id),
                World::V0_2(p) => p.call_run_command(s, id),
            },
        )?
        .map_err(CallError::Plugin)
    }

    pub fn call_tick(&mut self, state: WorldState) -> Result<(), CallError> {
        self.call(
            "tick",
            TICK_BUDGET,
            |_| None,
            |p, s| match p {
                World::V0_1(p) => p.call_tick(s, state),
                World::V0_2(p) => p.call_tick(s, v2::world_state(state)),
            },
        )
    }

    /// Delivers an event to a 0.2 plugin; a 0.1 plugin has no `on-event`,
    /// so this does nothing for it.
    pub fn call_event(&mut self, event: Event) -> Result<(), CallError> {
        if matches!(self.plugin, World::V0_1(_)) {
            return Ok(());
        }
        let name = format!("on-event:{}", event_name(&event));
        self.call(
            &name,
            COMMAND_BUDGET,
            |_| None,
            |p, s| match p {
                World::V0_1(_) => Ok(()),
                World::V0_2(p) => p.call_on_event(s, &event),
            },
        )
    }

    /// The time the next calls see, for timers.
    /// The open sessions for `sessions.active()` and `sessions.all()`.
    pub fn set_sessions(&mut self, active: Option<u64>, list: Vec<SessionInfo>) {
        let state = self.store.data_mut();
        state.active_session = active;
        state.sessions = list;
    }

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
