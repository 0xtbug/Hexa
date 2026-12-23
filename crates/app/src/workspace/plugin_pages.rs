//! Plugins' own tabs in the title bar, their menu items and toolbar
//! buttons, the fields and dropdowns of their pages, and what they do to
//! sessions and saved hosts.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::select::{SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_plugin_host::{
    Choice, FilePick, HostEdit, HostField, MenuPick, MenuPlace, Page, Panel, PluginHost, TableRow,
    Widget, walk,
};

use super::plugin_ui::Once;
use super::{ActiveTab, Purpose, SessionTab, Workspace};
use crate::section::Section;

/// A plugin's tab this window shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PluginTab {
    /// Names it in [`ActiveTab::Plugin`].
    pub key: u32,
    pub plugin: String,
    /// The tab's id, as the plugin knows it.
    pub tab: String,
}

/// What picking a page at the left shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PageTarget {
    Section(Section),
    /// A plugin's page, by plugin and tab id.
    Plugin(String, String),
}

/// A page in the list at the left.
pub(super) struct SidebarPage {
    pub id: SharedString,
    pub title: SharedString,
    pub icon: Icon,
    pub active: bool,
    pub target: PageTarget,
}

/// The name plugins know a page by; `None` for the ones they can't change.
fn page_of(section: Section) -> Option<Page> {
    Some(match section {
        Section::Hosts => Page::Hosts,
        Section::Vault => Page::Keychain,
        Section::Forwarding => Page::PortForwarding,
        Section::Snippets => Page::Snippets,
        Section::KnownHosts => Page::KnownHosts,
        Section::History => Page::Logs,
        Section::Plugins | Section::Settings => return None,
    })
}

/// One option of a plugin's dropdown.
#[derive(Clone)]
pub(super) struct SelectChoice {
    id: SharedString,
    label: SharedString,
}

impl SelectItem for SelectChoice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &SharedString {
        &self.id
    }
}

/// The state behind a plugin's field, kept while its widget is there.
pub(super) enum Field {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
    /// With what the plugin last sent, to see when it sends something else.
    Select(
        Entity<SelectState<Vec<SelectChoice>>>,
        Vec<Choice>,
        Option<String>,
    ),
}

impl Field {
    /// Whether this is still the state for `widget`.
    fn fits(&self, widget: &Widget) -> bool {
        match (self, widget) {
            (Self::Line(_), Widget::Input { .. } | Widget::Password { .. }) => true,
            (Self::Area(_), Widget::TextArea { .. }) => true,
            (
                Self::Select(_, sent, shown),
                Widget::Select {
                    options, selected, ..
                },
            ) => sent == options && shown == selected,
            _ => false,
        }
    }
}

/// The id of a widget that needs a [`Field`].
fn field_id(widget: &Widget) -> Option<&String> {
    match widget {
        Widget::Input { id, .. }
        | Widget::Password { id, .. }
        | Widget::TextArea { id, .. }
        | Widget::Select { id, .. } => Some(id),
        _ => None,
    }
}

