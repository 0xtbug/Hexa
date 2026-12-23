//! The host functions a plugin calls: each checks the plugin's permissions,
//! records the call for the inspector, and turns the request into an
//! [`Effect`] for the UI.

use super::bindings::hexa::plugin::{
    appearance, commands, decorations, events, files, forwards, host, hosts, http, local, remote,
    secrets, sessions, sftp, snippets, storage, terminal, theme, timers, types, ui,
};
use super::{
    CommandSpec, DecorChange, Effect, Fetch, HostEntry, KV_LIMIT, MAX_SYNC_ENTRIES, State,
};
use crate::{
    ForwardInfo, ForwardKind, ForwardState, Image, NewForward, PANELS_MAX, Panel, Permission, Row,
    STATUS_SLOTS, SessionInfo, SessionKind, SftpEntry, SftpOp, SnippetDraft, SnippetInfo,
    StatusItem, Widget, append_line, check_image, clip_panel, clip_status, short, valid_panel_id,
};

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

    /// The open session `id`, if it is one whose terminal Hexa can tap.
    /// The open session `id`, of any kind.
    fn open_session(&self, id: u64) -> Result<&SessionInfo, String> {
        self.sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("no open session {id}"))
    }
}

impl terminal::Host for State {
    fn watch(&mut self, session: u64) -> Result<u32, String> {
        self.traced("terminal.watch", format!("session {session}"), |this| {
            this.allowed(Permission::TerminalRead)?;
            this.open_session(session)?;
            let request = this.next_request();
            this.effects.push(Effect::Watch { request, session });
            Ok(request)
        })
    }

    fn unwatch(&mut self, session: u64) {
        self.note("terminal.unwatch", format!("session {session}"));
        if self.allowed(Permission::TerminalRead).is_ok() {
            self.effects.push(Effect::Unwatch { session });
        }
    }

    fn send_password(&mut self, session: u64) -> Result<u32, String> {
        self.traced(
            "terminal.send-password",
            format!("session {session}"),
            |this| {
                this.allowed(Permission::TerminalPassword)?;
                // Only a remote login has a saved password to type.
                let kind = this.open_session(session)?.kind;
                if !matches!(kind, SessionKind::Ssh | SessionKind::Telnet) {
                    return Err(
                        "send-password is only available for SSH and Telnet sessions".into(),
                    );
                }
                let request = this.next_request();
                this.effects.push(Effect::SendPassword { request, session });
                Ok(request)
            },
        )
    }

    fn send_input(&mut self, session: u64, text: String) -> Result<u32, String> {
        let detail = format!("session {session} ({} bytes)", text.len());
        self.traced("terminal.send-input", detail, |this| {
            this.allowed(Permission::TerminalWrite)?;
            if text.len() > INPUT_MAX {
                return Err("at most 64 KB of input per call".into());
            }
            this.open_session(session)?;
            let request = this.next_request();
            this.effects.push(Effect::SendInput {
                request,
                session,
                text,
            });
            Ok(request)
        })
    }
}

/// Most bytes one `terminal.send-input` may type.
const INPUT_MAX: usize = 64 * 1024;

/// Field limits of the host form, which imported hosts must fit too.
const LABEL_MAX: usize = 200;
const ADDRESS_MAX: usize = 255;
const USERNAME_MAX: usize = 64;
const TAG_MAX: usize = 40;
const TAGS_MAX: usize = 20;

/// `text` cut to `max` characters; sets `cut` when it was longer.
fn clip(text: String, max: usize, cut: &mut bool) -> String {
    if text.chars().count() > max {
        *cut = true;
        text.chars().take(max).collect()
    } else {
        text
    }
}

