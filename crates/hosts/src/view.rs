use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, WindowExt as _,
    h_flex, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_store::{Group, Host, Store};
use hexa_theme::ui;
use hexa_vault::{Vault, VaultEvent};

use crate::form::{GroupForm, HostForm, group_path};
use crate::import::{self, ImportedHost};
use crate::{QuickConnect, fuzzy_match, host_color, ssh_config};

/// Where hosts can be imported from (PRD H-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportSource {
    SshConfig,
    Putty,
    Csv,
}

impl ImportSource {
    pub const ALL: [Self; 3] = [Self::SshConfig, Self::Putty, Self::Csv];

    pub fn label(self) -> &'static str {
        match self {
            Self::SshConfig => hexa_i18n::t("From ~/.ssh/config", "Dari ~/.ssh/config"),
            Self::Putty => hexa_i18n::t("From PuTTY sessions", "Dari sesi PuTTY"),
            Self::Csv => hexa_i18n::t("From a CSV file…", "Dari file CSV…"),
        }
    }

    /// The entry in the "new" menu.
    pub fn menu_label(self) -> &'static str {
        match self {
            Self::SshConfig => {
                hexa_i18n::t("Import from ~/.ssh/config", "Impor dari ~/.ssh/config")
            }
            Self::Putty => hexa_i18n::t("Import from PuTTY sessions", "Impor dari sesi PuTTY"),
            Self::Csv => hexa_i18n::t("Import from a CSV file…", "Impor dari file CSV…"),
        }
    }
}

#[derive(Clone, Debug)]
pub enum HostsEvent {
    Connect(i64),
    /// A login typed into the search bar, not saved as a host.
    QuickConnect(QuickConnect),
    OpenSftp(i64),
    OpenLocalTerminal,
    /// Open a serial console (COM port).
    OpenSerial,
    /// The picked card changed; `None` when none is.
    Selected(Option<i64>),
    /// One of [`HostsView::set_extra_items`] was picked on a host.
    Extra {
        host: i64,
        owner: String,
        item: String,
    },
}

/// An item someone else, such as a plugin, adds to a host's menu.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtraItem {
    pub label: SharedString,
    /// Whose it is, and what they call it.
    pub owner: String,
    pub id: String,
}

/// The order hosts are listed in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SortBy {
    NameAsc,
    NameDesc,
    Newest,
    Oldest,
}

impl SortBy {
    const ALL: [SortBy; 4] = [
        SortBy::NameAsc,
        SortBy::NameDesc,
        SortBy::Newest,
        SortBy::Oldest,
    ];

    fn label(self) -> &'static str {
        match self {
            SortBy::NameAsc => hexa_i18n::t("Name A-Z", "Nama A-Z"),
            SortBy::NameDesc => hexa_i18n::t("Name Z-A", "Nama Z-A"),
            SortBy::Newest => hexa_i18n::t("Newest first", "Terbaru dulu"),
            SortBy::Oldest => hexa_i18n::t("Oldest first", "Terlama dulu"),
        }
    }
}

enum Editor {
    Host {
        form: Entity<HostForm>,
        is_new: bool,
    },
    Group {
        form: Entity<GroupForm>,
        is_new: bool,
    },
}