impl Workspace {
    /// Makes one field per input widget in the plugins' panels and tabs, and
    /// drops those whose widget is gone. A text field keeps what the user
    /// typed even if the plugin sends a new value.
    pub(super) fn sync_plugin_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut wanted: Vec<((String, String), Widget)> = Vec::new();
        for (plugin, page) in self.plugins.read(cx).ui().pages() {
            walk(&page.widgets, &mut |widget| {
                if let Some(id) = field_id(widget) {
                    let key = (plugin.to_string(), id.clone());
                    if !wanted.iter().any(|(k, _)| *k == key) {
                        wanted.push((key, widget.clone()));
                    }
                }
            });
        }
        self.plugin_inputs.retain(|key, (field, _)| {
            wanted
                .iter()
                .any(|(k, widget)| k == key && field.fits(widget))
        });
        for (key, widget) in wanted {
            if !self.plugin_inputs.contains_key(&key) {
                let field = self.plugin_field(key.clone(), widget, window, cx);
                if let Some(field) = field {
                    self.plugin_inputs.insert(key, field);
                }
            }
        }
    }

    fn plugin_field(
        &self,
        (plugin, id): (String, String),
        widget: Widget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Field, Subscription)> {
        Some(match widget {
            Widget::Input { value, .. } => {
                let state = cx.new(|cx| InputState::new(window, cx).default_value(value));
                let changed = subscribe_line(&state, plugin, id, window, cx);
                (Field::Line(state), changed)
            }
            Widget::Password { .. } => {
                let state = cx.new(|cx| InputState::new(window, cx).masked(true));
                let changed = subscribe_line(&state, plugin, id, window, cx);
                (Field::Line(state), changed)
            }
            Widget::TextArea { value, .. } => {
                let state = cx.new(|cx| TextareaState::new(window, cx).default_value(value));
                let changed = cx.subscribe_in(
                    &state,
                    window,
                    move |this, state, event: &InputEvent, _, cx| {
                        if let InputEvent::Change = event {
                            let value = state.read(cx).value().to_string();
                            this.plugins.read(cx).input_changed(&plugin, &id, &value);
                        }
                    },
                );
                (Field::Area(state), changed)
            }
            Widget::Select {
                options, selected, ..
            } => {
                let items: Vec<SelectChoice> = options
                    .iter()
                    .map(|c| SelectChoice {
                        id: c.id.clone().into(),
                        label: c.label.clone().into(),
                    })
                    .collect();
                let ix = selected
                    .as_ref()
                    .and_then(|s| options.iter().position(|c| c.id == *s))
                    .map(IndexPath::new);
                let state = cx.new(|cx| SelectState::new(items, ix, window, cx));
                let changed = cx.subscribe_in(
                    &state,
                    window,
                    move |this, _, event: &SelectEvent<Vec<SelectChoice>>, _, cx| {
                        if let SelectEvent::Confirm(Some(choice)) = event {
                            this.plugins.read(cx).input_changed(&plugin, &id, choice);
                        }
                    },
                );
                (Field::Select(state, options, selected), changed)
            }
            _ => return None,
        })
    }

    // Tabs

    /// Shows a plugin's tab in this window, in front.
    pub(super) fn open_plugin_tab(
        &mut self,
        plugin: &str,
        tab: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.read(cx).ui().tab(plugin, tab).is_none() {
            return;
        }
        let open = self
            .plugin_tabs
            .iter()
            .find(|t| t.plugin == plugin && t.tab == tab)
            .map(|t| t.key);
        let key = open.unwrap_or_else(|| {
            self.plugin_tab_key += 1;
            self.plugin_tabs.push(PluginTab {
                key: self.plugin_tab_key,
                plugin: plugin.to_string(),
                tab: tab.to_string(),
            });
            self.plugin_tab_key
        });
        self.select_tab(ActiveTab::Plugin(key), window, cx);
    }

    /// The user closed a plugin's tab.
    pub(super) fn close_plugin_tab(
        &mut self,
        key: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.plugin_tabs.iter().position(|t| t.key == key) else {
            return;
        };
        let closed = self.plugin_tabs.remove(ix);
        self.plugins
            .read(cx)
            .tab_closed(&closed.plugin, &closed.tab);
        self.leave_tab(ActiveTab::Plugin(key), window, cx);
        cx.notify();
    }

    /// Drops the tabs their plugin removed, or that stopped with it.
    pub(super) fn sync_plugin_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((plugin, tab)) = &self.plugin_page {
            let pages = self.plugins.read(cx).plugin_pages();
            if !pages
                .iter()
                .any(|p| p.plugin_id == *plugin && p.tab == *tab)
            {
                self.plugin_page = None;
            }
        }
        let ui = self.plugins.read(cx).ui();
        self.plugin_tabs
            .retain(|t| ui.tab(&t.plugin, &t.tab).is_some());
        if let ActiveTab::Plugin(key) = self.active_tab
            && !self.plugin_tabs.iter().any(|t| t.key == key)
        {
            self.leave_tab(self.active_tab, window, cx);
        }
    }

    /// The page of an open plugin tab, with the plugin's id.
    pub(super) fn plugin_tab(&self, key: u32, cx: &App) -> Option<(String, Panel)> {
        let tab = self.plugin_tabs.iter().find(|t| t.key == key)?;
        let page = self.plugins.read(cx).ui().tab(&tab.plugin, &tab.tab)?;
        Some((tab.plugin.clone(), page.clone()))
    }

    pub(super) fn render_plugin_tab(&self, key: u32, cx: &mut Context<Self>) -> AnyElement {
        match self.plugin_tab(key, cx) {
            Some((plugin, page)) => {
                let id = ElementId::from(("plugin-tab-body", key));
                self.render_plugin_page(id, plugin, page, None, cx)
            }
            None => div().into_any_element(),
        }
    }

    /// A plugin's tab or page, with `action` beside its title.
    fn render_plugin_page(
        &self,
        id: ElementId,
        plugin: String,
        page: Panel,
        action: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self
            .plugins
            .read(cx)
            .ui()
            .plugin_name(&plugin)
            .unwrap_or(&plugin)
            .to_string();
        let muted = cx.theme().muted_foreground;
        let widgets: Vec<AnyElement> = page
            .widgets
            .into_iter()
            .enumerate()
            .map(|(ix, w)| self.render_plugin_widget(&plugin, &ix.to_string(), w, cx))
            .collect();
        div()
            .id(id)
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(60.))
                    .mx_auto()
                    .p_6()
                    .gap_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_3()
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(page.title),
                                    )
                                    // Says whose page this is, whatever it shows.
                                    .child(div().text_xs().text_color(muted).child(
                                        hexa_i18n::tf!(
                                            "From the plugin {}",
                                            "Dari plugin {}",
                                            name
                                        ),
                                    )),
                            )
                            .children(action),
                    )
                    .children(widgets),
            )
            .into_any_element()
    }

    // Pages at the left

    /// The pages at the left, as plugins changed them.
    pub(super) fn sidebar_pages(&self, cx: &App) -> Vec<SidebarPage> {
        let host = self.plugins.read(cx);
        let mut pages: Vec<SidebarPage> = Section::NAVIGATION
            .into_iter()
            .filter_map(|section| {
                let change = page_of(section).and_then(|p| host.page_change(p));
                let change = change.map(|(_, change)| change);
                if change.is_some_and(|c| c.hidden) {
                    return None;
                }
                let title = change.and_then(|c| c.title.clone());
                let icon = change.and_then(|c| c.icon.as_deref());
                Some(SidebarPage {
                    id: section.label().into(),
                    title: title.map_or_else(|| section.label().into(), Into::into),
                    icon: icon.map_or_else(|| Icon::new(section.icon()), crate::icons::by_name),
                    active: self.active == section && self.plugin_page.is_none(),
                    target: PageTarget::Section(section),
                })
            })
            .collect();
        // Above Plugins, which stays last.
        let at = pages.len().saturating_sub(1);
        let own = host.plugin_pages().into_iter().map(|page| {
            let key = (page.plugin_id, page.tab);
            SidebarPage {
                id: format!("plugin-page-{}-{}", key.0, key.1).into(),
                title: page.title.into(),
                icon: crate::icons::by_name(&page.icon),
                active: self.plugin_page.as_ref() == Some(&key),
                target: PageTarget::Plugin(key.0, key.1),
            }
        });
        pages.splice(at..at, own);
        pages
    }

    /// The user picked a page at the left.
    pub(super) fn open_page(
        &mut self,
        target: &PageTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            PageTarget::Section(section) => {
                self.open_section(*section, window, cx);
                self.own_page = false;
            }
            PageTarget::Plugin(plugin, tab) => {
                self.plugin_page = Some((plugin.clone(), tab.clone()));
                self.select_tab(ActiveTab::Vaults, window, cx);
                let focus = self.focus_handle.clone();
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
        }
        cx.notify();
    }

    /// The tab a plugin shows in place of a page, with the plugin's id.
    fn replacement(&self, section: Section, cx: &App) -> Option<(String, Panel)> {
        let host = self.plugins.read(cx);
        let (plugin, change) = host.page_change(page_of(section)?)?;
        // Hexa's own shows until the plugin has made the tab.
        let page = host.ui().tab(plugin, change.replaced_by.as_ref()?)?;
        Some((plugin.to_string(), page.clone()))
    }

    /// The page in front: Hexa's, or a plugin's.
    pub(super) fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let own = self.plugin_page.as_ref().and_then(|(plugin, tab)| {
            let page = self.plugins.read(cx).ui().tab(plugin, tab)?;
            Some((plugin.clone(), page.clone()))
        });
        if let Some((plugin, page)) = own {
            let id = format!("plugin-page-body-{plugin}");
            return self.render_plugin_page(ElementId::Name(id.into()), plugin, page, None, cx);
        }
        let section = self.active;
        let hexas = self.sections.get(&section).cloned();
        let Some((plugin, page)) = self.replacement(section, cx) else {
            return div().size_full().children(hexas).into_any_element();
        };
        let switch = |label: &'static str, own: bool, cx: &mut Context<Self>| {
            Button::new("page-switch")
                .small()
                .ghost()
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.own_page = own;
                    cx.notify();
                }))
        };
        if self.own_page {
            let label = hexa_i18n::t("Show the plugin's page", "Tampilkan halaman plugin");
            return v_flex()
                .size_full()
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .px_3()
                        .pt_2()
                        .child(switch(label, false, cx)),
                )
                .child(div().flex_1().min_h_0().children(hexas))
                .into_any_element();
        }
        let label = hexa_i18n::t("Show Hexa's page", "Tampilkan halaman Hexa");
        let action = switch(label, true, cx).into_any_element();
        let id = ElementId::Name(format!("plugin-page-body-{}", section.label()).into());
        self.render_plugin_page(id, plugin, page, Some(action), cx)
    }

    // Menus

    /// The saved host behind an open session.
    fn saved_host_of(&self, pane: EntityId, cx: &App) -> Option<u64> {
        match self.pane(pane)? {
            SessionTab::Ssh(panel) => u64::try_from(panel.read(cx).host_id())
                .ok()
                .filter(|id| *id > 0),
            SessionTab::Local(_) | SessionTab::Serial(_) | SessionTab::Plugin(_) => None,
        }
    }

    /// Adds the plugins' items to a menu opened on a session.
    pub(super) fn plugin_menu(
        &self,
        menu: PopupMenu,
        place: MenuPlace,
        pane: EntityId,
        cx: &App,
    ) -> PopupMenu {
        let items = self.plugins.read(cx).ui().menu_items(place);
        if items.is_empty() {
            return menu;
        }
        let host = self.saved_host_of(pane, cx);
        items
            .into_iter()
            .fold(menu.separator(), |menu, (plugin, name, item)| {
                let plugins = self.plugins.clone();
                let pick = MenuPick {
                    id: item.id,
                    place,
                    host,
                    session: Some(pane.as_u64()),
                    files: Vec::new(),
                };
                menu.item(
                    PopupMenuItem::new(format!("{name}: {}", item.label)).on_click(
                        move |_, _, cx| plugins.read(cx).menu_picked(&plugin, pick.clone()),
                    ),
                )
            })
    }

    pub(super) fn has_plugin_menu(&self, place: MenuPlace, cx: &App) -> bool {
        !self.plugins.read(cx).ui().menu_items(place).is_empty()
    }

    /// Gives the host list the plugins' items for a host's menu.
    pub(super) fn sync_host_menu(&mut self, cx: &mut Context<Self>) {
        let items: Vec<hexa_hosts::ExtraItem> = self
            .plugins
            .read(cx)
            .ui()
            .menu_items(MenuPlace::Host)
            .into_iter()
            .map(|(plugin, name, item)| hexa_hosts::ExtraItem {
                label: format!("{name}: {}", item.label).into(),
                owner: plugin,
                id: item.id,
            })
            .collect();
        self.hosts
            .update(cx, |hosts, cx| hosts.set_extra_items(items, cx));
    }

    /// Gives the SFTP tab the plugins' items for its files.
    pub(super) fn sync_sftp_menu(&mut self, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else {
            return;
        };
        let items = self.plugins.read(cx).ui().menu_items(MenuPlace::Sftp);
        let items = items
            .into_iter()
            .map(|(plugin, name, item)| hexa_sftp::ExtraItem {
                label: format!("{name}: {}", item.label).into(),
                owner: plugin,
                id: item.id,
            })
            .collect();
        sftp.update(cx, |sftp, cx| sftp.set_extra_items(items, cx));
    }

    pub(super) fn sftp_item_picked(&self, picked: &hexa_sftp::ExtraPicked, cx: &App) {
        let files = picked.files.iter().map(|file| FilePick {
            path: file.path.clone(),
            is_folder: file.is_dir,
            on_this_pc: file.side == hexa_sftp::Side::Local,
        });
        let pick = MenuPick {
            id: picked.item.clone(),
            place: MenuPlace::Sftp,
            host: picked.host.map(|id| id as u64),
            session: None,
            files: files.collect(),
        };
        self.plugins.read(cx).menu_picked(&picked.owner, pick);
    }

    /// The plugins' buttons at the right of the title bar.
    pub(super) fn plugin_toolbar(&self, cx: &App) -> Vec<AnyElement> {
        let session = match self.active_tab {
            ActiveTab::Session(id) => Some(self.group_of(id).map_or(id, |g| g.focused)),
            _ => None,
        };
        let host = session.and_then(|id| self.saved_host_of(id, cx));
        self.plugins
            .read(cx)
            .ui()
            .menu_items(MenuPlace::Toolbar)
            .into_iter()
            .enumerate()
            .map(|(ix, (plugin, name, item))| {
                let plugins = self.plugins.clone();
                let pick = MenuPick {
                    id: item.id,
                    place: MenuPlace::Toolbar,
                    host,
                    session: session.map(|id| id.as_u64()),
                    files: Vec::new(),
                };
                // The title bar drags the window; a button must not.
                div()
                    .id(("plugin-toolbar", ix))
                    .occlude()
                    .flex_shrink_0()
                    .child(
                        Button::new(("plugin-toolbar-button", ix))
                            .ghost()
                            .small()
                            .label(item.label)
                            .tooltip(name)
                            .on_click(move |_, _, cx| {
                                plugins.read(cx).menu_picked(&plugin, pick.clone())
                            }),
                    )
                    .into_any_element()
            })
            .collect()
    }

    // Sessions

    /// Opens a terminal on a saved host for a plugin, if no other window
    /// did already.
    pub(super) fn open_for_plugin(
        &mut self,
        plugin: &str,
        request: u32,
        host: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .plugins
            .update(cx, |host, _| host.take_open(plugin, request))
        {
            return;
        }
        let before: Vec<EntityId> = self.tabs.iter().map(SessionTab::id).collect();
        self.connect_host(host, Purpose::Shell, window, cx);
        let opened = self.tabs.iter().map(SessionTab::id);
        let result = opened
            .into_iter()
            .find(|id| !before.contains(id))
            .map(|id| id.as_u64())
            .ok_or_else(|| "the user has to log in first; the session opens after that".into());
        self.plugins
            .update(cx, |host, _| host.answer_open(plugin, request, result));
    }

    pub(super) fn close_for_plugin(
        &mut self,
        session: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self
            .tabs
            .iter()
            .map(SessionTab::id)
            .find(|id| id.as_u64() == session);
        if let Some(id) = found {
            self.close_tab(id, window, cx);
        }
    }
}

