//! The host functions a plugin calls: each checks the plugin's permissions,
//! records the call for the inspector, and turns the request into an
//! [`Effect`] for the UI.

use super::bindings::hexa::plugin::{
    commands, decorations, events, files, host, local, remote, sessions, storage, theme, timers,
    types,
};
use super::{CommandSpec, DecorChange, Effect, KV_LIMIT, State};
use crate::{Permission, SessionInfo, SessionKind, append_line, short};

use crate::RemoteOutput;

mod hosts;
mod look;
mod net;
mod programs;
mod server;
mod terminal;
mod ui;

pub(crate) use server::forward_rule;
pub(crate) use server::sftp_entry;
pub(crate) use server::snippet;
pub(crate) use terminal::line;
pub(crate) use ui::menu_pick;

impl types::Host for State {}

impl events::Host for State {}

impl host::Host for State {
    fn log(&mut self, level: types::Level, text: String) {
        self.note("host.log", short(&text));
        append_line(&self.ctx.log_path, &format!("{level:?}: {text}"));
    }

    fn notify(&mut self, level: types::Level, text: String) {
        self.note("host.notify", short(&text));
        self.effects.push(Effect::Notify(level, text));
    }
}

impl commands::Host for State {
    fn register(&mut self, cmd: commands::Command) -> Result<(), String> {
        let detail = short(&cmd.id);
        self.traced("commands.register", detail, |this| {
            this.allowed(Permission::Commands)?;
            let shortcut = cmd
                .shortcut
                .as_deref()
                .map(crate::plugin_shortcut)
                .transpose()?;
            this.effects.push(Effect::Command(CommandSpec {
                id: cmd.id,
                title: cmd.title,
                keywords: cmd.keywords,
                shortcut,
            }));
            Ok(())
        })
    }
}

impl storage::Host for State {
    fn get(&mut self, key: String) -> Option<Vec<u8>> {
        self.note("storage.get", short(&key));
        self.allowed(Permission::Storage).ok()?;
        self.ctx.kv.as_ref()?.get(&key).cloned()
    }

    fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        let detail = format!("{} ({} bytes)", short(&key), value.len());
        self.traced("storage.set", detail, |this| {
            this.allowed(Permission::Storage)?;
            let kv =
                this.ctx.kv.as_mut().ok_or_else(|| {
                    "storage is unavailable while the vault is locked".to_string()
                })?;
            let used: usize = kv
                .iter()
                .filter(|(k, _)| **k != key)
                .map(|(k, v)| k.len() + v.len())
                .sum();
            if used + key.len() + value.len() > KV_LIMIT {
                return Err(format!("storage is limited to {KV_LIMIT} bytes per plugin"));
            }
            kv.insert(key.clone(), value.clone());
            this.effects.push(Effect::KvSet(key, Some(value)));
            Ok(())
        })
    }

    fn remove(&mut self, key: String) {
        self.note("storage.remove", short(&key));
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
    fn start_particles(&mut self, p: types::Particles) {
        self.note("decorations.start-particles", String::new());
        self.decor(DecorChange::StartParticles(p));
    }

    fn spawn_sprite(&mut self, sprite: types::Sprite, x: f32, y: f32) -> u32 {
        self.note("decorations.spawn-sprite", format!("{x}, {y}"));
        let id = self.next_sprite;
        self.next_sprite += 1;
        self.positions.insert(id, (x, y));
        self.decor(DecorChange::Spawn { id, sprite, x, y });
        id
    }

    fn play(&mut self, id: u32, frames: Vec<u32>, fps: u32) {
        self.note("decorations.play", format!("{id}, {fps} fps"));
        self.decor(DecorChange::Play { id, frames, fps });
    }

    fn move_to(&mut self, id: u32, x: f32, y: f32, speed: f32) {
        self.note("decorations.move-to", format!("{id} to {x}, {y}"));
        self.decor(DecorChange::MoveTo { id, x, y, speed });
    }

    fn position(&mut self, id: u32) -> (f32, f32) {
        self.note("decorations.position", id.to_string());
        self.positions.get(&id).copied().unwrap_or((0.0, 0.0))
    }

    fn remove(&mut self, id: u32) {
        self.note("decorations.remove", id.to_string());
        self.positions.remove(&id);
        self.decor(DecorChange::Remove(id));
    }

    fn clear(&mut self) {
        self.note("decorations.clear", String::new());
        self.positions.clear();
        self.decor(DecorChange::Clear);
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
            SessionKind::Plugin => sessions::Kind::Plugin,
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

    fn open(&mut self, host: u64) -> Result<u32, String> {
        self.traced("sessions.open", format!("host {host}"), |this| {
            this.allowed(Permission::SessionsControl)?;
            let request = this.next_request();
            this.effects.push(Effect::OpenSession { request, host });
            Ok(request)
        })
    }

    fn close(&mut self, session: u64) -> Result<u32, String> {
        self.traced("sessions.close", format!("session {session}"), |this| {
            // Its own terminals need no permission to be closed.
            if !this.terminals.contains_key(&session) {
                this.allowed(Permission::SessionsControl)?;
                this.open_session(session)?;
            }
            let request = this.next_request();
            this.effects.push(Effect::CloseSession { request, session });
            Ok(request)
        })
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
            let request = this.next_request();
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

impl State {
    /// The next id for a request answered by an event.
    fn next_request(&mut self) -> u32 {
        self.next_exec += 1;
        self.next_exec
    }

    /// The open session `id`, of any kind.
    fn open_session(&self, id: u64) -> Result<&SessionInfo, String> {
        self.sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("no open session {id}"))
    }
}

impl theme::Host for State {}

impl files::Host for State {
    fn read(&mut self, path: String) -> Result<Vec<u8>, String> {
        self.traced("files.read", short(&path), |this| {
            crate::files::read(&this.files_root()?, &path)
        })
    }

    fn write(&mut self, path: String, data: Vec<u8>) -> Result<(), String> {
        let detail = format!("{} ({} bytes)", short(&path), data.len());
        self.traced("files.write", detail, |this| {
            crate::files::write(&this.files_root()?, &path, &data)
        })
    }

    fn remove(&mut self, path: String) -> Result<(), String> {
        self.traced("files.remove", short(&path), |this| {
            crate::files::remove(&this.files_root()?, &path)
        })
    }

    fn list(&mut self, dir: String) -> Result<Vec<String>, String> {
        self.traced("files.list", short(&dir), |this| {
            crate::files::list(&this.files_root()?, &dir)
        })
    }

    fn pick_open(&mut self, title: String) -> Result<u32, String> {
        self.traced("files.pick-open", short(&title), |this| {
            this.allowed(Permission::Files)?;
            let request = this.next_request();
            this.effects.push(Effect::PickOpen { request, title });
            Ok(request)
        })
    }

    fn pick_save(&mut self, name: String, data: Vec<u8>) -> Result<u32, String> {
        let detail = format!("{} ({} bytes)", short(&name), data.len());
        self.traced("files.pick-save", detail, |this| {
            this.allowed(Permission::Files)?;
            if data.len() > crate::FILE_MAX {
                return Err("a file may hold at most 8 MB".into());
            }
            let request = this.next_request();
            this.effects.push(Effect::PickSave {
                request,
                name,
                data,
            });
            Ok(request)
        })
    }

    fn folder(&mut self) -> Result<String, String> {
        self.traced("files.folder", String::new(), |this| {
            full_path(this.files_root()?)
        })
    }
}

/// Where Windows and Unix agree on a path a program takes: absolute.
fn full_path(root: std::path::PathBuf) -> Result<String, String> {
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    std::path::absolute(&root)
        .map_err(|e| e.to_string())?
        .into_os_string()
        .into_string()
        .map_err(|_| "the folder's path isn't Unicode".into())
}

pub(crate) fn output(o: RemoteOutput) -> remote::Output {
    remote::Output {
        exit_code: o.exit_code,
        stdout: o.stdout,
        stderr: o.stderr,
    }
}