pub struct HostsView {
    /// The open host or group editor, shown as a panel on the right.
    editor: Option<Editor>,
    /// The group being browsed; `None` is the top level.
    group: Option<i64>,
    selected: Option<i64>,
    list_mode: bool,
    /// Only hosts with this tag, from every group.
    tag: Option<String>,
    sort: SortBy,
    store: Rc<Store>,
    vault: Entity<Vault>,
    search: Entity<InputState>,
    hosts: Vec<Host>,
    groups: Vec<Group>,
    focus_handle: FocusHandle,
    extra_items: Rc<Vec<ExtraItem>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HostsEvent> for HostsView {}

impl Focusable for HostsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HostsView {
    pub fn new(
        store: Rc<Store>,
        vault: Entity<Vault>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(hexa_i18n::t(
                "Find a host or ssh user@hostname…",
                "Cari host atau ketik ssh user@alamat…",
            ))
        });
        let subscriptions = vec![
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit_search(cx),
                _ => {}
            }),
            cx.subscribe(&vault, |_, _, _: &VaultEvent, cx| cx.notify()),
        ];
        let mut this = Self {
            editor: None,
            group: None,
            selected: None,
            list_mode: false,
            tag: None,
            sort: SortBy::NameAsc,
            store,
            vault,
            search,
            hosts: Vec::new(),
            groups: Vec::new(),
            focus_handle: cx.focus_handle(),
            extra_items: Rc::default(),
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.hosts = self.store.hosts().unwrap_or_default();
        self.groups = self.store.groups().unwrap_or_default();
        cx.notify();
    }

    pub fn search_focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }

    /// Opens the editor for a saved host, as from its Edit button.
    pub fn edit_host_by_id(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(host) = self.store.host(id).ok().flatten() {
            self.edit_host(host, window, cx);
        }
    }

    fn edit_host(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let vault = self.vault.clone();
        let is_new = host.id == 0;
        let form = cx.new(|cx| HostForm::new(store, &vault, host, window, cx));
        let focus = form.read(cx).first_field(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        self.editor = Some(Editor::Host { form, is_new });
        cx.notify();
    }

    fn edit_group(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let vault = self.vault.clone();
        let is_new = group.id == 0;
        let form = cx.new(|cx| GroupForm::new(store, &vault, group, window, cx));
        let focus = form.read(cx).first_field(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        self.editor = Some(Editor::Group { form, is_new });
        cx.notify();
    }

    fn save_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_editor_then(window, cx);
    }

    /// Saves the open editor; for a host, returns its id.
    fn save_editor_then(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<i64> {
        let (saved, host_id) = match &self.editor {
            Some(Editor::Host { form, .. }) => {
                let host = form.update(cx, |f, cx| f.submit(cx));
                (host.is_some(), host.map(|h| h.id))
            }
            Some(Editor::Group { form, .. }) => (form.update(cx, |f, cx| f.submit(cx)), None),
            None => return None,
        };
        if saved {
            self.editor = None;
            self.reload(cx);
            window.push_notification(
                Notification::success(hexa_i18n::t("Saved", "Tersimpan")),
                cx,
            );
        }
        host_id
    }

    /// Saves the host being edited and connects to it.
    fn save_and_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.save_editor_then(window, cx) {
            cx.emit(HostsEvent::Connect(id));
        }
    }

    /// A copy of the host being edited, opened in the editor.
    fn duplicate_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Editor::Host { form, .. }) = &self.editor else {
            return;
        };
        let Some(host) = form.update(cx, |f, cx| f.submit(cx)) else {
            return;
        };
        let mut copy = host.clone();
        copy.id = 0;
        copy.label = hexa_i18n::tf!("{} (copy)", "{} (salinan)", host.label);
        if self.store.save_host(&mut copy).is_ok() {
            self.reload(cx);
            self.edit_host(copy, window, cx);
        }
    }

    fn editing_host(&self, cx: &App) -> Option<Host> {
        match &self.editor {
            Some(Editor::Host {
                form,
                is_new: false,
            }) => Some(form.read(cx).host().clone()),
            _ => None,
        }
    }

    /// Items to add to every host's menu.
    pub fn set_extra_items(&mut self, items: Vec<ExtraItem>, cx: &mut Context<Self>) {
        if *self.extra_items != items {
            self.extra_items = Rc::new(items);
            cx.notify();
        }
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        cx.notify();
    }

    fn confirm_delete_host(&self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        let title: SharedString =
            hexa_i18n::tf!("Delete \"{}\"?", "Hapus \"{}\"?", host.label).into();
        let id = host.id;
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let this = this.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .description(hexa_i18n::t(
                    "The host is removed from the list. Its keychain identity stays.",
                    "Host dihapus dari daftar. Identitas di Vault tidak ikut terhapus.",
                ))
                .confirm()
                .cancel_text(hexa_i18n::t("Cancel", "Batal"))
                .ok_text(hexa_i18n::t("Delete", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        let _ = this.store.delete_host(id);
                        if this.editing_host(cx).is_some_and(|h| h.id == id) {
                            this.editor = None;
                        }
                        this.reload(cx);
                    });
                    true
                })
        });
    }

    fn confirm_delete_group(&self, group: &Group, window: &mut Window, cx: &mut Context<Self>) {
        let title: SharedString =
            hexa_i18n::tf!("Delete group \"{}\"?", "Hapus grup \"{}\"?", group.name).into();
        let id = group.id;
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let this = this.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .description(hexa_i18n::t(
                    "Its hosts and subgroups move to the top level.",
                    "Host dan subgrup di dalamnya pindah ke tingkat teratas.",
                ))
                .confirm()
                .cancel_text(hexa_i18n::t("Cancel", "Batal"))
                .ok_text(hexa_i18n::t("Delete", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        let _ = this.store.delete_group(id);
                        this.reload(cx);
                    });
                    true
                })
        });
    }

    fn import_ssh_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = dirs_home().map(|h| h.join(".ssh").join("config")) else {
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => {
                window.push_notification(
                    Notification::warning(hexa_i18n::tf!(
                        "{} not found",
                        "{} tidak ditemukan",
                        path.display()
                    )),
                    cx,
                );
                return;
            }
        };
        let entries = ssh_config::parse(&text)
            .into_iter()
            .map(|entry| ImportedHost {
                address: entry.address().to_string(),
                label: entry.alias,
                port: entry.port,
                username: entry.user,
                ..Default::default()
            })
            .collect();
        self.save_imported(entries, "~/.ssh/config", window, cx);
    }

    fn import_putty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match import::putty_sessions() {
            Ok(entries) => self.save_imported(
                entries,
                hexa_i18n::t("PuTTY sessions", "sesi PuTTY"),
                window,
                cx,
            ),
            Err(err) => window.push_notification(Notification::warning(err.to_string()), cx),
        }
    }

    fn import_csv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(hexa_i18n::t("Import", "Impor").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match paths.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(err)) => {
                    _ = this.update_in(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::error(hexa_i18n::tf!(
                                "Could not open the file picker: {err}",
                                "Pemilih file gagal dibuka: {err}"
                            )),
                            cx,
                        )
                    });
                    return;
                }
                _ => return,
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let parsed = std::fs::read_to_string(&path)
                .map_err(|e| {
                    hexa_i18n::tf!(
                        "Could not read {}: {e}",
                        "{} tidak bisa dibaca: {e}",
                        path.display()
                    )
                })
                .and_then(|text| import::parse_csv(&text));
            _ = this.update_in(cx, |this, window, cx| match parsed {
                Ok(entries) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "CSV".into());
                    this.save_imported(entries, &name, window, cx)
                }
                Err(err) => window.push_notification(Notification::error(err), cx),
            });
        })
        .detach();
    }

    /// Saves imported hosts, skipping labels that already exist and putting
    /// each in its named top-level group (created when missing).
    fn save_imported(
        &mut self,
        entries: Vec<ImportedHost>,
        source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut existing: Vec<String> = self.hosts.iter().map(|h| h.label.clone()).collect();
        let mut groups = self.groups.clone();
        let mut added = 0;
        let mut skipped = 0;
        for entry in entries {
            if existing.contains(&entry.label) {
                skipped += 1;
                continue;
            }
            let group_id = entry.group.as_ref().and_then(|name| {
                if let Some(group) = groups
                    .iter()
                    .find(|g| g.parent_id.is_none() && &g.name == name)
                {
                    return Some(group.id);
                }
                let mut group = Group {
                    name: name.clone(),
                    ..Default::default()
                };
                self.store.save_group(&mut group).ok()?;
                let id = group.id;
                groups.push(group);
                Some(id)
            });
            let mut host = Host {
                label: entry.label.clone(),
                address: entry.address,
                port: entry.port.unwrap_or(22),
                username: entry.username,
                group_id,
                tags: entry.tags,
                ..Default::default()
            };
            if self.store.save_host(&mut host).is_ok() {
                existing.push(entry.label);
                added += 1;
            }
        }
        self.reload(cx);
        let message = match (added, skipped) {
            (0, 0) => hexa_i18n::tf!("No hosts in {source}", "Tidak ada host di {source}"),
            (a, 0) => hexa_i18n::tf!(
                "Imported {a} hosts from {source}",
                "{a} host diimpor dari {source}"
            ),
            (a, s) => hexa_i18n::tf!(
                "Imported {a} hosts from {source}, {s} already existed",
                "{a} host diimpor dari {source}, {s} sudah ada"
            ),
        };
        window.push_notification(Notification::success(message), cx);
    }

    /// Opens the import choices (from the command palette).
    pub fn import(&mut self, source: ImportSource, window: &mut Window, cx: &mut Context<Self>) {
        match source {
            ImportSource::SshConfig => self.import_ssh_config(window, cx),
            ImportSource::Putty => self.import_putty(window, cx),
            ImportSource::Csv => self.import_csv(window, cx),
        }
    }

    fn host_subtitle(&self, host: &Host, cx: &App) -> String {
        let (username, identity) = self.store.effective_login(host).unwrap_or_default();
        let identity = identity.and_then(|id| self.vault.read(cx).identity(id));
        let username = username.or_else(|| identity.as_ref().and_then(|i| i.username.clone()));
        std::iter::once("ssh".to_string())
            .chain(username)
            .chain(host.tags.iter().cloned())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn render_host(&self, host: &Host, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = host.id;
        let tile = host_color(&host.color, &theme).unwrap_or(theme.info);
        let for_edit = host.clone();
        let for_menu = host.clone();
        let extra = self.extra_items.clone();
        let this = cx.entity().downgrade();
        let group: SharedString = format!("host-card-{id}").into();
        let selected = self.selected == Some(id);
        // The OS logo once a connection found it, like Termius.
        let tile = if host.os.is_empty() {
            ui::tile(tile, IconName::Server, &theme).into_any_element()
        } else {
            hexa_theme::os::host_tile(&host.os, rems(2.25), cx).into_any_element()
        };
        ui::card_with(
            ("host", id as u64),
            group.clone(),
            tile,
            host.label.clone(),
            self.host_subtitle(host, cx),
            cx,
        )
        .when(selected, |this| this.border_color(theme.ring))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            this.selected = Some(id);
            cx.emit(HostsEvent::Selected(Some(id)));
            if event.click_count() >= 2 {
                cx.emit(HostsEvent::Connect(id));
            }
            cx.notify();
        }))
        .child(edit_button(
            ("edit-host", id as u64),
            group,
            cx.listener(move |this, _, window, cx| this.edit_host(for_edit.clone(), window, cx)),
        ))
        .context_menu(move |menu, _, _| {
            let edit = for_menu.clone();
            let delete = for_menu.clone();
            menu.item(menu_item(
                &this,
                hexa_i18n::t("Connect", "Konek"),
                move |_, _, cx| cx.emit(HostsEvent::Connect(id)),
            ))
            .item(menu_item(
                &this,
                hexa_i18n::t("Open SFTP", "Buka SFTP"),
                move |_, _, cx| cx.emit(HostsEvent::OpenSftp(id)),
            ))
            .separator()
            .item(menu_item(&this, "Edit", move |this, window, cx| {
                this.edit_host(edit.clone(), window, cx)
            }))
            .item(menu_item(
                &this,
                hexa_i18n::t("Delete", "Hapus"),
                move |this, window, cx| this.confirm_delete_host(&delete, window, cx),
            ))
            .when(!extra.is_empty(), |menu| {
                extra.iter().fold(menu.separator(), |menu, item| {
                    let (owner, picked) = (item.owner.clone(), item.id.clone());
                    menu.item(menu_item(&this, item.label.clone(), move |_, _, cx| {
                        cx.emit(HostsEvent::Extra {
                            host: id,
                            owner: owner.clone(),
                            item: picked.clone(),
                        })
                    }))
                })
            })
        })
        .into_any_element()
    }

    fn render_group(&self, group: &Group, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let id = group.id;
        let for_edit = group.clone();
        let for_menu = group.clone();
        let this = cx.entity().downgrade();
        let hover: SharedString = format!("group-card-{id}").into();
        ui::card(
            ("group", id as u64),
            hover.clone(),
            (IconName::LayoutGrid, None),
            group.name.clone(),
            hexa_i18n::tf!("{count} hosts", "{count} host"),
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.group = Some(id);
            this.selected = None;
            cx.emit(HostsEvent::Selected(None));
            cx.notify();
        }))
        .child(edit_button(
            ("edit-group", id as u64),
            hover,
            cx.listener(move |this, _, window, cx| this.edit_group(for_edit.clone(), window, cx)),
        ))
        .context_menu(move |menu, _, _| {
            let edit = for_menu.clone();
            let delete = for_menu.clone();
            menu.item(menu_item(
                &this,
                hexa_i18n::t("New host in this group", "Host baru di grup ini"),
                move |this, window, cx| {
                    let host = Host {
                        group_id: Some(id),
                        ..Default::default()
                    };
                    this.edit_host(host, window, cx)
                },
            ))
            .separator()
            .item(menu_item(
                &this,
                hexa_i18n::t("Edit group", "Edit grup"),
                move |this, window, cx| this.edit_group(edit.clone(), window, cx),
            ))
            .item(menu_item(
                &this,
                hexa_i18n::t("Delete group", "Hapus grup"),
                move |this, window, cx| this.confirm_delete_group(&delete, window, cx),
            ))
        })
        .into_any_element()
    }

    fn matches(&self, host: &Host, query: &str) -> bool {
        if query.trim().is_empty() {
            return true;
        }
        let group = host
            .group_id
            .map(|id| group_path(&self.groups, id))
            .unwrap_or_default();
        let haystack = format!(
            "{} {} {} {} {}",
            host.label,
            host.address,
            host.username.as_deref().unwrap_or(""),
            host.tags.join(" "),
            group
        );
        // Every word must match somewhere, so "prod api" narrows twice.
        query
            .split_whitespace()
            .all(|word| fuzzy_match(word, &haystack))
    }

    /// Hosts in a group and the groups below it, counted for its card.
    fn count_in(&self, group: i64) -> usize {
        let mut ids = vec![group];
        let mut ix = 0;
        while ix < ids.len() {
            let parent = ids[ix];
            ids.extend(
                self.groups
                    .iter()
                    .filter(|g| g.parent_id == Some(parent) && !ids.contains(&g.id))
                    .map(|g| g.id)
                    .collect::<Vec<_>>(),
            );
            ix += 1;
        }
        self.hosts
            .iter()
            .filter(|h| h.group_id.is_some_and(|g| ids.contains(&g)))
            .count()
    }

    /// The hosts shown: everything that matches while searching, otherwise
    /// the ones directly in the open group.
    fn visible_hosts(&self, query: &str) -> Vec<&Host> {
        let searching = !query.trim().is_empty();
        let mut hosts: Vec<&Host> = self
            .hosts
            .iter()
            .filter(|h| match &self.tag {
                Some(tag) => h.tags.contains(tag),
                None => true,
            })
            .filter(|h| {
                if searching {
                    self.matches(h, query)
                } else {
                    // At the top every host shows, grouped or not; inside a
                    // group, only its own.
                    self.tag.is_some() || self.group.is_none() || h.group_id == self.group
                }
            })
            .collect();
        match self.sort {
            SortBy::NameAsc => hosts.sort_by_key(|h| h.label.to_lowercase()),
            SortBy::NameDesc => hosts.sort_by_key(|h| std::cmp::Reverse(h.label.to_lowercase())),
            SortBy::Newest => hosts.sort_by_key(|h| std::cmp::Reverse(h.id)),
            SortBy::Oldest => hosts.sort_by_key(|h| h.id),
        }
        hosts
    }

    /// Every tag in use, for the tag filter.
    fn all_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self
            .hosts
            .iter()
            .flat_map(|h| h.tags.iter().cloned())
            .collect();
        tags.sort_by_key(|t| t.to_lowercase());
        tags.dedup();
        tags
    }

    fn quick_connect(&self, cx: &App) -> Option<QuickConnect> {
        QuickConnect::parse(&self.search.read(cx).value())
    }

    /// Enter in the search bar: connect to a typed login, or to the only
    /// host that matches.
    fn submit_search(&mut self, cx: &mut Context<Self>) {
        if let Some(login) = self.quick_connect(cx) {
            cx.emit(HostsEvent::QuickConnect(login));
            return;
        }
        let query = self.search.read(cx).value().to_string();
        if query.trim().is_empty() {
            return;
        }
        if let [host] = self.visible_hosts(&query).as_slice() {
            cx.emit(HostsEvent::Connect(host.id));
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let can_connect = self.quick_connect(cx).is_some();
        let this = cx.entity().downgrade();
        let list_mode = self.list_mode;
        v_flex()
            .flex_shrink_0()
            .bg(theme.secondary)
            .px_3()
            .pt_2()
            .gap_1()
            .child(
                h_flex()
                    .h(rems(2.25))
                    .pl_1()
                    .pr_1()
                    .gap_2()
                    .items_center()
                    .rounded(theme.radius_lg)
                    .bg(theme.muted)
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.search).appearance(false)),
                    )
                    .child(
                        Button::new("quick-connect")
                            .small()
                            .when(can_connect, |b| b.primary())
                            .when(!can_connect, |b| b.ghost())
                            .disabled(!can_connect)
                            .label(hexa_i18n::t("Connect", "Konek"))
                            .on_click(cx.listener(|this, _, _, cx| this.submit_search(cx))),
                    ),
            )
            .child(
                h_flex()
                    .h(rems(3.))
                    .gap_2()
                    .items_center()
                    .child(
                        ui::pill(cx)
                            .child(
                                Button::new("new-host")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Plus)
                                    .label(hexa_i18n::t("New host", "Host baru"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let host = Host {
                                            group_id: this.group,
                                            ..Default::default()
                                        };
                                        this.edit_host(host, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("new-menu")
                                    .small()
                                    .ghost()
                                    .icon(IconName::ChevronDown)
                                    .accessibility_label(hexa_i18n::t("More", "Tambah lainnya"))
                                    .dropdown_menu(move |menu, _, _| {
                                        let menu = menu.item(menu_item(
                                            &this,
                                            hexa_i18n::t("New group", "Grup baru"),
                                            |this, window, cx| {
                                                let group = Group {
                                                    parent_id: this.group,
                                                    ..Default::default()
                                                };
                                                this.edit_group(group, window, cx)
                                            },
                                        ));
                                        ImportSource::ALL.iter().fold(
                                            menu.separator(),
                                            |menu, source| {
                                                let source = *source;
                                                menu.item(menu_item(
                                                    &this,
                                                    source.menu_label(),
                                                    move |this, window, cx| {
                                                        this.import(source, window, cx)
                                                    },
                                                ))
                                            },
                                        )
                                    }),
                            ),
                    )
                    .child(
                        Button::new("local-terminal")
                            .small()
                            .ghost()
                            .icon(IconName::SquareTerminal)
                            .label("Terminal")
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(HostsEvent::OpenLocalTerminal)),
                            ),
                    )
                    .child(
                        Button::new("serial")
                            .small()
                            .ghost()
                            .icon(IconName::Usb)
                            .label("Serial")
                            .tooltip(hexa_i18n::t(
                                "Open a serial console (COM port)",
                                "Buka konsol serial (port COM)",
                            ))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(HostsEvent::OpenSerial))),
                    )
                    .child(div().flex_1())
                    .child({
                        let this = cx.entity().downgrade();
                        let tags = self.all_tags();
                        let current = self.tag.clone();
                        Button::new("tag-filter")
                            .small()
                            .ghost()
                            .icon(IconName::Tags)
                            .when_some(current.clone(), |b, tag| b.label(tag).selected(true))
                            .tooltip(hexa_i18n::t("Filter by tag", "Saring menurut tag"))
                            .accessibility_label(hexa_i18n::t(
                                "Filter by tag",
                                "Saring menurut tag",
                            ))
                            .dropdown_menu(move |menu, _, _| {
                                let menu = menu
                                    .item(
                                        menu_item(
                                            &this,
                                            hexa_i18n::t("All hosts", "Semua host"),
                                            |this, _, cx| {
                                                this.tag = None;
                                                cx.notify();
                                            },
                                        )
                                        .checked(current.is_none()),
                                    )
                                    .separator();
                                if tags.is_empty() {
                                    return menu.item(
                                        PopupMenuItem::new(hexa_i18n::t(
                                            "No tags yet: add them in a host's General card",
                                            "Belum ada tag: tambahkan di kartu Umum sebuah host",
                                        ))
                                        .disabled(true),
                                    );
                                }
                                tags.iter().fold(menu, |menu, tag| {
                                    let pick = tag.clone();
                                    menu.item(
                                        menu_item(&this, tag.clone(), move |this, _, cx| {
                                            this.tag = Some(pick.clone());
                                            cx.notify();
                                        })
                                        .checked(current.as_ref() == Some(tag)),
                                    )
                                })
                            })
                    })
                    .child({
                        let this = cx.entity().downgrade();
                        let sort = self.sort;
                        Button::new("sort")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowUpDown)
                            .tooltip(hexa_i18n::t("Sort", "Urutkan"))
                            .accessibility_label(hexa_i18n::t("Sort", "Urutkan"))
                            .dropdown_menu(move |menu, _, _| {
                                SortBy::ALL.iter().fold(menu, |menu, by| {
                                    let by = *by;
                                    menu.item(
                                        menu_item(&this, by.label(), move |this, _, cx| {
                                            this.sort = by;
                                            cx.notify();
                                        })
                                        .checked(sort == by),
                                    )
                                })
                            })
                    })
                    .child(
                        Button::new("view-mode")
                            .small()
                            .ghost()
                            .icon(if list_mode {
                                IconName::LayoutGrid
                            } else {
                                IconName::List
                            })
                            .tooltip(if list_mode {
                                hexa_i18n::t("Grid view", "Tampilan grid")
                            } else {
                                hexa_i18n::t("List view", "Tampilan daftar")
                            })
                            .accessibility_label(if list_mode {
                                hexa_i18n::t("Grid view", "Tampilan grid")
                            } else {
                                hexa_i18n::t("List view", "Tampilan daftar")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.list_mode = !this.list_mode;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        let theme = cx.theme().clone();
        let editing = self.editing_host(cx);
        let is_host = matches!(editor, Editor::Host { .. });
        let (title, body): (&str, AnyView) = match editor {
            Editor::Host { form, is_new } => (
                if *is_new {
                    hexa_i18n::t("New host", "Host baru")
                } else {
                    hexa_i18n::t("Edit host", "Edit host")
                },
                form.clone().into(),
            ),
            Editor::Group { form, is_new } => (
                if *is_new {
                    hexa_i18n::t("New group", "Grup baru")
                } else {
                    hexa_i18n::t("Edit group", "Edit grup")
                },
                form.clone().into(),
            ),
        };
        Some(
            v_flex()
                .id("host-editor")
                .w(rems(24.))
                .h_full()
                .flex_shrink_0()
                .bg(theme.sidebar)
                .border_l_1()
                .border_color(theme.sidebar_border)
                .child(
                    h_flex()
                        .h(rems(3.25))
                        .px_4()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .when(editing.is_some(), |this| {
                            let view = cx.entity().downgrade();
                            this.child(
                                Button::new("editor-menu")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Ellipsis)
                                    .accessibility_label(hexa_i18n::t("More", "Lainnya"))
                                    .dropdown_menu(move |menu, _, _| {
                                        menu.item(menu_item(
                                            &view,
                                            hexa_i18n::t("Connect", "Hubungkan"),
                                            |this, window, cx| this.save_and_connect(window, cx),
                                        ))
                                        .item(menu_item(
                                            &view,
                                            hexa_i18n::t("Duplicate", "Duplikat"),
                                            |this, window, cx| this.duplicate_editing(window, cx),
                                        ))
                                        .separator()
                                        .item(menu_item(
                                            &view,
                                            hexa_i18n::t("Remove", "Hapus"),
                                            |this, window, cx| {
                                                if let Some(host) = this.editing_host(cx) {
                                                    this.confirm_delete_host(&host, window, cx);
                                                }
                                            },
                                        ))
                                    }),
                            )
                        })
                        .child(
                            Button::new("close-editor")
                                .ghost()
                                .small()
                                .icon(IconName::PanelRightClose)
                                .tooltip(hexa_i18n::t("Close", "Tutup"))
                                .accessibility_label(hexa_i18n::t("Close", "Tutup"))
                                .on_click(cx.listener(|this, _, _, cx| this.close_editor(cx))),
                        ),
                )
                .child(
                    div()
                        .id("host-editor-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .px_4()
                        .pb_4()
                        .child(body),
                )
                .child(
                    h_flex()
                        .p_3()
                        .gap_2()
                        .child(
                            Button::new("save-editor")
                                .flex_1()
                                .when(is_host, |b| b.outline())
                                .when(!is_host, |b| b.primary())
                                .label(hexa_i18n::t("Save", "Simpan"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.save_editor(window, cx)),
                                ),
                        )
                        .when(is_host, |this| {
                            this.child(
                                Button::new("connect-editor")
                                    .flex_1()
                                    .primary()
                                    .icon(IconName::Play)
                                    .label(hexa_i18n::t("Connect", "Hubungkan"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_and_connect(window, cx)
                                    })),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}

/// A menu entry that runs `f` on the hosts view after the menu has closed
/// (a system file dialog opened mid-click does not show).
fn menu_item(
    this: &WeakEntity<HostsView>,
    label: impl Into<SharedString>,
    f: impl Fn(&mut HostsView, &mut Window, &mut Context<HostsView>) + 'static,
) -> PopupMenuItem {
    let this = this.clone();
    let f = Rc::new(f);
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let this = this.clone();
        let f = f.clone();
        window.defer(cx, move |window, cx| {
            _ = this.update(cx, |this, cx| f(this, window, cx));
        });
    })
}

/// The pencil that shows on a card while the pointer is over it.
fn edit_button(
    id: impl Into<ElementId>,
    group: SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .invisible()
        .group_hover(group, |this| this.visible())
        .child(
            Button::new(id)
                .ghost()
                .small()
                .icon(IconName::Pencil)
                .tooltip("Edit")
                .accessibility_label("Edit")
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    on_click(event, window, cx)
                }),
        )
}

fn dirs_home() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(Into::into)
}

impl Render for HostsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self.search.read(cx).value().to_string();
        let searching = !query.trim().is_empty();

        // Cards keep a readable width: as many columns as fit beside the
        // sidebar and the editor.
        let rem = window.rem_size();
        let mut available = window.viewport_size().width - rems(14.).to_pixels(rem);
        if self.editor.is_some() {
            available -= rems(22.).to_pixels(rem);
        }
        let columns = if self.list_mode {
            1
        } else {
            ((available / rems(18.).to_pixels(rem)).floor() as u16).clamp(1, 6)
        };

        let groups: Vec<AnyElement> = if searching || self.tag.is_some() {
            Vec::new()
        } else {
            let mut groups: Vec<&Group> = self
                .groups
                .iter()
                .filter(|g| g.parent_id == self.group)
                .collect();
            groups.sort_by_key(|g| g.name.to_lowercase());
            groups
                .into_iter()
                .map(|g| self.render_group(g, self.count_in(g.id), cx))
                .collect()
        };
        let visible = self.visible_hosts(&query);
        let no_match = (searching || self.tag.is_some()) && visible.is_empty();
        let hosts: Vec<AnyElement> = visible
            .into_iter()
            .map(|h| self.render_host(h, cx))
            .collect();
        let empty = self.hosts.is_empty() && self.groups.is_empty();
        let path: Option<SharedString> = self.group.map(|id| group_path(&self.groups, id).into());
        let no_match_text = if !searching {
            hexa_i18n::t("No hosts have this tag", "Tidak ada host dengan tag ini").to_string()
        } else if self.quick_connect(cx).is_some() {
            hexa_i18n::t(
                "Press Enter or Connect to connect to this address",
                "Tekan Enter atau Konek untuk menyambung ke alamat ini",
            )
            .to_string()
        } else {
            hexa_i18n::tf!(
                "No hosts match \"{query}\"",
                "Tidak ada host yang cocok dengan \"{query}\""
            )
        };

        let heading = |text: &'static str| {
            div()
                .pb_3()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let grid = |items: Vec<AnyElement>| div().grid().grid_cols(columns).gap_3().children(items);

        h_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_header(cx))
                    .child(
                        v_flex()
                            .id("host-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .px_7()
                            .py_6()
                            .gap_8()
                            .when_some(path, |this, path| {
                                this.child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .text_sm()
                                        .child(
                                            Button::new("up-group")
                                                .ghost()
                                                .small()
                                                .icon(IconName::ChevronLeft)
                                                .label(hexa_i18n::t("Back", "Kembali"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.group = this
                                                        .group
                                                        .and_then(|id| this.groups.iter().find(|g| g.id == id))
                                                        .and_then(|g| g.parent_id);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(path)),
                                )
                            })
                            .when(empty, |this| {
                                this.child(
                                    v_flex()
                                        .flex_1()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .p_8()
                                        .child(
                                            div()
                                                .size_12()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(theme.radius_lg)
                                                .bg(theme.secondary)
                                                .child(Icon::new(IconName::Server)),
                                        )
                                        .child(
                                            div()
                                                .pt_2()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(hexa_i18n::t("Add your first host", "Tambahkan host pertama")),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(theme.muted_foreground)
                                                .child(hexa_i18n::t("Click New host, or import from ~/.ssh/config, PuTTY, or CSV.", "Klik Host baru, atau impor dari ~/.ssh/config, PuTTY, atau CSV.")),
                                        ),
                                )
                            })
                            .when(!groups.is_empty(), |this| {
                                this.child(v_flex().child(heading("Groups")).child(grid(groups)))
                            })
                            .when(!hosts.is_empty(), |this| {
                                this.child(v_flex().child(heading("Hosts")).child(grid(hosts)))
                            })
                            .when(!empty && no_match, |this| {
                                this.child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child(no_match_text),
                                )
                            }),
                    ),
            )
            .children(self.render_editor(cx))
    }
}