fn subscribe_line(
    state: &Entity<InputState>,
    plugin: String,
    id: String,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Subscription {
    cx.subscribe_in(
        state,
        window,
        move |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                let value = state.read(cx).value().to_string();
                this.plugins.read(cx).input_changed(&plugin, &id, &value);
            }
        },
    )
}

/// A plugin's table; rows with an id can be clicked.
pub(super) fn table(
    host: Entity<PluginHost>,
    plugin: &str,
    at: &str,
    columns: Vec<String>,
    rows: Vec<TableRow>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (border, hover, muted) = (theme.border, theme.list_hover, theme.muted_foreground);
    let cell = |text: String| div().flex_1().min_w_0().truncate().child(text);
    let line = || div().flex().w_full().items_center().gap_2().px_2().py_1();
    v_flex()
        .w_full()
        .flex_none()
        .text_sm()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .child(
            line()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .bg(theme.muted)
                .children(columns.into_iter().map(cell)),
        )
        .children(rows.into_iter().enumerate().map(|(row_ix, row)| {
            let (host, plugin, id) = (host.clone(), plugin.to_string(), row.id);
            line()
                .id(ElementId::Name(
                    format!("plugin-{plugin}-table-{at}-{row_ix}").into(),
                ))
                .border_t_1()
                .border_color(border)
                .when(!id.is_empty(), |this| {
                    this.cursor_pointer()
                        .hover(|this| this.bg(hover))
                        .on_click(move |_, _, cx| host.read(cx).click(&plugin, &id))
                })
                .children(row.cells.into_iter().map(cell))
        }))
        .into_any_element()
}