impl hosts::Host for State {
    fn sync(
        &mut self,
        group: String,
        via: Option<u64>,
        entries: Vec<hosts::Entry>,
    ) -> Result<u32, String> {
        let detail = format!("{} ({} entries)", short(&group), entries.len());
        self.traced("hosts.sync", detail, |this| {
            this.allowed(Permission::HostsWrite)?;
            if group.trim().is_empty() {
                return Err("the group needs a name".into());
            }
            if entries.len() > MAX_SYNC_ENTRIES {
                return Err(format!("at most {MAX_SYNC_ENTRIES} entries per sync"));
            }
            if entries.iter().any(|e| e.key.trim().is_empty()) {
                return Err("every entry needs a key".into());
            }
            let mut cut = false;
            let entries = entries
                .into_iter()
                .map(|e| HostEntry {
                    key: e.key,
                    label: clip(e.label, LABEL_MAX, &mut cut),
                    address: clip(e.address, ADDRESS_MAX, &mut cut),
                    port: e.port,
                    username: e.username.map(|u| clip(u, USERNAME_MAX, &mut cut)),
                    tags: {
                        if e.tags.len() > TAGS_MAX {
                            cut = true;
                        }
                        e.tags
                            .into_iter()
                            .take(TAGS_MAX)
                            .map(|t| clip(t, TAG_MAX, &mut cut))
                            .collect()
                    },
                })
                .collect();
            if cut {
                this.warn("host fields cut to the host form's limits");
            }
            let request = this.next_request();
            this.effects.push(Effect::SyncHosts {
                request,
                group: clip(group, LABEL_MAX, &mut cut),
                via,
                entries,
            });
            Ok(request)
        })
    }

    fn list(&mut self) -> Result<u32, String> {
        self.traced("hosts.list", String::new(), |this| {
            this.allowed(Permission::HostsRead)?;
            let request = this.next_request();
            this.effects.push(Effect::ListHosts { request });
            Ok(request)
        })
    }
}

impl theme::Host for State {}

pub(crate) fn sftp_entry(e: SftpEntry) -> sftp::Entry {
    sftp::Entry {
        name: e.name,
        is_folder: e.is_folder,
        is_link: e.is_link,
        size: e.size,
        modified: e.modified,
        permissions: e.permissions,
    }
}

impl State {
    fn sftp(&mut self, name: &str, session: u64, op: SftpOp) -> Result<u32, String> {
        let detail = format!("session {session}: {}", short(&op.describe()));
        self.traced(name, detail, |this| {
            this.allowed(if op.writes() {
                Permission::SftpWrite
            } else {
                Permission::SftpRead
            })?;
            if this.open_session(session)?.kind != SessionKind::Ssh {
                return Err("files are only available on SSH sessions".into());
            }
            op.check()?;
            let request = this.next_request();
            this.effects.push(Effect::Sftp {
                request,
                session,
                op,
            });
            Ok(request)
        })
    }
}

impl sftp::Host for State {
    fn list(&mut self, session: u64, path: String) -> Result<u32, String> {
        self.sftp("sftp.list", session, SftpOp::List { path })
    }

    fn stat(&mut self, session: u64, path: String) -> Result<u32, String> {
        self.sftp("sftp.stat", session, SftpOp::Stat { path })
    }

    fn read(&mut self, session: u64, path: String) -> Result<u32, String> {
        self.sftp("sftp.read", session, SftpOp::Read { path })
    }

    fn write(&mut self, session: u64, path: String, data: Vec<u8>) -> Result<u32, String> {
        self.sftp("sftp.write", session, SftpOp::Write { path, data })
    }

    fn create_folder(&mut self, session: u64, path: String) -> Result<u32, String> {
        self.sftp("sftp.create-folder", session, SftpOp::CreateFolder { path })
    }

    fn rename(&mut self, session: u64, from: String, to: String) -> Result<u32, String> {
        self.sftp("sftp.rename", session, SftpOp::Rename { from, to })
    }

    fn remove(&mut self, session: u64, path: String) -> Result<u32, String> {
        self.sftp("sftp.remove", session, SftpOp::Remove { path })
    }

    fn set_permissions(&mut self, session: u64, path: String, mode: u32) -> Result<u32, String> {
        self.sftp(
            "sftp.set-permissions",
            session,
            SftpOp::SetPermissions { path, mode },
        )
    }
}

