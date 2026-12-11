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
    clip_panel, clip_status, short,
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
        self.note("host.log", short(&text));
        v1::host::Host::log(self, level(l), text);
    }

    fn notify(&mut self, l: types::Level, text: String) {
        self.note("host.notify", short(&text));
        v1::host::Host::notify(self, level(l), text);
    }
}

impl commands::Host for State {
    fn register(&mut self, cmd: commands::Command) -> Result<(), String> {
        let detail = short(&cmd.id);
        self.traced("commands.register", detail, |this| {
            v1::commands::Host::register(
                this,
                v1::commands::Command {
                    id: cmd.id,
                    title: cmd.title,
                    keywords: cmd.keywords,
                },
            )
        })
    }
}

impl storage::Host for State {
    fn get(&mut self, key: String) -> Option<Vec<u8>> {
        self.note("storage.get", short(&key));
        v1::storage::Host::get(self, key)
    }

    fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        let detail = format!("{} ({} bytes)", short(&key), value.len());
        self.traced("storage.set", detail, |this| {
            v1::storage::Host::set(this, key, value)
        })
    }

    fn remove(&mut self, key: String) {
        self.note("storage.remove", short(&key));
        v1::storage::Host::remove(self, key);
    }
}

impl decorations::Host for State {
    fn start_particles(&mut self, p: types::Particles) {
        self.note("decorations.start-particles", String::new());
        v1::decorations::Host::start_particles(self, particles(p));
    }

    fn spawn_sprite(&mut self, s: types::Sprite, x: f32, y: f32) -> u32 {
        self.note("decorations.spawn-sprite", format!("{x}, {y}"));
        v1::decorations::Host::spawn_sprite(self, sprite(s), x, y)
    }

    fn play(&mut self, id: u32, frames: Vec<u32>, fps: u32) {
        self.note("decorations.play", format!("{id}, {fps} fps"));
        v1::decorations::Host::play(self, id, frames, fps);
    }

    fn move_to(&mut self, id: u32, x: f32, y: f32, speed: f32) {
        self.note("decorations.move-to", format!("{id} to {x}, {y}"));
        v1::decorations::Host::move_to(self, id, x, y, speed);
    }

    fn position(&mut self, id: u32) -> (f32, f32) {
        self.note("decorations.position", id.to_string());
        v1::decorations::Host::position(self, id)
    }

    fn remove(&mut self, id: u32) {
        self.note("decorations.remove", id.to_string());
        v1::decorations::Host::remove(self, id);
    }

    fn clear(&mut self) {
        self.note("decorations.clear", String::new());
        v1::decorations::Host::clear(self);
    }
}

impl timers::Host for State {
    fn set_interval(&mut self, ms: u32) -> u32 {
        self.note("timers.set-interval", format!("{ms} ms"));
        self.timers.set(self.now, ms, true)
    }

    fn set_timeout(&mut self, ms: u32) -> u32 {
        self.note("timers.set-timeout", format!("{ms} ms"));
        self.timers.set(self.now, ms, false)
    }

    fn clear(&mut self, id: u32) {
        self.note("timers.clear", id.to_string());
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
        self.note("sessions.active", String::new());
        self.allowed(Permission::Sessions).ok()?;
        let id = self.active_session?;
        self.sessions.iter().find(|s| s.id == id).map(session)
    }

    fn all(&mut self) -> Vec<sessions::Session> {
        self.note("sessions.all", String::new());
        if self.allowed(Permission::Sessions).is_err() {
            return Vec::new();
        }
        self.sessions.iter().map(session).collect()
    }
}

impl local::Host for State {
    fn stats(&mut self) -> Result<local::Usage, String> {
        let detail = String::new();
        self.traced("local.stats", detail, |this| {
            this.allowed(Permission::LocalStats)?;
            let source = this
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
        })
    }
}

impl remote::Host for State {
    fn exec(&mut self, session: u64, command: String, timeout_ms: u32) -> Result<u32, String> {
        let detail = format!("session {session}: {}", short(&command));
        self.traced("remote.exec", detail, |this| {
            this.allowed(Permission::RemoteExec)?;
            let target = this
                .sessions
                .iter()
                .find(|s| s.id == session)
                .ok_or_else(|| format!("no open session {session}"))?;
            if target.kind != SessionKind::Ssh {
                return Err("commands run only on SSH sessions".into());
            }
            // Every command is logged, so the user can see what a plugin ran.
            append_line(
                &this.ctx.log_path,
                &format!("exec {}: {command}", target.label),
            );
            this.next_exec += 1;
            let request = this.next_exec;
            this.effects.push(Effect::Exec {
                request,
                session,
                command,
                timeout_ms,
            });
            Ok(request)
        })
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
    /// Records a call from the plugin that can't fail.
    fn note(&mut self, name: &str, detail: String) {
        self.record(name, detail, Ok(()));
    }

    /// Runs a call from the plugin and records how it went.
    fn traced<R>(
        &mut self,
        name: &str,
        detail: String,
        f: impl FnOnce(&mut Self) -> Result<R, String>,
    ) -> Result<R, String> {
        let result = f(self);
        let outcome = result.as_ref().map(|_| ()).map_err(Clone::clone);
        self.record(name, detail, outcome);
        result
    }

    fn dialog_id(&mut self) -> u32 {
        self.next_dialog = self.next_dialog.wrapping_add(1).max(1);
        self.next_dialog
    }
}

impl ui::Host for State {
    fn set_status(&mut self, slot: u8, item: Option<ui::StatusItem>) -> Result<(), String> {
        let detail = format!(
            "slot {slot}: {}",
            item.as_ref().map_or("none", |i| i.text.as_str())
        );
        self.traced("ui.set-status", detail, |this| {
            this.allowed(Permission::Ui)?;
            if slot >= STATUS_SLOTS {
                return Err("status slots are 0 to 2".into());
            }
            let item = item.map(|item| {
                let (text, cut) = clip_status(&item.text);
                if cut {
                    this.warn("status text cut to one line of 80 characters");
                }
                StatusItem {
                    text,
                    tooltip: item.tooltip,
                    opens_panel: item.opens_panel,
                }
            });
            this.effects.push(Effect::Status(slot, item));
            Ok(())
        })
    }

    fn set_panel(&mut self, title: String, widgets: Vec<ui::Widget>) -> Result<(), String> {
        let detail = format!("{} ({} widgets)", short(&title), widgets.len());
        self.traced("ui.set-panel", detail, |this| {
            this.allowed(Permission::Ui)?;
            let (panel, cut) = clip_panel(Panel {
                title,
                widgets: widgets.into_iter().map(widget).collect(),
            });
            if cut {
                this.warn("panel cut to 200 widgets and 120 points per chart");
            }
            this.effects.push(Effect::Panel(Some(panel)));
            Ok(())
        })
    }

    fn clear_panel(&mut self) {
        self.note("ui.clear-panel", String::new());
        if self.allowed(Permission::Ui).is_ok() {
            self.effects.push(Effect::Panel(None));
        }
    }

    /// Without the `ui` permission the dialog never opens; the id is still
    /// returned and no answer will come.
    fn confirm(&mut self, title: String, text: String) -> u32 {
        self.note("ui.confirm", short(&title));
        let id = self.dialog_id();
        if self.allowed(Permission::Ui).is_ok() {
            self.effects.push(Effect::Confirm { id, title, text });
        }
        id
    }

    fn prompt(&mut self, title: String, label: String, default: String) -> u32 {
        self.note("ui.prompt", short(&title));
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