fn field_name(name: &str) -> &'static str {
    match name {
        "label" => hexa_i18n::t("Label", "Label"),
        "address" => hexa_i18n::t("Address", "Alamat"),
        "port" => "Port",
        "username" => hexa_i18n::t("Username", "Nama pengguna"),
        "group" => hexa_i18n::t("Group", "Grup"),
        _ => hexa_i18n::t("Tags", "Tag"),
    }
}

/// A change to a saved host, as the user is asked about it.
pub(super) struct HostEditAsk<'a> {
    pub plugin_id: String,
    pub plugin_name: &'a str,
    pub request: u32,
    pub host_label: &'a str,
    pub edit: &'a HostEdit,
    pub fields: &'a [HostField],
    pub sends_login: bool,
}

/// Shows a change a plugin suggests to a saved host, and makes it only on
/// a yes.
pub(super) fn confirm_host_edit(
    host: WeakEntity<PluginHost>,
    ask: HostEditAsk,
    window: &mut Window,
    cx: &mut App,
) {
    let HostEditAsk {
        plugin_id,
        plugin_name,
        request,
        host_label,
        edit,
        fields,
        sends_login,
    } = ask;
    let removing = matches!(edit, HostEdit::Remove(_));
    let (title, action): (SharedString, &'static str) = match edit {
        HostEdit::Create(_) => (
            hexa_i18n::tf!(
                "Let {} add the host \u{201c}{}\u{201d}?",
                "Izinkan {} menambah host \u{201c}{}\u{201d}?",
                plugin_name,
                host_label
            )
            .into(),
            hexa_i18n::t("Add", "Tambah"),
        ),
        HostEdit::Update(..) => (
            hexa_i18n::tf!(
                "Let {} change the host \u{201c}{}\u{201d}?",
                "Izinkan {} mengubah host \u{201c}{}\u{201d}?",
                plugin_name,
                host_label
            )
            .into(),
            hexa_i18n::t("Change", "Ubah"),
        ),
        HostEdit::Remove(_) => (
            hexa_i18n::tf!(
                "Let {} delete the host \u{201c}{}\u{201d}?",
                "Izinkan {} menghapus host \u{201c}{}\u{201d}?",
                plugin_name,
                host_label
            )
            .into(),
            hexa_i18n::t("Delete", "Hapus"),
        ),
    };
    let mut lines: Vec<String> = fields
        .iter()
        .map(|f| {
            let shown = |text: &str| {
                if text.is_empty() {
                    hexa_i18n::t("(none)", "(kosong)").to_string()
                } else {
                    text.to_string()
                }
            };
            match &f.old {
                Some(old) => format!(
                    "{}: {} \u{2192} {}",
                    field_name(f.name),
                    shown(old),
                    shown(&f.new)
                ),
                None => format!("{}: {}", field_name(f.name), shown(&f.new)),
            }
        })
        .collect();
    if removing {
        lines.push(
            hexa_i18n::t(
                "The host is removed from the list. Its keychain identity stays.",
                "Host dihapus dari daftar. Identitas di Vault tidak ikut terhapus.",
            )
            .into(),
        );
    }
    let warning = sends_login.then(|| {
        hexa_i18n::t(
            "The next time you connect, this host's saved login goes to the new server. Allow only if you know it.",
            "Saat kamu konek lagi, login tersimpan host ini dikirim ke server yang baru. Izinkan hanya jika kamu mengenalnya.",
        )
    });
    let once = Once::default();
    let answer = Rc::new(move |allow: bool, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, cx| {
                host.answer_host_edit(&plugin_id, request, allow, cx)
            });
        }
    });
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
        let danger = cx.theme().danger;
        alert
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .child(
                v_flex()
                    .gap_1()
                    .text_sm()
                    .children(lines.iter().map(|line| div().child(line.clone())))
                    .children(warning.map(|text| div().pt_2().text_color(danger).child(text))),
            )
            .confirm()
            .ok_text(action)
            .when(removing, |alert| alert.ok_variant(ButtonVariant::Danger))
            .cancel_text(hexa_i18n::t("Deny", "Tolak"))
            .on_ok(move |_, _, cx| {
                ok(true, cx);
                true
            })
            .on_cancel(move |_, _, cx| {
                cancel(false, cx);
                true
            })
            .on_close(move |_, _, cx| close(false, cx))
    });
}
