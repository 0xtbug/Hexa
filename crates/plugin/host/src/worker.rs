//! One thread per plugin. The thread owns the plugin's wasmtime store; the
//! UI sends it [`Request`]s and drains the [`Effect`]s it produces, so the
//! UI thread never waits on plugin code.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hexa_plugin_runtime::append_line;
use hexa_plugin_runtime::{
    CallError, Effect, Engine, Event, HostCtx, Instance, Level, SessionInfo, Trace, TraceEntry,
    WorldState, load_component,
};

use crate::sockets::Room;

/// A message for a plugin's thread.
#[derive(Clone, Debug)]
pub enum Request {
    Init,
    RunCommand(String),
    /// The window as it is now, and where each of the plugin's sprites is
    /// drawn. Only the newest pending tick runs.
    Tick(WorldState, HashMap<u32, (f32, f32)>),
    /// The vault was opened: the plugin's stored values.
    KvUnlocked(BTreeMap<String, Vec<u8>>),
    /// Something for the plugin's `on-event`.
    Event(Event),
    /// The same, freeing the room it takes once the plugin handled it.
    Sized(Event, Room),
    /// The open sessions now, for `sessions.active()` and `sessions.all()`.
    Sessions {
        active: Option<u64>,
        list: Vec<SessionInfo>,
    },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Starting,
    Running,
    /// Stopped by a trap, a time or memory limit, or a load error; it runs
    /// again only after a restart.
    Crashed(String),
    Stopped,
}

/// What a plugin costs, for the Plugins page.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Time spent inside the plugin's calls.
    pub cpu: Duration,
    /// Linear memory in use, in bytes.
    pub memory: usize,
}

struct Shared {
    status: Status,
    stats: Stats,
    /// The plugin's call trace, once it has loaded.
    trace: Option<Arc<Mutex<Trace>>>,
}

pub struct Worker {
    requests: Sender<Request>,
    effects: Receiver<Effect>,
    shared: Arc<Mutex<Shared>>,
}

impl Worker {
    /// Starts the plugin's thread, which loads `wasm` and runs `init`.
    /// `name` prefixes the plugin's error notifications.
    pub fn spawn(
        id: String,
        name: String,
        wasm: PathBuf,
        ctx: HostCtx,
        cache_dir: PathBuf,
    ) -> Worker {
        let (requests, inbox) = channel();
        let (outbox, effects) = channel();
        let shared = Arc::new(Mutex::new(Shared {
            status: Status::Starting,
            stats: Stats::default(),
            trace: None,
        }));
        let _ = requests.send(Request::Init);
        let thread_shared = shared.clone();
        let log_path = ctx.log_path.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("plugin-{id}"))
            .spawn(move || {
                let mut run = Run {
                    name,
                    inbox,
                    outbox,
                    shared: thread_shared,
                    pending: VecDeque::new(),
                };
                run.main(wasm, ctx, cache_dir);
            });
        if let Err(err) = spawned {
            append_line(&log_path, &format!("starting the plugin thread: {err}"));
            set_status(&shared, Status::Crashed(err.to_string()));
        }
        Worker {
            requests,
            effects,
            shared,
        }
    }

    pub fn send(&self, request: Request) {
        // A send fails only when the thread has ended, and then there is
        // nobody left to act on it.
        let _ = self.requests.send(request);
    }

    /// The effects produced since the last call, without waiting.
    pub fn drain(&self) -> Vec<Effect> {
        self.effects.try_iter().collect()
    }

    pub fn status(&self) -> Status {
        self.shared
            .lock()
            .map(|s| s.status.clone())
            .unwrap_or_else(|e| e.into_inner().status.clone())
    }

    pub fn stats(&self) -> Stats {
        self.shared
            .lock()
            .map(|s| s.stats)
            .unwrap_or_else(|e| e.into_inner().stats)
    }

    /// The plugin's recent calls, oldest first; empty until it has loaded.
    pub fn trace(&self) -> Vec<TraceEntry> {
        let trace = match self.shared.lock() {
            Ok(s) => s.trace.clone(),
            Err(e) => e.into_inner().trace.clone(),
        };
        trace.map_or_else(Vec::new, |t| {
            t.lock().unwrap_or_else(|e| e.into_inner()).entries()
        })
    }
}

impl Drop for Worker {
    /// Asks the thread to stop; it is not joined, so a plugin stuck until
    /// its time limit never blocks the UI.
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Shutdown);
    }
}

fn set_status(shared: &Mutex<Shared>, status: Status) {
    match shared.lock() {
        Ok(mut s) => s.status = status,
        Err(e) => e.into_inner().status = status,
    }
}

