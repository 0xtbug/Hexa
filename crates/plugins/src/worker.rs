//! One thread per plugin. The thread owns the plugin's wasmtime store; the
//! UI sends it [`Request`]s and drains the [`Effect`]s it produces, so the
//! UI thread never waits on plugin code.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexa_plugin_runtime::append_line;
use hexa_plugin_runtime::{
    CallError, Effect, Engine, HostCtx, Instance, Level, WorldState, load_component,
};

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
        while let Some(request) = self.next() {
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
                Request::Shutdown => break,
            };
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
                Ok(()) => {}
                Err(CallError::Plugin(msg)) => {
                    append_line(&log_path, &format!("error: {msg}"));
                    let _ = self.outbox.send(Effect::Notify(
                        Level::Error,
                        format!("{}: {msg}", self.name),
                    ));
                }
                Err(CallError::Trap(reason)) => {
                    set_status(&self.shared, Status::Crashed(reason));
                    // Drop the instance; later requests are read and ignored
                    // until the worker is dropped.
                    while let Some(request) = self.next() {
                        if matches!(request, Request::Shutdown) {
                            break;
                        }
                    }
                    return;
                }
            }
        }
        set_status(&self.shared, Status::Stopped);
    }

    /// The next request, skipping ticks that a newer tick replaces.
    fn next(&mut self) -> Option<Request> {
        let request = match self.pending.pop_front() {
            Some(request) => request,
            None => self.inbox.recv().ok()?,
        };
        if !matches!(request, Request::Tick(..)) {
            return Some(request);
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
        Some(newest)
    }
}
