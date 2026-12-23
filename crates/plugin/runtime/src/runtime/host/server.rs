//! `sftp`, `forwards` and `snippets`.

use crate::runtime::bindings::hexa::plugin::{forwards, sftp, snippets};
use crate::runtime::{Effect, State};
use crate::{
    ForwardInfo, ForwardKind, ForwardState, NewForward, Permission, SessionKind, SftpEntry, SftpOp,
    SnippetDraft, SnippetInfo, short,
};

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
    pub(super) fn sftp(&mut self, name: &str, session: u64, op: SftpOp) -> Result<u32, String> {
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
    pub(super) fn switch_forward(
        &mut self,
        name: &str,
        rule: u64,
        on: bool,
    ) -> Result<u32, String> {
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
