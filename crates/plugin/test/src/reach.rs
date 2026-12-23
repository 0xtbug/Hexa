//! The harness's fakes for tabs, menus, highlights, opening sessions,
//! changing saved hosts, sockets and messages.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hexa_plugin_runtime::{
    Effect, Event, HostEdit, host_edited_event, menu_picked_event, message_event,
    session_close_done_event, session_open_done_event, socket_closed_event, socket_data_event,
    socket_opened_event,
};

use super::{
    FilePick, Harness, Highlight, MenuItem, MenuPick, MenuPlace, Panel, SavedHostInfo, SessionInfo,
    SessionKind, SocketData, next_session_id,
};

const DENIED: &str = "denied by the user";

/// A message the plugin sent: to whom (`None` for everyone), topic, data.
pub type SentMessage = (Option<String>, String, Vec<u8>);

#[derive(Default)]
pub(crate) struct Reach {
    tabs: BTreeMap<String, Panel>,
    /// Tabs the window shows.
    open_tabs: BTreeSet<String>,
    menu: Vec<MenuItem>,
    highlights: Vec<Highlight>,
    /// Sessions the plugin opened itself.
    opened: BTreeSet<u64>,
    /// Fake servers: URL prefix, and why connecting fails if it does.
    servers: Vec<(String, Option<String>)>,
    /// Open sockets and where they go.
    sockets: BTreeMap<u32, String>,
    sent: HashMap<u32, Vec<SocketData>>,
    messages: Vec<SentMessage>,
}

impl Harness {
    /// The plugin's tab with this id, open or not.
    pub fn tab(&self, id: &str) -> Option<Panel> {
        self.reach.tabs.get(id).cloned()
    }

    /// The ids of the tabs the window shows.
    pub fn open_tabs(&self) -> Vec<String> {
        self.reach.open_tabs.iter().cloned().collect()
    }

    /// The user closes one of the plugin's tabs.
    pub fn close_tab(&mut self, id: &str) {
        if self.reach.open_tabs.remove(id) {
            self.call(|i| i.call_event(Event::TabClosed(id.to_string())));
        }
    }

    /// The plugin's menu items and toolbar buttons.
    pub fn menu(&self) -> Vec<MenuItem> {
        self.reach.menu.clone()
    }

    /// The user picks a menu item; does nothing if the plugin has no such
    /// item in that menu.
    pub fn pick_menu(
        &mut self,
        id: &str,
        place: MenuPlace,
        host: Option<u64>,
        session: Option<u64>,
    ) {
        let known = |item: &MenuItem| item.id == id && item.place == place;
        if self.reach.menu.iter().any(known) {
            let pick = MenuPick {
                id: id.to_string(),
                place,
                host,
                session,
                files: Vec::new(),
            };
            self.call(|i| i.call_event(menu_picked_event(pick)));
        }
    }

    /// The user picks an `sftp` item on these files; `host` is the one the
    /// SFTP tab is connected to.
    pub fn pick_file_menu(&mut self, id: &str, host: Option<u64>, files: Vec<FilePick>) {
        let place = MenuPlace::Sftp;
        let known = |item: &MenuItem| item.id == id && item.place == place;
        if self.reach.menu.iter().any(known) {
            let pick = MenuPick {
                id: id.to_string(),
                place,
                host,
                session: None,
                files,
            };
            self.call(|i| i.call_event(menu_picked_event(pick)));
        }
    }

    /// What the plugin marks in terminals.
    pub fn highlights(&self) -> Vec<Highlight> {
        self.reach.highlights.clone()
    }

    /// The open sessions, with those the plugin opened.
    pub fn open_sessions(&self) -> Vec<SessionInfo> {
        self.sessions.clone()
    }

    /// The saved hosts as the plugin left them.
    pub fn hosts(&self) -> Vec<SavedHostInfo> {
        self.saved_hosts.clone()
    }

    /// Sockets to URLs starting with `prefix` open. When several rules
    /// match, the newest wins.
    pub fn on_socket(&mut self, prefix: &str) {
        self.reach.servers.push((prefix.to_string(), None));
    }

    /// Sockets to URLs starting with `prefix` fail with `message`.
    pub fn on_socket_error(&mut self, prefix: &str, message: &str) {
        self.reach
            .servers
            .push((prefix.to_string(), Some(message.to_string())));
    }

    /// The open sockets: id and URL.
    pub fn sockets(&self) -> Vec<(u32, String)> {
        let open = self.reach.sockets.iter();
        open.map(|(id, url)| (*id, url.clone())).collect()
    }

    /// Everything the plugin sent on a socket, in order.
    pub fn socket_sent(&self, socket: u32) -> Vec<SocketData> {
        self.reach.sent.get(&socket).cloned().unwrap_or_default()
    }

    /// The server sends `data` on an open socket.
    pub fn socket_receive(&mut self, socket: u32, data: SocketData) {
        if self.reach.sockets.contains_key(&socket) {
            self.call(|i| i.call_event(socket_data_event(socket, data)));
        }
    }

    /// The server closes the socket; `why` when it wasn't a normal close.
    pub fn socket_close(&mut self, socket: u32, why: Option<&str>) {
        if self.reach.sockets.remove(&socket).is_some() {
            let why = why.map(str::to_string);
            self.call(|i| i.call_event(socket_closed_event(socket, why)));
        }
    }