pub(crate) fn forward_rule(info: ForwardInfo) -> forwards::Rule {
    let rule = info.rule;
    forwards::Rule {
        id: info.id,
        host_id: rule.host_id,
        label: rule.label,
        kind: match rule.kind {
            ForwardKind::Local => forwards::Kind::Local,
            ForwardKind::Remote => forwards::Kind::Remote,
            ForwardKind::Dynamic => forwards::Kind::Dynamic,
        },
        bind_address: rule.bind_address,
        bind_port: rule.bind_port,
        target_host: rule.target_host,
        target_port: rule.target_port,
        autostart: info.autostart,
        state: match info.state {
            ForwardState::Stopped => forwards::State::Stopped,
            ForwardState::Starting => forwards::State::Starting,
            ForwardState::Listening(at) => forwards::State::Listening(at),
            ForwardState::Failed(why) => forwards::State::Failed(why),
        },
        bytes_in: info.bytes_in,
        bytes_out: info.bytes_out,
    }
}

impl State {
    fn switch_forward(&mut self, name: &str, rule: u64, on: bool) -> Result<u32, String> {
        self.traced(name, format!("rule {rule}"), |this| {
            this.allowed(Permission::Forwards)?;
            let request = this.next_request();
            this.effects
                .push(Effect::SwitchForward { request, rule, on });
            Ok(request)
        })
    }
}

impl forwards::Host for State {
    fn list(&mut self) -> Result<u32, String> {
        self.traced("forwards.list", String::new(), |this| {
            this.allowed(Permission::Forwards)?;
            let request = this.next_request();
            this.effects.push(Effect::ListForwards { request });
            Ok(request)
        })
    }

    fn start(&mut self, rule: u64) -> Result<u32, String> {
        self.switch_forward("forwards.start", rule, true)
    }

    fn stop(&mut self, rule: u64) -> Result<u32, String> {
        self.switch_forward("forwards.stop", rule, false)
    }

    fn create(&mut self, rule: forwards::NewRule) -> Result<u32, String> {
        let detail = format!("host {}: {}", rule.host_id, short(&rule.label));
        self.traced("forwards.create", detail, |this| {
            this.allowed(Permission::Forwards)?;
            let rule = NewForward {
                host_id: rule.host_id,
                label: rule.label,
                kind: match rule.kind {
                    forwards::Kind::Local => ForwardKind::Local,
                    forwards::Kind::Remote => ForwardKind::Remote,
                    forwards::Kind::Dynamic => ForwardKind::Dynamic,
                },
                bind_address: rule.bind_address,
                bind_port: rule.bind_port,
                target_host: rule.target_host,
                target_port: rule.target_port,
            };
            rule.check()?;
            let request = this.next_request();
            this.effects.push(Effect::CreateForward { request, rule });
            Ok(request)
        })
    }
}

pub(crate) fn snippet(s: SnippetInfo) -> snippets::Snippet {
    snippets::Snippet {
        id: s.id,
        name: s.name,
        body: s.body,
        tags: s.tags,
        folder: s.folder,
        mine: s.own,
    }
}

impl snippets::Host for State {
    fn list(&mut self) -> Result<u32, String> {
        self.traced("snippets.list", String::new(), |this| {
            this.allowed(Permission::SnippetsRead)?;
            let request = this.next_request();
            this.effects.push(Effect::ListSnippets { request });
            Ok(request)
        })
    }

    fn save(
        &mut self,
        id: Option<u64>,
        name: String,
        body: String,
        tags: Vec<String>,
    ) -> Result<u32, String> {
        self.traced("snippets.save", short(&name), |this| {
            this.allowed(Permission::SnippetsWrite)?;
            let draft = SnippetDraft {
                id,
                name,
                body,
                tags,
            };
            draft.check()?;
            let request = this.next_request();
            this.effects.push(Effect::SaveSnippet { request, draft });
            Ok(request)
        })
    }

    fn remove(&mut self, id: u64) -> Result<u32, String> {
        self.traced("snippets.remove", format!("snippet {id}"), |this| {
            this.allowed(Permission::SnippetsWrite)?;
            let request = this.next_request();
            this.effects.push(Effect::RemoveSnippet { request, id });
            Ok(request)
        })
    }
}

