//! `hosts` and `secrets`: the saved hosts, and one saved password.

use crate::runtime::bindings::hexa::plugin::{hosts, secrets};
use crate::runtime::{Effect, HostEntry, MAX_SYNC_ENTRIES, State};
use crate::{HostChange, HostEdit, Permission, short};

/// Field limits of the host form, which imported hosts must fit too.
pub(super) const LABEL_MAX: usize = 200;

pub(super) const ADDRESS_MAX: usize = 255;

pub(super) const USERNAME_MAX: usize = 64;

pub(super) const TAG_MAX: usize = 40;

pub(super) const TAGS_MAX: usize = 20;

/// `text` cut to `max` characters; sets `cut` when it was longer.
pub(super) fn clip(text: String, max: usize, cut: &mut bool) -> String {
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

    fn create(&mut self, host: hosts::HostChange) -> Result<u32, String> {
        self.edit_host("hosts.create", HostEdit::Create(host_change(host)))
    }

    fn update(&mut self, id: u64, change: hosts::HostChange) -> Result<u32, String> {
        self.edit_host("hosts.update", HostEdit::Update(id, host_change(change)))
    }

    fn remove(&mut self, id: u64) -> Result<u32, String> {
        self.edit_host("hosts.remove", HostEdit::Remove(id))
    }
}

pub(super) fn host_change(c: hosts::HostChange) -> HostChange {
    HostChange {
        label: c.label,
        address: c.address,
        port: c.port,
        username: c.username,
        group: c.group,
        tags: c.tags,
    }
}

impl State {
    pub(super) fn edit_host(&mut self, name: &str, edit: HostEdit) -> Result<u32, String> {
        let detail = match &edit {
            HostEdit::Create(change) => short(change.label.as_deref().unwrap_or("new host")),
            HostEdit::Update(id, _) | HostEdit::Remove(id) => format!("host {id}"),
        };
        self.traced(name, detail, |this| {
            this.allowed(Permission::HostsEdit)?;
            let edit = edit.check()?;
            let request = this.next_request();
            this.effects.push(Effect::EditHost { request, edit });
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