    /// The messages the plugin sent, in order.
    pub fn messages(&self) -> Vec<SentMessage> {
        self.reach.messages.clone()
    }

    /// The plugin `sender` sends it a message.
    pub fn receive_message(&mut self, sender: &str, topic: &str, data: &[u8]) {
        let event = message_event(sender.to_string(), topic.to_string(), data.to_vec());
        self.call(|i| i.call_event(event));
    }

    pub(crate) fn apply_reach(&mut self, effect: Effect) {
        match effect {
            Effect::Tab(id, Some(tab)) => {
                self.reach.tabs.insert(id, tab);
            }
            Effect::Tab(id, None) => {
                self.reach.tabs.remove(&id);
                self.reach.open_tabs.remove(&id);
            }
            Effect::OpenTab(id) => {
                self.reach.open_tabs.insert(id);
            }
            Effect::Menu(items) => self.reach.menu = items,
            Effect::Highlights(rules) => self.reach.highlights = rules,
            Effect::OpenSession { request, host } => {
                let result = self.open_session(host);
                self.answers.push(session_open_done_event(request, result));
            }
            Effect::CloseSession { request, session } => {
                let own = self.reach.opened.remove(&session) | self.close_own_terminal(session);
                let result = if own || self.approve {
                    self.sessions.retain(|s| s.id != session);
                    self.watched.retain(|s| *s != session);
                    self.active = self.active.filter(|s| *s != session);
                    self.push_sessions();
                    Ok(())
                } else {
                    Err(DENIED.to_string())
                };
                self.answers.push(session_close_done_event(request, result));
            }
            Effect::EditHost { request, edit } => {
                let result = self.edit_host(edit);
                self.answers.push(host_edited_event(request, result));
            }
            Effect::SocketConnect { socket, target } => {
                let server = self
                    .reach
                    .servers
                    .iter()
                    .rev()
                    .find(|(prefix, _)| target.url.starts_with(prefix.as_str()));
                let result = match server {
                    _ if !target.listed && !self.approve => {
                        Err(format!("the user denied access to {}", target.origin()))
                    }
                    None => Err(format!("no fake server for {} (on_socket)", target.url)),
                    Some((_, Some(why))) => Err(why.clone()),
                    Some((_, None)) => Ok(()),
                };
                if result.is_ok() {
                    self.reach.sockets.insert(socket, target.url);
                }
                self.answers.push(socket_opened_event(socket, result));
            }
            Effect::SocketSend { socket, data } => {
                self.reach.sent.entry(socket).or_default().push(data);
            }
            Effect::SocketClose { socket } => {
                self.reach.sockets.remove(&socket);
            }
            Effect::Message { to, topic, data } => self.reach.messages.push((to, topic, data)),
            other => self.apply_custom(other),
        }
    }

    fn open_session(&mut self, host: u64) -> Result<u64, String> {
        let label = self
            .saved_hosts
            .iter()
            .find(|h| h.id == host)
            .map(|h| h.label.clone())
            .ok_or_else(|| format!("no saved host {host}"))?;
        if !self.approve {
            return Err(DENIED.into());
        }
        let id = next_session_id();
        self.sessions.push(SessionInfo {
            id,
            kind: SessionKind::Ssh,
            host_id: i64::try_from(host).ok(),
            label,
            connected: true,
        });
        self.reach.opened.insert(id);
        self.push_sessions();
        Ok(id)
    }

    fn edit_host(&mut self, edit: HostEdit) -> Result<u64, String> {
        if self.vault_locked {
            return Err("the vault is locked".into());
        }
        let place = |hosts: &[SavedHostInfo], id: u64| {
            hosts
                .iter()
                .position(|h| h.id == id)
                .ok_or_else(|| format!("no saved host {id}"))
        };
        let (ix, change) = match edit {
            HostEdit::Remove(id) => {
                let ix = place(&self.saved_hosts, id)?;
                if !self.approve {
                    return Err(DENIED.into());
                }
                self.saved_hosts.remove(ix);
                return Ok(id);
            }
            HostEdit::Update(id, change) => {
                let ix = place(&self.saved_hosts, id)?;
                if !self.approve {
                    return Err(DENIED.into());
                }
                (ix, change)
            }
            HostEdit::Create(change) => {
                if !self.approve {
                    return Err(DENIED.into());
                }
                let id = self.saved_hosts.iter().map(|h| h.id).max().unwrap_or(0) + 1;
                self.saved_hosts.push(SavedHostInfo {
                    id,
                    label: change.address.clone().unwrap_or_default(),
                    address: String::new(),
                    port: 22,
                    username: None,
                    group: None,
                    tags: Vec::new(),
                });
                (self.saved_hosts.len() - 1, change)
            }
        };
        let host = &mut self.saved_hosts[ix];
        host.label = change.label.unwrap_or(host.label.clone());
        host.address = change.address.unwrap_or(host.address.clone());
        host.port = change.port.unwrap_or(host.port);
        host.tags = change.tags.unwrap_or(host.tags.clone());
        if let Some(name) = change.username {
            host.username = Some(name).filter(|n| !n.is_empty());
        }
        if let Some(name) = change.group {
            host.group = Some(name).filter(|n| !n.is_empty());
        }
        Ok(host.id)
    }
}