impl http::Host for State {
    fn fetch(&mut self, request: http::Request) -> Result<u32, String> {
        let detail = format!("{} {}", short(&request.method), short(&request.url));
        self.traced("http.fetch", detail, |this| {
            this.allowed(Permission::Network)?;
            let method = request.method.to_ascii_uppercase();
            if !crate::HTTP_METHODS.contains(&method.as_str()) {
                return Err(format!("method {method} is not allowed"));
            }
            let target = crate::allowed_url(&request.url, &this.ctx.network)?;
            if request.body.len() > crate::HTTP_BODY_MAX {
                return Err("a request body may be at most 1 MB".into());
            }
            if request
                .headers
                .iter()
                .any(|(k, v)| k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']))
            {
                return Err("a header name or value has a line break or colon".into());
            }
            let id = this.next_request();
            this.effects.push(Effect::Fetch {
                request: id,
                fetch: Fetch {
                    method,
                    url: request.url,
                    headers: request.headers,
                    body: request.body,
                    origin: (!target.listed).then(|| target.origin()),
                    pin: None,
                },
            });
            Ok(id)
        })
    }
}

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
}

impl secrets::Host for State {
    fn request_password(&mut self, host: u64, reason: String) -> Result<u32, String> {
        let detail = format!("host {host}: {}", short(&reason));
        self.traced("secrets.request-password", detail, |this| {
            this.allowed(Permission::SecretsRequest)?;
            if reason.trim().is_empty() {
                return Err("say why the password is needed".into());
            }
            let request = this.next_request();
            this.effects.push(Effect::RequestPassword {
                request,
                host,
                reason: reason.chars().take(300).collect(),
            });
            Ok(request)
        })
    }
}

impl appearance::Host for State {
    fn set_backdrop(&mut self, backdrop: appearance::Backdrop, opacity: f32) -> Result<(), String> {
        let detail = format!("{backdrop:?} {opacity}");
        self.traced("appearance.set-backdrop", detail, |this| {
            this.allowed(Permission::Appearance)?;
            let opacity = crate::plugin_opacity(opacity)?;
            let backdrop = match backdrop {
                appearance::Backdrop::Opaque => crate::Backdrop::Opaque,
                appearance::Backdrop::Transparent => crate::Backdrop::Transparent,
                appearance::Backdrop::Blurred => crate::Backdrop::Blurred,
                appearance::Backdrop::Mica => crate::Backdrop::Mica,
                appearance::Backdrop::MicaAlt => crate::Backdrop::MicaAlt,
            };
            this.effects.push(Effect::SetBackdrop { backdrop, opacity });
            Ok(())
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
        ui::Widget::Rows(rows) => Widget::Rows(
            rows.into_iter()
                .map(|r| Row {
                    id: r.id,
                    title: r.title,
                    detail: r.detail,
                    trailing: r.trailing,
                })
                .collect(),
        ),
        ui::Widget::Image(i) => Widget::Image(Image {
            path: i.path,
            width: i.width,
            height: i.height,
        }),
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
                    opens_panel: item.opens_panel.filter(|id| valid_panel_id(id)),
                }
            });
            this.effects.push(Effect::Status(slot, item));
            Ok(())
        })
    }

    fn set_panel(
        &mut self,
        id: String,
        title: String,
        widgets: Vec<ui::Widget>,
    ) -> Result<(), String> {
        let detail = format!("{id}: {} ({} widgets)", short(&title), widgets.len());
        self.traced("ui.set-panel", detail, |this| {
            this.allowed(Permission::Ui)?;
            if !valid_panel_id(&id) {
                return Err("panel ids are 1 to 32 lowercase letters, digits and dashes".into());
            }
            if !this.panels.contains(&id) && this.panels.len() >= PANELS_MAX {
                return Err("a plugin shows at most 4 panels; clear one first".into());
            }
            let (panel, cut) = clip_panel(Panel {
                id: id.clone(),
                title,
                widgets: widgets.into_iter().map(widget).collect(),
            });
            for w in &panel.widgets {
                if let Widget::Image(image) = w {
                    let root = this
                        .plugin_dir()
                        .ok_or_else(|| "images are unavailable here".to_string())?;
                    check_image(root, image)?;
                }
            }
            if cut {
                this.warn("panel cut to 200 widgets, 120 points per chart and 100 rows");
            }
            this.panels.insert(id.clone());
            this.effects.push(Effect::Panel(id, Some(panel)));
            Ok(())
        })
    }

    fn clear_panel(&mut self, id: String) {
        self.note("ui.clear-panel", id.clone());
        if self.allowed(Permission::Ui).is_ok() && self.panels.remove(&id) {
            self.effects.push(Effect::Panel(id, None));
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