/// The plugin thread's side.
struct Run {
    name: String,
    inbox: Receiver<Request>,
    outbox: Sender<Effect>,
    shared: Arc<Mutex<Shared>>,
    /// Requests read ahead while looking for a newer tick.
    pending: VecDeque<Request>,
}

impl Run {
    fn main(&mut self, wasm: PathBuf, ctx: HostCtx, cache_dir: PathBuf) {
        let log_path = ctx.log_path.clone();
        let loaded = Engine::shared().and_then(|engine| {
            let (component, _) = load_component(engine, &wasm, &cache_dir)?;
            Instance::new(engine, &component, ctx)
        });
        let mut instance = match loaded {
            Ok(instance) => instance,
            Err(err) => {
                let reason = format!("{err:#}");
                append_line(&log_path, &format!("load failed: {reason}"));
                set_status(&self.shared, Status::Crashed(reason));
                return;
            }
        };
        match self.shared.lock() {
            Ok(mut s) => s.trace = Some(instance.trace().clone()),
            Err(e) => e.into_inner().trace = Some(instance.trace().clone()),
        }
        loop {
            let request = match self.next(instance.next_timer()) {
                Next::Closed => break,
                Next::Request(request) => request,
                Next::Timeout => {
                    let now = Instant::now();
                    instance.set_now(now);
                    for id in instance.due_timers(now) {
                        let result = instance.call_event(Event::Timer(id));
                        if !self.finish(&mut instance, result, &log_path) {
                            return;
                        }
                    }
                    continue;
                }
            };
            instance.set_now(Instant::now());
            let result = match request {
                Request::Init => {
                    let result = instance.call_init();
                    if result.is_ok() {
                        set_status(&self.shared, Status::Running);
                    }
                    result
                }
                Request::RunCommand(id) => instance.call_run_command(&id),
                Request::Tick(world, positions) => {
                    instance.set_positions(positions);
                    instance.call_tick(world)
                }
                Request::KvUnlocked(kv) => {
                    instance.set_kv(kv);
                    Ok(())
                }
                Request::Event(event) => instance.call_event(event),
                Request::Sized(event, _room) => instance.call_event(event),
                Request::Sessions { active, list } => {
                    instance.set_sessions(active, list);
                    Ok(())
                }
                Request::Shutdown => break,
            };
            if !self.finish(&mut instance, result, &log_path) {
                return;
            }
        }
        set_status(&self.shared, Status::Stopped);
    }

    /// Sends the call's effects and stats on, and reports its error.
    /// Returns false when the plugin trapped and the thread should end.
    fn finish(
        &mut self,
        instance: &mut Instance,
        result: Result<(), CallError>,
        log_path: &Path,
    ) -> bool {
        for effect in instance.take_effects() {
            let _ = self.outbox.send(effect);
        }
        if let Ok(mut s) = self.shared.lock() {
            s.stats = Stats {
                cpu: instance.cpu_time(),
                memory: instance.memory_bytes(),
            };
        }
        match result {
            Ok(()) => true,
            Err(CallError::Plugin(msg)) => {
                append_line(log_path, &format!("error: {msg}"));
                let _ = self.outbox.send(Effect::Notify(
                    Level::Error,
                    format!("{}: {msg}", self.name),
                ));
                true
            }
            Err(CallError::Trap(reason)) => {
                set_status(&self.shared, Status::Crashed(reason));
                // Drop the instance; later requests are read and ignored
                // until the worker is dropped.
                loop {
                    match self.next(None) {
                        Next::Request(Request::Shutdown) | Next::Closed => break,
                        Next::Request(_) | Next::Timeout => {}
                    }
                }
                false
            }
        }
    }

    /// The next request, skipping ticks that a newer tick replaces, or
    /// `Timeout` once `deadline` (the next timer) passes first.
    fn next(&mut self, deadline: Option<Instant>) -> Next {
        let request = match self.pending.pop_front() {
            Some(request) => request,
            None => match deadline {
                None => match self.inbox.recv() {
                    Ok(request) => request,
                    Err(_) => return Next::Closed,
                },
                Some(deadline) => {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    match self.inbox.recv_timeout(wait) {
                        Ok(request) => request,
                        Err(RecvTimeoutError::Timeout) => return Next::Timeout,
                        Err(RecvTimeoutError::Disconnected) => return Next::Closed,
                    }
                }
            },
        };
        if !matches!(request, Request::Tick(..)) {
            return Next::Request(request);
        }
        let mut newest = request;
        loop {
            match self.inbox.try_recv() {
                Ok(tick @ Request::Tick(..)) => newest = tick,
                Ok(other) => {
                    self.pending.push_back(other);
                    break;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        Next::Request(newest)
    }
}

/// What the plugin thread waits for.
enum Next {
    Request(Request),
    /// A timer is due.
    Timeout,
    /// Every sender is gone.
    Closed,
}
