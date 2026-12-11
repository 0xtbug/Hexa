//! Host side of the 0.2 world. Interfaces 0.2 shares with 0.1 forward to
//! the 0.1 implementations after converting their (identical) types; the
//! new interfaces are implemented here.

use super::bindings::hexa::plugin as v1;
use super::bindings_v2::hexa::plugin::{
    commands, decorations, events, host, local, remote, sessions, storage, timers, types, ui,
};
use super::{State, WorldState};

fn level(level: types::Level) -> v1::types::Level {
    match level {
        types::Level::Info => v1::types::Level::Info,
        types::Level::Success => v1::types::Level::Success,
        types::Level::Warning => v1::types::Level::Warning,
        types::Level::Error => v1::types::Level::Error,
    }
}

fn particles(p: types::Particles) -> v1::types::Particles {
    v1::types::Particles {
        count: p.count,
        min_speed: p.min_speed,
        max_speed: p.max_speed,
        drift: p.drift,
        min_size: p.min_size,
        max_size: p.max_size,
        color: p.color,
    }
}

fn sprite(s: types::Sprite) -> v1::types::Sprite {
    v1::types::Sprite {
        width: s.width,
        height: s.height,
        palette: s.palette,
        frames: s.frames,
        scale: s.scale,
    }
}

/// The 0.1 world state as the 0.2 world's type.
pub(super) fn world_state(state: WorldState) -> super::bindings_v2::WorldState {
    super::bindings_v2::WorldState {
        width: state.width,
        height: state.height,
        mouse: state.mouse,
        idle_ms: state.idle_ms,
    }
}

impl types::Host for State {}

impl events::Host for State {}

impl host::Host for State {
    fn log(&mut self, l: types::Level, text: String) {
        v1::host::Host::log(self, level(l), text);
    }

    fn notify(&mut self, l: types::Level, text: String) {
        v1::host::Host::notify(self, level(l), text);
    }
}

impl commands::Host for State {
    fn register(&mut self, cmd: commands::Command) -> Result<(), String> {
        v1::commands::Host::register(
            self,
            v1::commands::Command {
                id: cmd.id,
                title: cmd.title,
                keywords: cmd.keywords,
            },
        )
    }
}

impl storage::Host for State {
    fn get(&mut self, key: String) -> Option<Vec<u8>> {
        v1::storage::Host::get(self, key)
    }

    fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        v1::storage::Host::set(self, key, value)
    }

    fn remove(&mut self, key: String) {
        v1::storage::Host::remove(self, key);
    }
}

impl decorations::Host for State {
    fn start_particles(&mut self, p: types::Particles) {
        v1::decorations::Host::start_particles(self, particles(p));
    }

    fn spawn_sprite(&mut self, s: types::Sprite, x: f32, y: f32) -> u32 {
        v1::decorations::Host::spawn_sprite(self, sprite(s), x, y)
    }

    fn play(&mut self, id: u32, frames: Vec<u32>, fps: u32) {
        v1::decorations::Host::play(self, id, frames, fps);
    }

    fn move_to(&mut self, id: u32, x: f32, y: f32, speed: f32) {
        v1::decorations::Host::move_to(self, id, x, y, speed);
    }

    fn position(&mut self, id: u32) -> (f32, f32) {
        v1::decorations::Host::position(self, id)
    }

    fn remove(&mut self, id: u32) {
        v1::decorations::Host::remove(self, id);
    }

    fn clear(&mut self) {
        v1::decorations::Host::clear(self);
    }
}

const NOT_YET: &str = "not available yet";

impl timers::Host for State {
    fn set_interval(&mut self, ms: u32) -> u32 {
        self.timers.set(self.now, ms, true)
    }

    fn set_timeout(&mut self, ms: u32) -> u32 {
        self.timers.set(self.now, ms, false)
    }

    fn clear(&mut self, id: u32) {
        self.timers.clear(id);
    }
}

impl sessions::Host for State {
    fn active(&mut self) -> Option<sessions::Session> {
        None
    }

    fn all(&mut self) -> Vec<sessions::Session> {
        Vec::new()
    }
}

impl local::Host for State {
    fn stats(&mut self) -> Result<local::Usage, String> {
        Err(NOT_YET.into())
    }
}

impl remote::Host for State {
    fn exec(&mut self, _session: u64, _command: String, _timeout_ms: u32) -> Result<u32, String> {
        Err(NOT_YET.into())
    }
}

impl ui::Host for State {
    fn set_status(&mut self, _slot: u8, _item: Option<ui::StatusItem>) -> Result<(), String> {
        Err(NOT_YET.into())
    }

    fn set_panel(&mut self, _title: String, _widgets: Vec<ui::Widget>) -> Result<(), String> {
        Err(NOT_YET.into())
    }

    fn clear_panel(&mut self) {}

    fn confirm(&mut self, _title: String, _text: String) -> u32 {
        0
    }

    fn prompt(&mut self, _title: String, _label: String, _default: String) -> u32 {
        0
    }
}
