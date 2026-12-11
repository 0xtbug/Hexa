//! Host side of the 0.2 world. Interfaces 0.2 shares with 0.1 forward to
//! the 0.1 implementations after converting their (identical) types; the
//! new interfaces are implemented here.

use super::bindings::hexa::plugin as v1;
use super::bindings_v2::hexa::plugin::{
    commands, decorations, events, host, local, remote, sessions, storage, timers, types, ui,
};
use super::{Effect, State, WorldState};
use crate::{
    Panel, Permission, STATUS_SLOTS, SessionInfo, SessionKind, StatusItem, Widget, append_line,
    clip_panel, clip_status,
};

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

pub(crate) fn session(s: &SessionInfo) -> sessions::Session {
    sessions::Session {
        id: s.id,
        kind: match s.kind {
            SessionKind::Ssh => sessions::Kind::Ssh,
            SessionKind::Telnet => sessions::Kind::Telnet,
            SessionKind::Serial => sessions::Kind::Serial,
            SessionKind::Local => sessions::Kind::Local,
        },
        host_id: s.host_id,
        label: s.label.clone(),
        connected: s.connected,
    }
}

// Without the `sessions` permission a plugin sees no sessions at all, the
// same as when none are open.
impl sessions::Host for State {
    fn active(&mut self) -> Option<sessions::Session> {
        self.allowed(Permission::Sessions).ok()?;
        let id = self.active_session?;
        self.sessions.iter().find(|s| s.id == id).map(session)
    }

    fn all(&mut self) -> Vec<sessions::Session> {
        if self.allowed(Permission::Sessions).is_err() {
            return Vec::new();
        }
        self.sessions.iter().map(session).collect()
    }
}

impl local::Host for State {
    fn stats(&mut self) -> Result<local::Usage, String> {
        self.allowed(Permission::LocalStats)?;
        let source = self
            .ctx
            .local
            .as_ref()
            .ok_or_else(|| "local stats are unavailable".to_string())?;
        let s = source.stats()?;
        Ok(local::Usage {
            cpu_percent: s.cpu_percent,
            cores: s.cores,
            mem_used: s.mem_used,
            mem_total: s.mem_total,
            swap_used: s.swap_used,
            swap_total: s.swap_total,
            net_rx_total: s.net_rx_total,
            net_tx_total: s.net_tx_total,
            disks: s
                .disks
                .into_iter()
                .map(|d| local::Disk {
                    mount: d.mount,
                    used: d.used,
                    total: d.total,
                })
                .collect(),
            uptime_secs: s.uptime_secs,
        })
    }
}

impl remote::Host for State {
    fn exec(&mut self, session: u64, command: String, timeout_ms: u32) -> Result<u32, String> {
        self.allowed(Permission::RemoteExec)?;
        let target = self
            .sessions
            .iter()
            .find(|s| s.id == session)
            .ok_or_else(|| format!("no open session {session}"))?;
        if target.kind != SessionKind::Ssh {
            return Err("commands run only on SSH sessions".into());
        }
        // Every command is logged, so the user can see what a plugin ran.
        append_line(
            &self.ctx.log_path,
            &format!("exec {}: {command}", target.label),
        );
        self.next_exec += 1;
        let request = self.next_exec;
        self.effects.push(Effect::Exec {
            request,
            session,
            command,
            timeout_ms,
        });
        Ok(request)
    }
}

fn widget(w: ui::Widget) -> Widget {
    match w {
        ui::Widget::Heading(text) => Widget::Heading(text),
        ui::Widget::Text(text) => Widget::Text(text),
        ui::Widget::Stat((label, value)) => Widget::Stat { label, value },
        ui::Widget::Bar(b) => Widget::Bar {
            label: b.label,
            value: b.value,
            fraction: b.fraction.clamp(0.0, 1.0),
        },
        ui::Widget::Chart(c) => Widget::Chart {
            label: c.label,
            points: c.points,
        },
        ui::Widget::Button(b) => Widget::Button {
            id: b.id,
            label: b.label,
        },
        ui::Widget::Input(i) => Widget::Input {
            id: i.id,
            label: i.label,
            value: i.value,
        },
        ui::Widget::Toggle(t) => Widget::Toggle {
            id: t.id,
            label: t.label,
            on: t.on,
        },
        ui::Widget::Separator => Widget::Separator,
    }
}

impl State {
    fn dialog_id(&mut self) -> u32 {
        self.next_dialog = self.next_dialog.wrapping_add(1).max(1);
        self.next_dialog
    }
}

impl ui::Host for State {
    fn set_status(&mut self, slot: u8, item: Option<ui::StatusItem>) -> Result<(), String> {
        self.allowed(Permission::Ui)?;
        if slot >= STATUS_SLOTS {
            return Err("status slots are 0 to 2".into());
        }
        let item = item.map(|item| {
            let (text, cut) = clip_status(&item.text);
            if cut {
                self.warn("status text cut to one line of 80 characters");
            }
            StatusItem {
                text,
                tooltip: item.tooltip,
                opens_panel: item.opens_panel,
            }
        });
        self.effects.push(Effect::Status(slot, item));
        Ok(())
    }

    fn set_panel(&mut self, title: String, widgets: Vec<ui::Widget>) -> Result<(), String> {
        self.allowed(Permission::Ui)?;
        let (panel, cut) = clip_panel(Panel {
            title,
            widgets: widgets.into_iter().map(widget).collect(),
        });
        if cut {
            self.warn("panel cut to 200 widgets and 120 points per chart");
        }
        self.effects.push(Effect::Panel(Some(panel)));
        Ok(())
    }

    fn clear_panel(&mut self) {
        if self.allowed(Permission::Ui).is_ok() {
            self.effects.push(Effect::Panel(None));
        }
    }

    /// Without the `ui` permission the dialog never opens; the id is still
    /// returned and no answer will come.
    fn confirm(&mut self, title: String, text: String) -> u32 {
        let id = self.dialog_id();
        if self.allowed(Permission::Ui).is_ok() {
            self.effects.push(Effect::Confirm { id, title, text });
        }
        id
    }

    fn prompt(&mut self, title: String, label: String, default: String) -> u32 {
        let id = self.dialog_id();
        if self.allowed(Permission::Ui).is_ok() {
            self.effects.push(Effect::Prompt {
                id,
                title,
                label,
                default,
            });
        }
        id
    }
}
