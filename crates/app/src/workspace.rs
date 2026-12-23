use std::collections::HashMap;
use std::rc::Rc;

use crate::logs::{LogsEvent, LogsView};
use crate::status_bar::{StatusBar, StatusBarEvent};
use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, TitleBar, WindowExt as _, h_flex,
    scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_forwarding::{Forwarder, ForwardingEvent, ForwardingView};
use hexa_hosts::{HostsEvent, HostsView, ImportSource};
use hexa_plugin_host::{
    DecorLayer, Level, MenuPlace, PluginCommand, PluginHost, PluginHostEvent, PluginsView,
    SessionInfo,
};
use hexa_session::{Auth, ConnectParams, Connection, Login, SessionEvent, WeakConnection};
use hexa_settings::{BackupRequest, KeyCommand, RunPluginCommand, SettingsEvent, SettingsView};
use hexa_sftp::{ConnectHost, PickHost, PickerHost, SftpPanel};
use hexa_snippets::{RunForm, RunTarget, SnippetsEvent, SnippetsView, variables};
use hexa_store::{HistoryEntry, Host, Store};
use hexa_terminal::{FONT_SIZES, Scheme, TerminalStyle};
use hexa_terminal::{TerminalEvent, TerminalView};
use hexa_theme::Appearance;
use hexa_vault::{Secret, Vault, VaultEvent, VaultView};
use zeroize::Zeroizing;

use crate::known_hosts::{KnownHostsView, verify_host_key};
use crate::layout::{Dir, Group, Layout};
use crate::login::{LoginForm, LoginFormEvent};
use crate::panels::{SectionPanel, TerminalPanel};
use crate::plugin_terminal::PluginTerminal;
use crate::section::Section;
use crate::ssh::{HostOptions, SavedLogin, SshConnected, SshPanel, SshPanelEvent, SshState};
use crate::templates::{self, Plan};

actions!(
    hexa,
    [
        OpenPalette,
        OpenLocalTerminal,
        ToggleSidebar,
        ToggleTheme,
        OpenSftp,
        ShowHosts,
        ShowVault,
        ShowSnippets,
        ShowForwarding,
        ShowKnownHosts,
        ShowSettings,
        SaveWorkspace,
        NewTab,
        CloseTab,
        CloseWindow,
        ShowAbout,
        FocusSessionLeft,
        FocusSessionRight,
        FocusSessionUp,
        FocusSessionDown,
        GoToTab1,
        GoToTab2,
        GoToTab3,
        GoToTab4,
        GoToTab5,
        GoToTab6,
        GoToTab7,
        GoToTab8,
        GoToTab9
    ]
);

/// Ctrl+1 to Ctrl+9: the title-bar tabs by place, Vaults and SFTP first,
/// like Termius.
fn tab_actions() -> [Box<dyn Action>; 9] {
    [
        Box::new(GoToTab1),
        Box::new(GoToTab2),
        Box::new(GoToTab3),
        Box::new(GoToTab4),
        Box::new(GoToTab5),
        Box::new(GoToTab6),
        Box::new(GoToTab7),
        Box::new(GoToTab8),
        Box::new(GoToTab9),
    ]
}

/// Which place (0-based) a Go-to-tab action is for.
fn tab_number(action: &dyn Action) -> Option<usize> {
    tab_actions().iter().position(|a| a.partial_eq(action))
}

/// A default shortcut on the platform's main modifier: Cmd on macOS, Ctrl
/// elsewhere (where Cmd-like keys are taken by the system).
macro_rules! primary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// Every Hexa command that can have a shortcut, with its default (PRD
/// G-2). The keymap is built from this list and the user's overrides.
pub fn key_commands() -> Vec<KeyCommand> {
    vec![
        KeyCommand::new(
            OpenPalette,
            ("Command palette", "Palet perintah"),
            ("General", "Umum"),
            primary!("k"),
        ),
        KeyCommand::new(
            NewTab,
            ("New tab", "Tab baru"),
            ("Session", "Sesi"),
            primary!("t"),
        ),
        KeyCommand::new(
            CloseTab,
            ("Close tab", "Tutup tab"),
            ("Tabs", "Tab"),
            if cfg!(target_os = "macos") {
                "cmd-w"
            } else {
                ""
            },
        ),
        KeyCommand::new(
            CloseWindow,
            ("Close window", "Tutup jendela"),
            ("Tabs", "Tab"),
            if cfg!(target_os = "macos") {
                "cmd-shift-w"
            } else {
                ""
            },
        ),
        KeyCommand::new(
            FocusSessionLeft,
            ("Focus session to the left", "Fokus ke sesi kiri"),
            ("Session", "Sesi"),
            "ctrl-shift-left",
        ),
        KeyCommand::new(
            FocusSessionRight,
            ("Focus session to the right", "Fokus ke sesi kanan"),
            ("Session", "Sesi"),
            "ctrl-shift-right",
        ),
        KeyCommand::new(
            FocusSessionUp,
            ("Focus session above", "Fokus ke sesi atas"),
            ("Session", "Sesi"),
            "ctrl-shift-up",
        ),
        KeyCommand::new(
            FocusSessionDown,
            ("Focus session below", "Fokus ke sesi bawah"),
            ("Session", "Sesi"),
            "ctrl-shift-down",
        ),
        // No default: Ctrl+S is "save" in nano and other terminal programs.
        KeyCommand::new(
            SaveWorkspace,
            (
                "Save tab as workspace template",
                "Simpan tab sebagai template workspace",
            ),
            ("Session", "Sesi"),
            "",
        ),
        KeyCommand::new(
            OpenLocalTerminal,
            ("Open local terminal", "Buka terminal lokal"),
            ("Session", "Sesi"),
            primary!("shift-t"),
        ),
        KeyCommand::new(
            OpenSftp,
            ("Open SFTP for this session", "Buka SFTP untuk sesi ini"),
            ("Session", "Sesi"),
            primary!("shift-s"),
        ),
        KeyCommand::new(
            ToggleSidebar,
            ("Collapse or expand sidebar", "Ciutkan/lebarkan sidebar"),
            ("Appearance", "Tampilan"),
            primary!("shift-b"),
        ),
        KeyCommand::new(
            ToggleTheme,
            ("Switch light/dark theme", "Ganti tema terang/gelap"),
            ("Appearance", "Tampilan"),
            "",
        ),
        KeyCommand::new(
            ShowHosts,
            ("Go to Hosts", "Buka Hosts"),
            ("Navigation", "Navigasi"),
            "",
        ),
        KeyCommand::new(
            ShowVault,
            ("Go to Keychain", "Buka Keychain"),
            ("Navigation", "Navigasi"),
            "",
        ),
        KeyCommand::new(
            ShowSnippets,
            ("Go to Snippets", "Buka Snippets"),
            ("Navigation", "Navigasi"),
            "",
        ),
        KeyCommand::new(
            ShowForwarding,
            ("Go to Port Forwarding", "Buka Port Forwarding"),
            ("Navigation", "Navigasi"),
            "",
        ),
        KeyCommand::new(
            ShowKnownHosts,
            ("Go to Known Hosts", "Buka Known Hosts"),
            ("Navigation", "Navigasi"),
            "",
        ),
        KeyCommand::new(
            ShowSettings,
            ("Go to Settings", "Buka Pengaturan"),
            ("Navigation", "Navigasi"),
            primary!(","),
        ),
        KeyCommand::new(
            GoToTab1,
            ("Go to tab 1", "Ke tab 1"),
            ("Tabs", "Tab"),
            primary!("1"),
        ),
        KeyCommand::new(
            GoToTab2,
            ("Go to tab 2", "Ke tab 2"),
            ("Tabs", "Tab"),
            primary!("2"),
        ),
        KeyCommand::new(
            GoToTab3,
            ("Go to tab 3", "Ke tab 3"),
            ("Tabs", "Tab"),
            primary!("3"),
        ),
        KeyCommand::new(
            GoToTab4,
            ("Go to tab 4", "Ke tab 4"),
            ("Tabs", "Tab"),
            primary!("4"),
        ),
        KeyCommand::new(
            GoToTab5,
            ("Go to tab 5", "Ke tab 5"),
            ("Tabs", "Tab"),
            primary!("5"),
        ),
        KeyCommand::new(
            GoToTab6,
            ("Go to tab 6", "Ke tab 6"),
            ("Tabs", "Tab"),
            primary!("6"),
        ),
        KeyCommand::new(
            GoToTab7,
            ("Go to tab 7", "Ke tab 7"),
            ("Tabs", "Tab"),
            primary!("7"),
        ),
        KeyCommand::new(
            GoToTab8,
            ("Go to tab 8", "Ke tab 8"),
            ("Tabs", "Tab"),
            primary!("8"),
        ),
        KeyCommand::new(
            GoToTab9,
            ("Go to tab 9", "Ke tab 9"),
            ("Tabs", "Tab"),
            primary!("9"),
        ),
    ]
}

mod plugin_pages;
mod plugin_ui;

/// What a connection to a host is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Shell,
    /// A shell placed beside this session in its tab.
    ShellBeside(EntityId, Dir),
    Sftp,
    /// Run this forwarding rule.
    Forward(i64),
}

impl Purpose {
    fn is_shell(self) -> bool {
        matches!(self, Purpose::Shell | Purpose::ShellBeside(..))
    }

    fn place(self) -> Option<(EntityId, Dir)> {
        match self {
            Purpose::ShellBeside(id, dir) => Some((id, dir)),
            _ => None,
        }
    }
}

/// A title-bar tab (its whole workspace) or one pane, by its header,
/// being dragged to sit beside a terminal.
#[derive(Clone)]
struct DraggedTab {
    pane: EntityId,
    label: SharedString,
    /// Just this pane, not every session of its tab.
    single: bool,
    /// Where the pointer grabbed the dragged element, so the preview can
    /// be drawn at the pointer instead of where the element started.
    offset: Point<Pixels>,
}

impl Render for DraggedTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // The preview is placed by the grab point; padding by it puts the
        // chip just below and right of the pointer.
        div()
            .pl(self.offset.x + rems(0.75).to_pixels(window.rem_size()))
            .pt(self.offset.y + rems(0.75).to_pixels(window.rem_size()))
            .child(
                h_flex()
                    .h(rems(2.))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .rounded(theme.radius_lg)
                    .bg(theme.tab_active)
                    .text_color(theme.tab_active_foreground)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .shadow_md()
                    .opacity(0.95)
                    .child(Icon::new(IconName::SquareTerminal).xsmall())
                    .child(self.label.clone()),
            )
    }
}

/// The bar between two panes of a split, being dragged to resize them.
#[derive(Clone)]
struct DraggedDivider {
    group: u64,
    /// The split, as child indexes from the root of the layout.
    path: Vec<usize>,
    /// The divider sits after this child.
    ix: usize,
}

impl Render for DraggedDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Which half of a pane a dragged terminal would land in.
fn side_of(bounds: Bounds<Pixels>, at: Point<Pixels>) -> Dir {
    let x = f32::from(at.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.);
    let y = f32::from(at.y - bounds.origin.y) / f32::from(bounds.size.height).max(1.);
    let sides = [
        (x, Dir::Left),
        (1. - x, Dir::Right),
        (y, Dir::Up),
        (1. - y, Dir::Down),
    ];
    sides
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, dir)| dir)
        .unwrap_or(Dir::Right)
}

/// What "Duplicate" opens again.
#[derive(Clone, Copy)]
enum Again {
    Host(i64),
    Local,
}

/// One session in a tab.
#[derive(Clone)]
enum SessionTab {
    Ssh(Entity<SshPanel>),
    Local(Entity<TerminalPanel>),
    /// The serial form, then its console.
    Serial(Entity<crate::serial::SerialPage>),
    /// A terminal a plugin opened.
    Plugin(Entity<PluginTerminal>),
}

impl SessionTab {
    fn id(&self) -> EntityId {
        match self {
            Self::Ssh(panel) => panel.entity_id(),
            Self::Local(panel) => panel.entity_id(),
            Self::Serial(page) => page.entity_id(),
            Self::Plugin(panel) => panel.entity_id(),
        }
    }

    fn view(&self) -> AnyView {
        match self {
            Self::Ssh(panel) => panel.clone().into(),
            Self::Local(panel) => panel.clone().into(),
            Self::Serial(page) => page.clone().into(),
            Self::Plugin(panel) => panel.clone().into(),
        }
    }

    fn label(&self, cx: &App) -> SharedString {
        match self {
            Self::Ssh(panel) => panel.read(cx).label(),
            Self::Local(panel) => panel.read(cx).label(cx),
            Self::Serial(page) => page.read(cx).label(),
            Self::Plugin(panel) => panel.read(cx).label(),
        }
    }

    fn subtitle(&self, cx: &App) -> SharedString {
        match self {
            Self::Ssh(panel) => panel.read(cx).subtitle(),
            Self::Local(_) => hexa_i18n::t("local", "lokal").into(),
            Self::Serial(page) => page.read(cx).subtitle(cx),
            Self::Plugin(panel) => panel.read(cx).subtitle(),
        }
    }

    fn again(&self, cx: &App) -> Option<Again> {
        match self {
            Self::Ssh(panel) => Some(panel.read(cx).host_id())
                .filter(|id| *id > 0)
                .map(Again::Host),
            Self::Local(_) => Some(Again::Local),
            Self::Serial(_) | Self::Plugin(_) => None,
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Ssh(panel) => Focusable::focus_handle(panel.read(cx), cx),
            Self::Local(panel) => Focusable::focus_handle(panel.read(cx), cx),
            Self::Serial(page) => Focusable::focus_handle(page.read(cx), cx),
            Self::Plugin(panel) => Focusable::focus_handle(panel.read(cx), cx),
        }
    }

    fn terminal(&self, cx: &App) -> Option<Entity<TerminalView>> {
        match self {
            Self::Ssh(panel) => Some(panel.read(cx).terminal()),
            Self::Local(panel) => panel.read(cx).terminal(),
            Self::Serial(page) => page.read(cx).panel().map(|p| p.read(cx).terminal()),
            Self::Plugin(panel) => Some(panel.read(cx).terminal()),
        }
    }

    fn state(&self, cx: &App) -> SshState {
        match self {
            Self::Ssh(panel) => panel.read(cx).state(),
            Self::Local(panel) => match panel.read(cx).terminal() {
                Some(t) if !t.read(cx).has_exited() => SshState::Connected,
                _ => SshState::Closed,
            },
            Self::Serial(page) => page.read(cx).state(cx),
            Self::Plugin(panel) => panel.read(cx).state(cx),
        }
    }

    /// An SSH session that ended or dropped and can connect again in place.
    fn can_reconnect(&self, cx: &App) -> bool {
        matches!(self, Self::Ssh(panel) if panel.read(cx).can_reconnect())
    }

    /// The OS found on an SSH host, for its logo in the tab.
    fn os(&self, cx: &App) -> Option<String> {
        match self {
            Self::Ssh(panel) => Some(panel.read(cx).os().to_string()).filter(|os| !os.is_empty()),
            _ => None,
        }
    }

    /// What kind of session it is, at a glance.
    fn icon(&self, cx: &App) -> IconName {
        match self {
            Self::Ssh(panel) => match panel.read(cx).kind() {
                "telnet" => IconName::Cable,
                _ => IconName::Server,
            },
            Self::Local(_) => IconName::SquareTerminal,
            Self::Serial(_) => IconName::Usb,
            Self::Plugin(_) => IconName::Puzzle,
        }
    }
}

/// Which title-bar tab is in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveTab {
    Vaults,
    Sftp,
    /// Termius' New Tab: recent hosts and workspace templates.
    NewTab,
    /// Version, platform, data folder, and links.
    About,
    /// A plugin's own tab, by [`plugin_pages::PluginTab::key`].
    Plugin(u32),
    Session(EntityId),
}

/// The tabs of the panel beside a session's terminal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SideTab {
    Find,
    Snippets,
    Themes,
    /// Plugin panels; offered only while a plugin shows one.
    Plugins,
}

const SCHEME_KEY: &str = "terminal.scheme";
const FONT_SIZE_KEY: &str = "terminal.font_size";
const FONT_FAMILY_KEY: &str = "terminal.font_family";

/// Installed fonts that look monospaced by name, for the terminal font
/// picker (font files do not say so in a way GPUI exposes).
fn mono_fonts(cx: &App) -> Vec<SharedString> {
    const HINTS: [&str; 14] = [
        "mono",
        "code",
        "consol",
        "courier",
        "cascadia",
        "fira",
        "jetbrains",
        "hack",
        "menlo",
        "iosevka",
        "inconsolata",
        "lucida console",
        "terminal",
        "nerd font",
    ];
    let mut names: Vec<SharedString> = cx
        .text_system()
        .all_font_names()
        .into_iter()
        .filter(|name| {
            let lower = name.to_lowercase();
            // "Unicode" and "Monotype" fonts are not monospaced.
            let lookalike = lower.contains("unicode") || lower.contains("monotype");
            !lookalike && HINTS.iter().any(|hint| lower.contains(hint))
        })
        .map(SharedString::from)
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// The Hexa window: a title bar of tabs (the vault pages, SFTP, and one
/// per session), the page sidebar, and the tab in front.
pub struct Workspace {
    store: Rc<Store>,
    vault: Entity<Vault>,
    hosts: Entity<HostsView>,
    vault_view: Option<Entity<VaultView>>,
    sections: HashMap<Section, Entity<SectionPanel>>,
    active: Section,
    /// The plugin's page in front instead of `active`: plugin and tab id.
    plugin_page: Option<(String, String)>,
    /// `active` shows Hexa's page even if a plugin replaces it.
    own_page: bool,
    /// Every open session, whichever tab it sits in.
    tabs: Vec<SessionTab>,
    /// Following the sessions' terminals, by terminal.
    listening: HashMap<EntityId, Subscription>,
    /// The title-bar tabs and how their sessions are laid out.
    groups: Vec<Group>,
    next_group: u64,
    /// While a terminal is dragged over a pane: that pane and the side it
    /// would land on.
    drop_hint: Option<(EntityId, Dir)>,
    /// A split divider is being dragged.
    resizing: bool,
    /// The pane or tab being dragged (pane, just that pane).
    dragging: Option<(EntityId, bool)>,
    /// The scheme the window chrome was last painted with, and the
    /// background that produced (a light/dark switch resets it).
    chrome: Option<(&'static str, Hsla)>,
    /// The title-bar tab being renamed in place, and its name field.
    renaming: Option<(u64, Entity<InputState>, Subscription)>,
    /// The workspace template being renamed on the New Tab page.
    renaming_template: Option<(String, Entity<InputState>, Subscription)>,
    active_tab: ActiveTab,
    /// Focus target for pages with no focusable content of their own
    /// (New Tab, About), so the workspace root keeps receiving shortcuts.
    focus_handle: FocusHandle,
    sftp: Option<Entity<hexa_sftp::SftpPanel>>,
    /// The panel beside a session's terminal, and which of its tabs shows.
    side_panel: bool,
    side_tab: SideTab,
    /// "Search terminal" in the side panel, and whether it last found nothing.
    find: Entity<InputState>,
    find_missed: bool,
    /// Filters the snippets in the side panel.
    side_snippet_search: Entity<InputState>,
    sidebar_collapsed: bool,
    locals: Vec<WeakEntity<TerminalPanel>>,
    sessions: Vec<WeakEntity<SshPanel>>,
    /// The sessions the last snippet ran in, ticked again next time.
    last_targets: Vec<EntityId>,
    /// The New Tab page is open in the title bar.
    new_tab: bool,
    /// The About tab is open in the title bar.
    about: bool,
    /// "Create a workspace": the hosts picked so far on the New Tab page.
    picking: Option<Vec<i64>>,
    commands: Rc<Vec<KeyCommand>>,
    settings_view: Option<Entity<SettingsView>>,
    forwarder: Entity<Forwarder>,
    /// The newest live connection to each host, reused for SFTP and forwards.
    live: HashMap<i64, WeakConnection>,
    /// A host waiting for the vault to unlock before it can connect.
    pending_connect: Option<(i64, Purpose)>,
    /// The plugin host, shared by every window.
    plugins: Entity<PluginHost>,
    /// Plugin decorations drawn over this window.
    decor_layer: Entity<DecorLayer>,
    status_bar: Entity<StatusBar>,
    /// The plugin whose panel the Plugins side tab shows; `None` shows the
    /// first.
    /// The plugin panel picked in the side tab: plugin id and panel id.
    plugin_panel: Option<(String, String)>,
    /// The state of plugins' fields and dropdowns, by plugin and widget id.
    plugin_inputs: HashMap<(String, String), (plugin_pages::Field, Subscription)>,
    /// The plugins' tabs open in this window, in title bar order.
    plugin_tabs: Vec<plugin_pages::PluginTab>,
    /// The last key given to a plugin tab.
    plugin_tab_key: u32,
    /// What this window last told the plugins about its sessions; cleared
    /// when the window becomes active so it tells them again.
    plugin_sessions_sent: Option<(Option<u64>, Vec<SessionInfo>)>,
    /// Failed sessions the plugins were told about, with the reason, until
    /// the session tries again.
    plugin_failures_sent: HashMap<u64, String>,
    /// The plugin commands `commands` was built from.
    plugin_commands: Vec<PluginCommand>,
    snippets_view: Option<Entity<SnippetsView>>,
    _subscriptions: Vec<Subscription>,
}

/// The one plugin host for the whole app.
struct PluginsGlobal(Entity<PluginHost>);

impl Global for PluginsGlobal {}

/// The app's plugin host, started with the first window.
fn plugin_host(store: &Rc<Store>, cx: &mut App) -> Entity<PluginHost> {
    if let Some(global) = cx.try_global::<PluginsGlobal>() {
        return global.0.clone();
    }
    // The store already opened in this folder, so it exists.
    let data_dir = hexa_store::data_dir().unwrap_or_else(|_| std::env::temp_dir());
    let store = store.clone();
    let host = cx.new(|cx| {
        let mut host = PluginHost::new(store.clone(), data_dir, cx);
        host.set_animations(hexa_settings::animations(&store), cx);
        host.start_updates(cx);
        host
    });
    // Once for the app; each window then repaints itself.
    cx.subscribe(&host, |host, event: &PluginHostEvent, cx| {
        if let PluginHostEvent::CustomChanged = event {
            plugin_ui::apply_custom(&host, cx);
        }
    })
    .detach();
    cx.set_global(PluginsGlobal(host.clone()));
    host
}

fn notification(level: Level, text: String) -> Notification {
    match level {
        Level::Info => Notification::info(text),
        Level::Success => Notification::success(text),
        Level::Warning => Notification::warning(text),
        Level::Error => Notification::error(text),
    }
}

impl Workspace {
    pub fn new(store: Rc<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_vault(store, None, window, cx)
    }

    /// A workspace sharing another window's vault, so it stays unlocked.
    pub fn with_vault(
        store: Rc<Store>,
        vault: Option<Entity<Vault>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Before any view is built, so labels baked at construction match.
        hexa_i18n::set(hexa_settings::language(&store));
        let vault = vault.unwrap_or_else(|| cx.new(|cx| Vault::new(store.clone(), cx)));
        let hosts = cx.new(|cx| HostsView::new(store.clone(), vault.clone(), window, cx));
        let forwarder = cx.new(|_| Forwarder::new());
        let commands = Rc::new(key_commands());
        let plugins = plugin_host(&store, cx);
        let decor_layer = cx.new(|cx| DecorLayer::new(plugins.clone(), cx));
        let status_bar = cx.new(|cx| StatusBar::new(plugins.clone(), cx));
        hexa_settings::apply_keymap(&commands, &store, cx);
        crate::menus::sync(cx);
        hexa_theme::apply(hexa_settings::appearance(&store), Some(window), cx);
        cx.set_global(TerminalStyle {
            scheme: store
                .setting(SCHEME_KEY)
                .ok()
                .flatten()
                .and_then(|name| hexa_terminal::scheme(&name)),
            font_size: store
                .setting(FONT_SIZE_KEY)
                .ok()
                .flatten()
                .and_then(|v| v.parse().ok()),
            font_family: store
                .setting(FONT_FAMILY_KEY)
                .ok()
                .flatten()
                .filter(|v| !v.is_empty())
                .map(SharedString::from),
            copy_on_select: hexa_settings::copy_on_select(&store),
        });

        let subscriptions = vec![
            cx.subscribe_in(&hosts, window, |this, _, event, window, cx| match event {
                HostsEvent::Connect(id) => this.connect_host(*id, Purpose::Shell, window, cx),
                HostsEvent::OpenSftp(id) => this.connect_host(*id, Purpose::Sftp, window, cx),
                HostsEvent::OpenLocalTerminal => this.open_terminal(window, cx),
                HostsEvent::OpenSerial => this.open_serial(window, cx),
                HostsEvent::Selected(id) => {
                    this.plugins.update(cx, |p, _| p.set_selected_host(*id));
                }
                HostsEvent::Extra { host, owner, item } => {
                    let pick = hexa_plugin_host::MenuPick {
                        id: item.clone(),
                        place: MenuPlace::Host,
                        host: Some(*host as u64),
                        session: None,
                        files: Vec::new(),
                    };
                    this.plugins.read(cx).menu_picked(owner, pick);
                }
                HostsEvent::QuickConnect(login) => {
                    let host = Host {
                        label: match &login.username {
                            Some(user) => format!("{user}@{}", login.address),
                            None => login.address.clone(),
                        },
                        address: login.address.clone(),
                        port: login.port,
                        ..Default::default()
                    };
                    this.prompt_login(
                        host,
                        login.username.clone(),
                        None,
                        Purpose::Shell,
                        window,
                        cx,
                    );
                }
            }),
            cx.subscribe_in(&vault, window, |this, vault, _: &VaultEvent, window, cx| {
                if vault.read(cx).is_unlocked() {
                    this.plugins.update(cx, |p, _| p.vault_unlocked());
                    if let Some((id, purpose)) = this.pending_connect.take() {
                        this.connect_host(id, purpose, window, cx);
                    }
                }
                cx.notify();
            }),
            // Plugin notifications and dialogs show in the window the user
            // is looking at.
            cx.subscribe_in(
                &plugins,
                window,
                |this, _, event: &PluginHostEvent, window, cx| {
                    this.on_plugin_event(event, window, cx)
                },
            ),
            cx.observe(&plugins, |this, _, cx| {
                this.sync_plugin_commands(cx);
                this.sync_host_menu(cx);
                this.sync_sftp_menu(cx);
                cx.notify();
            }),
            cx.subscribe(
                &status_bar,
                |this, _, event: &StatusBarEvent, cx| match event {
                    StatusBarEvent::OpenPanel(plugin, panel) => {
                        this.open_plugin_panel(plugin.clone(), panel.clone(), cx)
                    }
                },
            ),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.plugin_sessions_sent = None;
                    cx.notify();
                }
            }),
            cx.observe(&forwarder, |_, _, cx| cx.notify()),
            // "Ikuti sistem" follows the OS while the app runs.
            cx.observe_window_appearance(window, |this, window, cx| {
                if hexa_settings::appearance(&this.store) == Appearance::System {
                    hexa_theme::apply(Appearance::System, Some(window), cx);
                }
            }),
        ];

        let find = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hexa_i18n::t("Search terminal", "Cari di terminal"))
        });
        cx.subscribe_in(
            &find,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                // Typing starts over from the newest output.
                InputEvent::Change => {
                    if let Some(terminal) = this.front_terminal(cx) {
                        terminal.update(cx, |t, cx| t.clear_find(cx));
                    }
                    this.find_next(true, cx);
                }
                InputEvent::PressEnter { shift, .. } => this.find_next(!shift, cx),
                _ => {}
            },
        )
        .detach();
        let side_snippet_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(hexa_i18n::t("Search snippets", "Cari snippet"))
        });
        cx.subscribe(&side_snippet_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();

        let hosts_panel = SectionPanel::new(
            Section::Hosts,
            Some(hosts.clone().into()),
            cx.entity().downgrade(),
            cx,
        );
        hosts.read(cx).search_focus_handle(cx).focus(window, cx);

        Self {
            store,
            vault,
            hosts,
            vault_view: None,
            sections: HashMap::from([(Section::Hosts, hosts_panel)]),
            active: Section::Hosts,
            plugin_page: None,
            own_page: false,
            tabs: Vec::new(),
            listening: HashMap::new(),
            groups: Vec::new(),
            next_group: 0,
            drop_hint: None,
            resizing: false,
            dragging: None,
            chrome: None,
            renaming: None,
            active_tab: ActiveTab::Vaults,
            focus_handle: cx.focus_handle(),
            sftp: None,
            side_panel: true,
            side_tab: SideTab::Snippets,
            find,
            find_missed: false,
            side_snippet_search,
            sidebar_collapsed: false,
            locals: Vec::new(),
            sessions: Vec::new(),
            last_targets: Vec::new(),
            new_tab: false,
            about: false,
            picking: None,
            renaming_template: None,
            commands,
            settings_view: None,
            forwarder,
            live: HashMap::new(),
            pending_connect: None,
            plugins,
            decor_layer,
            status_bar,
            plugin_panel: None,
            plugin_tabs: Vec::new(),
            plugin_tab_key: 0,
            plugin_inputs: HashMap::new(),
            plugin_sessions_sent: None,
            plugin_failures_sent: HashMap::new(),
            plugin_commands: Vec::new(),
            snippets_view: None,
            _subscriptions: subscriptions,
        }
    }

    fn section_content(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        match section {
            Section::Hosts => Some(self.hosts.clone().into()),
            Section::Vault => {
                let vault = self.vault.clone();
                let view = cx.new(|cx| VaultView::new(vault, window, cx));
                self.vault_view = Some(view.clone());
                Some(view.into())
            }
            Section::Forwarding => {
                let store = self.store.clone();
                let forwarder = self.forwarder.clone();
                let view = cx.new(|cx| ForwardingView::new(store, forwarder, cx));
                cx.subscribe_in(
                    &view,
                    window,
                    |this, _, event: &ForwardingEvent, window, cx| {
                        let ForwardingEvent::Start(rule_id) = *event;
                        this.start_forward(rule_id, window, cx);
                    },
                )
                .detach();
                Some(view.into())
            }
            Section::KnownHosts => {
                let store = self.store.clone();
                Some(cx.new(|_| KnownHostsView::new(store)).into())
            }
            Section::History => {
                let store = self.store.clone();
                let view = cx.new(|_| LogsView::new(store));
                cx.subscribe_in(&view, window, |this, _, event: &LogsEvent, window, cx| {
                    let LogsEvent::Reconnect { host_id, sftp } = *event;
                    let purpose = if sftp { Purpose::Sftp } else { Purpose::Shell };
                    this.connect_host(host_id, purpose, window, cx);
                })
                .detach();
                Some(view.into())
            }
            Section::Snippets => {
                let store = self.store.clone();
                let view = cx.new(|cx| SnippetsView::new(store, window, cx));
                self.snippets_view = Some(view.clone());
                cx.subscribe_in(
                    &view,
                    window,
                    |this, _, event: &SnippetsEvent, window, cx| {
                        let SnippetsEvent::Run(id) = *event;
                        this.run_snippet(id, window, cx);
                    },
                )
                .detach();
                Some(view.into())
            }
            Section::Plugins => {
                let host = self.plugins.clone();
                Some(cx.new(|cx| PluginsView::new(host, window, cx)).into())
            }
            Section::Settings => {
                let store = self.store.clone();
                let commands = self.commands.clone();
                let view = cx.new(|cx| SettingsView::new(store, commands, window, cx));
                cx.subscribe(&view, |this, _, _: &SettingsEvent, cx| {
                    crate::menus::sync(cx);
                    let animations = hexa_settings::animations(&this.store);
                    this.plugins
                        .update(cx, |p, cx| p.set_animations(animations, cx));
                    cx.notify();
                })
                .detach();
                cx.subscribe_in(
                    &view,
                    window,
                    |this, _, request: &BackupRequest, window, cx| {
                        let vault = this.vault.clone();
                        match request {
                            BackupRequest::Backup => crate::backup::ask_backup(vault, window, cx),
                            BackupRequest::Restore => {
                                let ws = cx.entity().downgrade();
                                let done = Rc::new(move |_: &mut Window, cx: &mut App| {
                                    _ = ws.update(cx, |this, cx| {
                                        this.hosts.update(cx, |h, cx| h.reload(cx));
                                        let style = TerminalStyle {
                                            copy_on_select: hexa_settings::copy_on_select(
                                                &this.store,
                                            ),
                                            ..TerminalStyle::get(cx)
                                        };
                                        TerminalStyle::set(style, cx);
                                    });
                                });
                                crate::backup::ask_restore(vault, done, window, cx)
                            }
                        }
                    },
                )
                .detach();
                self.settings_view = Some(view.clone());
                Some(view.into())
            }
        }
    }

    /// Opens Hexa's own page, also where a plugin shows another in its
    /// place: what asks for a page by name means Hexa's.
    pub fn open_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.active = section;
        self.own_page = true;
        self.plugin_page = None;
        self.active_tab = ActiveTab::Vaults;
        let panel = match self.sections.get(&section) {
            Some(panel) => panel.clone(),
            None => {
                let content = self.section_content(section, window, cx);
                let panel = SectionPanel::new(section, content, cx.entity().downgrade(), cx);
                self.sections.insert(section, panel.clone());
                panel
            }
        };
        panel.update(cx, |panel, cx| panel.show(cx));
        // Keep focus inside the workspace so its shortcuts stay live after
        // a click on the sidebar; a locked vault wants its password.
        let focus = match (&self.vault_view, section) {
            (Some(view), Section::Vault) if !self.vault.read(cx).is_unlocked() => {
                view.read(cx).password_focus_handle(cx)
            }
            _ => panel.focus_handle(cx),
        };
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    pub fn open_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_terminal_at(None, window, cx);
    }

    fn open_terminal_at(
        &mut self,
        place: Option<(EntityId, Dir)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let terminal = TerminalPanel::local(cx);
        let error = terminal.read(cx).error();
        let _ = self
            .store
            .add_history(&HistoryEntry::now("local", None, "", "", error));
        cx.observe(&terminal, |_, _, cx| cx.notify()).detach();
        self.locals.push(terminal.downgrade());
        self.add_tab(SessionTab::Local(terminal), place, window, cx);
    }

    /// Adds a session: in a new tab, or beside `place`'s session in its tab.
    fn add_tab(
        &mut self,
        tab: SessionTab,
        place: Option<(EntityId, Dir)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = tab.id();
        if let Some(terminal) = tab.terminal(cx) {
            self.listen(id, &terminal, cx);
        }
        self.tabs.push(tab);
        let beside = place.and_then(|(target, dir)| {
            let group = self.groups.iter_mut().find(|g| g.layout.contains(target))?;
            group.layout.split(target, id, dir).then_some(())
        });
        if beside.is_none() {
            self.next_group += 1;
            self.groups.push(Group::new(self.next_group, id));
        }
        self.select_tab(ActiveTab::Session(id), window, cx);
    }

    /// Follows what the user does in a session's terminal. A serial tab has
    /// none until it connects, so this is called again as tabs change.
    fn listen(&mut self, id: EntityId, terminal: &Entity<TerminalView>, cx: &mut Context<Self>) {
        let key = terminal.entity_id();
        if self.listening.contains_key(&key) {
            return;
        }
        let events = cx.subscribe(terminal, move |this, _, event: &TerminalEvent, cx| {
            let line = |line: &hexa_terminal::LineText| hexa_plugin_host::Line {
                session: id.as_u64(),
                text: line.text.clone(),
                input: line.input.clone(),
            };
            match event {
                TerminalEvent::Input(bytes) => this.broadcast(id, bytes, cx),
                TerminalEvent::LineChanged(text) => {
                    this.plugins.read(cx).line_changed(&line(text));
                }
                TerminalEvent::LineEntered {
                    id: number,
                    line: text,
                } => {
                    let (number, line) = (*number, line(text));
                    this.plugins
                        .update(cx, |host, _| host.line_entered(number, &line));
                }
                TerminalEvent::Copied(text) => this.plugins.read(cx).copied(text),
                TerminalEvent::TitleChanged(_) | TerminalEvent::Exited => {}
            }
        });
        self.listening.insert(key, events);
    }

    fn group_of(&self, pane: EntityId) -> Option<&Group> {
        self.groups.iter().find(|g| g.layout.contains(pane))
    }

    fn group_of_mut(&mut self, pane: EntityId) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.layout.contains(pane))
    }

    fn pane(&self, id: EntityId) -> Option<&SessionTab> {
        self.tabs.iter().find(|t| t.id() == id)
    }

    /// Types input from one session into the others of its tab, while the
    /// tab broadcasts.
    fn broadcast(&mut self, from: EntityId, bytes: &[u8], cx: &mut Context<Self>) {
        let Some(group) = self.group_of(from).filter(|g| g.broadcast) else {
            return;
        };
        let others: Vec<_> = group
            .layout
            .leaves()
            .into_iter()
            .filter(|id| *id != from)
            .filter_map(|id| self.pane(id).and_then(|t| t.terminal(cx)))
            .collect();
        for terminal in others {
            terminal.update(cx, |t, cx| t.send_input(bytes, cx));
        }
    }

    fn toggle_broadcast(&mut self, pane: EntityId, cx: &mut Context<Self>) {
        if let Some(group) = self.group_of_mut(pane) {
            group.broadcast = !group.broadcast;
        }
        cx.notify();
    }

    fn toggle_maximized(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(group) = self.group_of_mut(pane) {
            group.maximized = !group.maximized;
        }
        self.select_tab(ActiveTab::Session(pane), window, cx);
    }

    /// Moves every session of `source`'s tab beside `target`, the way a
    /// tab dropped on a terminal joins it.
    fn move_into(
        &mut self,
        source: EntityId,
        target: EntityId,
        dir: Dir,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sx) = self.groups.iter().position(|g| g.layout.contains(source)) else {
            return;
        };
        if self.groups[sx].layout.contains(target) {
            return;
        }
        let moved = self.groups.remove(sx);
        let leaves = moved.layout.leaves();
        let Some(group) = self.group_of_mut(target) else {
            return;
        };
        let mut prev = target;
        for (ix, leaf) in leaves.iter().enumerate() {
            let d = if ix == 0 {
                dir
            } else if matches!(dir, Dir::Left | Dir::Right) {
                Dir::Right
            } else {
                Dir::Down
            };
            group.layout.split(prev, *leaf, d);
            prev = *leaf;
        }
        group.broadcast |= moved.broadcast;
        group.maximized = false;
        self.select_tab(ActiveTab::Session(moved.focused), window, cx);
    }

    /// Reorders the title bar while a tab is dragged along it: `source`'s
    /// tab takes the place of `target`'s once the pointer is past the middle
    /// of it. Waiting for the middle keeps tabs of different widths from
    /// swapping back and forth under a still pointer.
    fn drag_tab_past(
        &mut self,
        source: EntityId,
        target: EntityId,
        bounds: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // Below the title bar the tab is on its way into a terminal.
        if at.y < bounds.top() || at.y > bounds.bottom() {
            return;
        }
        let place = |id| self.groups.iter().position(|g| g.layout.contains(id));
        let (Some(from), Some(to)) = (place(source), place(target)) else {
            return;
        };
        let middle = bounds.center().x;
        if (from < to && at.x > middle) || (from > to && at.x < middle) {
            let group = self.groups.remove(from);
            self.groups.insert(to, group);
            cx.notify();
        }
    }

    /// A spot in the title bar where a dragged pane becomes its own tab.
    fn detach_zone(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dragging_pane = !self.resizing
            && self
                .dragging
                .is_some_and(|(p, single)| single && self.group_of(p).is_some_and(|g| g.len() > 1));
        div()
            .id(id)
            .flex_shrink_0()
            .h(rems(2.))
            .rounded(theme.radius_lg)
            .when(dragging_pane, |this| {
                this.px_3()
                    .flex()
                    .items_center()
                    .border_1()
                    .border_dashed()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(hexa_i18n::t(
                        "Drop a terminal here for its own tab",
                        "Lepas terminal di sini untuk tab sendiri",
                    ))
            })
            .drag_over::<DraggedTab>(move |style, dragged, _, _| {
                if dragged.single {
                    style.bg(theme.drop_target).border_color(theme.ring)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                if dragged.single {
                    this.detach_pane(dragged.pane, window, cx)
                }
            }))
    }

    /// Takes a pane out of its tab's layout (the session keeps running).
    /// A tab left empty goes away.
    fn take_out(&mut self, id: EntityId) {
        let Some(gx) = self.groups.iter().position(|g| g.layout.contains(id)) else {
            return;
        };
        let group = &mut self.groups[gx];
        let layout = std::mem::replace(&mut group.layout, Layout::Leaf(id));
        match layout.remove(id) {
            Some(layout) => {
                group.layout = layout;
                if group.focused == id {
                    group.focused = group.layout.leaves()[0];
                }
                if group.len() < 2 {
                    group.maximized = false;
                    group.broadcast = false;
                }
            }
            None => {
                self.groups.remove(gx);
            }
        }
    }

    /// Moves one pane beside `target`, in the same tab or another one.
    fn move_pane(
        &mut self,
        source: EntityId,
        target: EntityId,
        dir: Dir,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if source == target || !self.groups.iter().any(|g| g.layout.contains(target)) {
            return;
        }
        self.take_out(source);
        let Some(group) = self.group_of_mut(target) else {
            return;
        };
        group.layout.split(target, source, dir);
        group.focused = source;
        group.maximized = false;
        self.select_tab(ActiveTab::Session(source), window, cx);
    }

    /// Makes one pane a title-bar tab of its own.
    fn detach_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.group_of(id).is_none_or(|g| g.len() < 2) {
            return;
        }
        self.take_out(id);
        let key = self.next_group;
        self.next_group += 1;
        self.groups.push(Group::new(key, id));
        self.select_tab(ActiveTab::Session(id), window, cx);
    }

    /// Builds the drag preview and notes what is being dragged, so its pane
    /// can fade while it moves.
    fn drag_preview(
        ws: WeakEntity<Self>,
    ) -> impl Fn(&DraggedTab, Point<Pixels>, &mut Window, &mut App) -> Entity<DraggedTab> + 'static
    {
        move |tab, offset, window, cx| {
            let (pane, single) = (tab.pane, tab.single);
            // A closed hand while the session is carried, as in Termius.
            window.defer(cx, |window, cx| {
                cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
            });
            let ws = ws.clone();
            cx.defer(move |cx| {
                let _ = ws.update(cx, |ws, cx| {
                    ws.dragging = Some((pane, single));
                    cx.notify();
                });
            });
            let tab = DraggedTab {
                offset,
                ..tab.clone()
            };
            cx.new(|_| tab)
        }
    }

    /// Picks a color scheme for the terminal in front only, so the panes of
    /// one workspace can each have their own; new sessions open with the
    /// last pick. Outside a session it sets the default for every terminal.
    fn pick_scheme(&mut self, scheme: Option<&'static Scheme>, cx: &mut Context<Self>) {
        let terminal = match self.active_tab {
            ActiveTab::Session(id) => self.pane(id).and_then(|t| t.terminal(cx)),
            _ => None,
        };
        match terminal {
            Some(terminal) => {
                terminal.update(cx, |t, cx| t.set_scheme(scheme, cx));
                // The pick also becomes the scheme new sessions open with,
                // and is saved. Sessions still on the old default keep it.
                let old = TerminalStyle::get(cx);
                if old.scheme.map(|s| s.name) != scheme.map(|s| s.name) {
                    // Not the one just picked: "Hexa" leaves it without a
                    // scheme of its own, and pinning it would undo the pick.
                    let others: Vec<_> = self
                        .tabs
                        .iter()
                        .filter_map(|t| t.terminal(cx))
                        .filter(|t| t.entity_id() != terminal.entity_id())
                        .collect();
                    for other in others {
                        if other.read(cx).scheme().is_none() {
                            other.update(cx, |t, cx| t.set_scheme(old.scheme, cx));
                        }
                    }
                    self.set_terminal_style(TerminalStyle { scheme, ..old }, cx);
                }
                cx.notify();
            }
            None => {
                let style = TerminalStyle {
                    scheme,
                    ..TerminalStyle::get(cx)
                };
                self.set_terminal_style(style, cx);
            }
        }
    }

    /// The colors a session's terminal is drawn with.
    fn scheme_of(&self, id: EntityId, cx: &App) -> Option<&'static Scheme> {
        let own = self
            .pane(id)
            .and_then(|t| t.terminal(cx))
            .and_then(|t| t.read(cx).scheme());
        own.or(TerminalStyle::shown(cx).scheme)
    }

    /// Paints the window in the palette of the session in front, or puts
    /// the app colors back when no session is in front.
    fn sync_chrome(&mut self, window: &Window, cx: &mut Context<Self>) {
        // The colors are app-wide: with several windows, the one in front
        // decides; a lone window always does, focused or not.
        if !window.is_window_active() && cx.windows().len() > 1 {
            return;
        }
        // A workspace keeps the colors of the session it began with; a
        // session moved into it keeps its own colors in its pane only.
        let wanted = match self.active_tab {
            ActiveTab::Session(id) => {
                let lead = self.group_of(id).map_or(id, |g| g.lead());
                self.scheme_of(lead, cx)
            }
            _ => None,
        };
        let stale = match (self.chrome, wanted) {
            (None, None) => false,
            (Some((name, bg)), Some(s)) => name != s.name || cx.theme().background != bg,
            _ => true,
        };
        if !stale {
            return;
        }
        let ws = cx.entity().downgrade();
        cx.defer(move |cx| {
            crate::chrome::apply(wanted, cx);
            let painted = wanted.map(|s| (s.name, cx.theme().background));
            let _ = ws.update(cx, |ws, _| ws.chrome = painted);
            cx.refresh_windows();
        });
    }

    /// Whether a dragged terminal can land beside `target`.
    fn can_drop(&self, pane: EntityId, single: bool, target: EntityId) -> bool {
        if single {
            pane != target
        } else {
            self.group_of(target)
                .is_some_and(|g| !g.layout.contains(pane))
        }
    }

    /// Lets terminals be dropped on `el` (a pane): while one is dragged
    /// over it, the half it would take lights up, and dropping puts it there.
    fn droppable<E>(&self, el: E, target: EntityId, cx: &mut Context<Self>) -> E
    where
        E: InteractiveElement + ParentElement + Styled,
    {
        let theme = cx.theme().clone();
        let mut el = el
            .relative()
            .on_drag_move::<DraggedTab>(cx.listener(
                move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                    let (pane, single) = {
                        let d = e.drag(cx);
                        (d.pane, d.single)
                    };
                    let next = if e.bounds.contains(&e.event.position)
                        && this.can_drop(pane, single, target)
                    {
                        Some((target, side_of(e.bounds, e.event.position)))
                    } else if this.drop_hint.is_some_and(|(t, _)| t == target) {
                        None
                    } else {
                        return;
                    };
                    if this.drop_hint != next {
                        this.drop_hint = next;
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                let Some((_, dir)) = this.drop_hint.take().filter(|(t, _)| *t == target) else {
                    return;
                };
                if dragged.single {
                    this.move_pane(dragged.pane, target, dir, window, cx)
                } else {
                    this.move_into(dragged.pane, target, dir, window, cx)
                }
            }));
        if let Some((_, dir)) = self.drop_hint.filter(|(t, _)| *t == target) {
            let half = div()
                .absolute()
                .rounded(theme.radius_lg)
                .bg(theme.success.opacity(0.16))
                .border_1()
                .border_color(theme.success);
            let half = match dir {
                Dir::Left => half.left_0().top_0().bottom_0().w(relative(0.5)),
                Dir::Right => half.right_0().top_0().bottom_0().w(relative(0.5)),
                Dir::Up => half.top_0().left_0().right_0().h(relative(0.5)),
                Dir::Down => half.bottom_0().left_0().right_0().h(relative(0.5)),
            };
            el = el.child(half);
        }
        el
    }

    /// Starts renaming a title-bar tab in place: its name becomes a text
    /// field. Enter or clicking away keeps the name; Escape drops it.
    fn rename_group(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.group_of(pane) else {
            return;
        };
        let key = group.key;
        let current = match &group.name {
            Some(name) => name.clone(),
            None if group.len() > 1 => hexa_i18n::t("Workspace", "Workspace").into(),
            None => self
                .pane(group.focused)
                .map(|t| t.label(cx))
                .unwrap_or_default(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        let sub = cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_rename(true, cx);
            }
        });
        self.renaming = Some((key, input.clone(), sub));
        let focus = input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| {
            focus.focus(window, cx);
            // The whole name is selected, so typing replaces it.
            input.update(cx, |state, cx| state.select_all(window, cx));
        });
        cx.notify();
    }

    /// Renames a workspace template in place on the New Tab page.
    fn rename_template(
        &mut self,
        key: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.finish_template_rename(window, cx);
                }
            },
        );
        self.renaming_template = Some((key, input.clone(), sub));
        let focus = input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| {
            focus.focus(window, cx);
            input.update(cx, |state, cx| state.select_all(window, cx));
        });
        cx.notify();
    }

    fn finish_template_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, input, _)) = self.renaming_template.take() else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        if !name.is_empty()
            && let Err(err) = templates::rename_template(&self.store, &key, &name)
        {
            window.push_notification(Notification::error(err.to_string()), cx);
        }
        cx.notify();
    }

    fn finish_rename(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some((key, input, _)) = self.renaming.take() else {
            return;
        };
        if keep {
            let name = input.read(cx).value().trim().to_string();
            if let Some(g) = self.groups.iter_mut().find(|g| g.key == key) {
                g.name = (!name.is_empty()).then(|| name.into());
            }
        }
        cx.notify();
    }

    /// The bar between two panes: drag to resize, double-click to even out.
    fn divider(
        &self,
        key: u64,
        path: &[usize],
        ix: usize,
        row: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let name: SharedString = format!("divider-{key}-{path:?}-{ix}").into();
        let dragged = DraggedDivider {
            group: key,
            path: path.to_vec(),
            ix,
        };
        let even = path.to_vec();
        div()
            .id(name.clone())
            .group(name.clone())
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(row, |this| this.w(rems(0.5)).h_full().cursor_col_resize())
            .when(!row, |this| this.h(rems(0.5)).w_full().cursor_row_resize())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.resizing = true),
            )
            .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.click_count() == 2
                    && let Some(g) = this.groups.iter_mut().find(|g| g.key == key)
                {
                    g.layout.equalize(&even);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .rounded_full()
                    .bg(theme.border)
                    .when(row, |this| this.w(rems(0.25)).h(rems(2.5)))
                    .when(!row, |this| this.h(rems(0.25)).w(rems(2.5)))
                    .when(!self.resizing, |this| this.invisible())
                    .when(self.resizing, |this| this.bg(theme.ring))
                    .group_hover(name, |this| this.visible().bg(theme.ring)),
            )
    }

    /// Opens the same host (or a new local shell) again: beside `pane`, in
    /// a new tab, or in a new window.
    fn duplicate(
        &mut self,
        pane: EntityId,
        dir: Option<Dir>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(again) = self.pane(pane).and_then(|t| t.again(cx)) else {
            window.push_notification(
                Notification::info(hexa_i18n::t(
                    "Save this host first to open it again",
                    "Simpan host ini dulu untuk membukanya lagi",
                )),
                cx,
            );
            return;
        };
        let place = dir.map(|dir| (pane, dir));
        match again {
            Again::Host(id) => {
                let purpose = place.map_or(Purpose::Shell, |(p, d)| Purpose::ShellBeside(p, d));
                self.connect_host(id, purpose, window, cx);
            }
            Again::Local => self.open_terminal_at(place, window, cx),
        }
    }

    /// Opens the same host in a new Hexa window, sharing the vault.
    fn duplicate_in_window(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(again) = self.pane(pane).and_then(|t| t.again(cx)) else {
            return self.duplicate(pane, None, window, cx);
        };
        let store = self.store.clone();
        let vault = self.vault.clone();
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.), px(480.))),
            ..TitleBar::window_options()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title("Hexa");
            hexa_theme::WindowLook::get(cx).apply_to(window);
            cx.new(|cx| {
                let mut ws = Workspace::with_vault(store, Some(vault), window, cx);
                match again {
                    Again::Host(id) => ws.connect_host(id, Purpose::Shell, window, cx),
                    Again::Local => ws.open_terminal(window, cx),
                }
                ws
            })
        });
        if let Err(err) = opened {
            window.push_notification(Notification::error(format!("{err:#}")), cx);
        }
    }

    /// Closes every session in `pane`'s tab.
    fn close_group(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.group_of(pane) else {
            return;
        };
        if let Some(plan) = self.plan_of(&group.layout, cx) {
            templates::push_closed(&self.store, &self.group_title(group, cx), &plan);
        }
        for id in group.layout.leaves() {
            self.close_tab(id, window, cx);
        }
    }

    /// What a tab holds, as a plan that can open it again; sessions that
    /// cannot be opened again (serial) are left out.
    fn plan_of(&self, layout: &Layout, cx: &App) -> Option<Plan> {
        match layout {
            Layout::Leaf(id) => match self.pane(*id)?.again(cx)? {
                Again::Host(host) => Some(Plan::Host(host)),
                Again::Local => Some(Plan::Local),
            },
            Layout::Split {
                row,
                children,
                sizes,
            } => Plan::Split {
                row: *row,
                sizes: sizes.clone(),
                // Host 0 never exists; it marks what to leave out.
                children: children
                    .iter()
                    .map(|c| self.plan_of(c, cx).unwrap_or(Plan::Host(0)))
                    .collect(),
            }
            .prune(&mut |p| *p != Plan::Host(0)),
        }
    }

    /// The name a tab shows in the title bar.
    fn group_title(&self, group: &Group, cx: &App) -> String {
        match &group.name {
            Some(name) => name.to_string(),
            None if group.len() > 1 => hexa_i18n::t("Workspace", "Workspace").into(),
            None => self
                .pane(group.focused)
                .map(|t| t.label(cx).to_string())
                .unwrap_or_default(),
        }
    }

    /// Saves the tab holding `pane` as a workspace template.
    fn save_template(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.group_of(pane) else {
            return;
        };
        let name = self.group_title(group, cx);
        let Some(plan) = self.plan_of(&group.layout, cx) else {
            window.push_notification(
                Notification::info(hexa_i18n::t(
                    "Nothing in this tab can be opened again",
                    "Tidak ada sesi di tab ini yang bisa dibuka lagi",
                )),
                cx,
            );
            return;
        };
        match templates::save_template(&self.store, &name, &plan) {
            Ok(()) => window.push_notification(
                Notification::success(hexa_i18n::tf!(
                    "\"{name}\" saved to workspace templates",
                    "\"{name}\" disimpan ke template workspace"
                )),
                cx,
            ),
            Err(err) => window.push_notification(Notification::error(err.to_string()), cx),
        }
        cx.notify();
    }

    /// Opens every session of `plan` and puts them in one tab, split the
    /// way the plan says. A host that first needs a login typed in opens
    /// in its own tab.
    fn open_plan(
        &mut self,
        name: Option<String>,
        plan: Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_tab = false;
        self.picking = None;
        let mut ids: Vec<Option<EntityId>> = Vec::new();
        for leaf in plan.leaves() {
            let before = self.tabs.len();
            match leaf {
                Plan::Host(id) => self.connect_host(*id, Purpose::Shell, window, cx),
                Plan::Local => self.open_terminal(window, cx),
                Plan::Split { .. } => {}
            }
            ids.push(
                (self.tabs.len() > before)
                    .then(|| self.tabs.last().map(SessionTab::id))
                    .flatten(),
            );
        }
        fn build(plan: &Plan, ids: &[Option<EntityId>], next: &mut usize) -> Option<Layout> {
            match plan {
                Plan::Split {
                    row,
                    sizes,
                    children,
                } => {
                    let kept: Vec<(f32, Layout)> = sizes
                        .iter()
                        .zip(children)
                        .filter_map(|(size, child)| build(child, ids, next).map(|l| (*size, l)))
                        .collect();
                    if kept.len() < 2 {
                        return kept.into_iter().next().map(|(_, l)| l);
                    }
                    let total: f32 = kept.iter().map(|(s, _)| *s).sum();
                    let count = kept.len() as f32;
                    let (sizes, children) = kept
                        .into_iter()
                        .map(|(s, l)| (if total > 0. { s / total } else { 1. / count }, l))
                        .unzip();
                    Some(Layout::Split {
                        row: *row,
                        children,
                        sizes,
                    })
                }
                _ => {
                    let id = ids.get(*next).copied().flatten();
                    *next += 1;
                    id.map(Layout::Leaf)
                }
            }
        }
        let Some(layout) = build(&plan, &ids, &mut 0) else {
            return;
        };
        let leaves = layout.leaves();
        let first = leaves[0];
        if leaves.len() > 1 {
            // Each session opened in a tab of its own; one tab takes them all.
            self.groups
                .retain(|g| !g.layout.leaves().iter().any(|l| leaves.contains(l)));
            self.next_group += 1;
            let mut group = Group::new(self.next_group, first);
            group.layout = layout;
            group.name = name.filter(|n| !n.is_empty()).map(SharedString::from);
            self.groups.push(group);
        }
        self.select_tab(ActiveTab::Session(first), window, cx);
    }

    fn open_new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_tab = true;
        self.picking = None;
        self.select_tab(ActiveTab::NewTab, window, cx);
    }

    fn close_new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_tab = false;
        self.picking = None;
        if self.active_tab == ActiveTab::NewTab {
            let next = self
                .groups
                .last()
                .map_or(ActiveTab::Vaults, |g| ActiveTab::Session(g.focused));
            self.select_tab(next, window, cx);
        }
        cx.notify();
    }

    fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.about = true;
        self.select_tab(ActiveTab::About, window, cx);
        cx.notify();
    }

    fn close_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.about = false;
        self.leave_tab(ActiveTab::About, window, cx);
        cx.notify();
    }

    /// A page is closing: when it is in front, goes to the last session or
    /// else the vaults.
    fn leave_tab(&mut self, tab: ActiveTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab == tab {
            let next = self
                .groups
                .last()
                .map_or(ActiveTab::Vaults, |g| ActiveTab::Session(g.focused));
            self.select_tab(next, window, cx);
        }
    }

    /// Cmd+W / File ▸ Close Tab: the frontmost dialog first (so a palette
    /// or prompt closes before its tab does), then the active tab, and
    /// only when nothing but a plain page is showing, the window itself.
    pub(crate) fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            window.close_dialog(cx);
            return;
        }
        match self.active_tab {
            ActiveTab::Session(id) => {
                let pane = self.group_of(id).map(|g| g.focused).unwrap_or(id);
                self.close_tab(pane, window, cx);
            }
            ActiveTab::NewTab => self.close_new_tab(window, cx),
            ActiveTab::About => self.close_about(window, cx),
            ActiveTab::Plugin(key) => self.close_plugin_tab(key, window, cx),
            ActiveTab::Vaults | ActiveTab::Sftp => window.remove_window(),
        }
    }

    /// Opens a host from the New Tab page, which it takes the place of.
    fn open_from_new_tab(&mut self, host: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.new_tab = false;
        self.picking = None;
        self.connect_host(host, Purpose::Shell, window, cx);
        if self.active_tab == ActiveTab::NewTab {
            self.close_new_tab(window, cx);
        }
    }

    fn restore_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((name, plan)) = templates::pop_closed(&self.store) {
            self.open_plan(Some(name), plan, window, cx);
        }
    }

    fn select_tab(&mut self, tab: ActiveTab, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = tab;
        match tab {
            ActiveTab::Vaults => {
                if let Some(panel) = self.sections.get(&self.active) {
                    let focus = panel.focus_handle(cx);
                    window.defer(cx, move |window, cx| focus.focus(window, cx));
                }
            }
            ActiveTab::Sftp => {
                // Focus inside the tab, so the window's shortcuts keep
                // working; the page behind it no longer draws.
                let panel = self.ensure_sftp(window, cx);
                self.fill_sftp_hosts(&panel, cx);
                let focus = panel.focus_handle(cx);
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
            ActiveTab::NewTab | ActiveTab::About | ActiveTab::Plugin(_) => {
                // No focusable content of their own: focus the workspace
                // root so its shortcuts (Ctrl+1…, Close Tab) stay live.
                let focus = self.focus_handle.clone();
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
            ActiveTab::Session(id) => match self.tabs.iter().find(|t| t.id() == id) {
                Some(tab) => {
                    let focus = tab.focus_handle(cx);
                    window.defer(cx, move |window, cx| focus.focus(window, cx));
                    if let Some(group) = self.group_of_mut(id) {
                        group.focused = id;
                    }
                }
                None => self.active_tab = ActiveTab::Vaults,
            },
        }
        cx.notify();
    }

    /// Closes one session; its terminal and connection go with it. The
    /// tab closes with its last session.
    fn close_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.id() == id) else {
            return;
        };
        self.tabs.remove(ix);
        let Some(gx) = self.groups.iter().position(|g| g.layout.contains(id)) else {
            return;
        };
        let shown =
            matches!(self.active_tab, ActiveTab::Session(a) if self.groups[gx].layout.contains(a));
        let group = &mut self.groups[gx];
        let layout = std::mem::replace(&mut group.layout, Layout::Leaf(id));
        let next = match layout.remove(id) {
            Some(layout) => {
                let next = layout.leaves()[0];
                group.layout = layout;
                if group.focused == id {
                    group.focused = next;
                }
                if group.len() < 2 {
                    group.maximized = false;
                    group.broadcast = false;
                }
                ActiveTab::Session(group.focused)
            }
            None => {
                self.groups.remove(gx);
                self.groups
                    .get(gx.saturating_sub(1))
                    .or(self.groups.first())
                    .map(|g| ActiveTab::Session(g.focused))
                    .unwrap_or(ActiveTab::Vaults)
            }
        };
        if shown {
            self.select_tab(next, window, cx);
        }
        cx.notify();
    }

    /// Resolves the login a host needs (PRD 7.5 step 2) and connects for
    /// `purpose`, asking for the vault or a password on the way when needed.
    /// SFTP and forwards reuse a connection that is already up.
    pub fn connect_host(
        &mut self,
        id: i64,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.store.host(id).ok().flatten() else {
            return;
        };
        if host.protocol == "telnet" {
            if purpose.is_shell() {
                self.start_telnet(host, purpose.place(), window, cx);
            } else {
                window.push_notification(
                    Notification::warning(hexa_i18n::t(
                        "SFTP and port forwarding need SSH; this host uses Telnet.",
                        "SFTP dan port forwarding butuh SSH; host ini memakai Telnet.",
                    )),
                    cx,
                );
            }
            return;
        }
        if !purpose.is_shell()
            && let Some(connection) = self.live.get(&id).and_then(WeakConnection::upgrade)
        {
            self.use_connection(&host, connection, purpose, window, cx);
            return;
        }
        let (username, identity_id) = self.store.effective_login(&host).unwrap_or_default();
        let identity = identity_id.and_then(|id| self.vault.read(cx).identity(id));
        let username = username.or_else(|| identity.as_ref().and_then(|i| i.username.clone()));

        let Some(identity) = identity else {
            self.prompt_login(host, username, None, purpose, window, cx);
            return;
        };
        if !self.vault.read(cx).is_unlocked() {
            self.pending_connect = Some((id, purpose));
            self.open_section(Section::Vault, window, cx);
            window.push_notification(
                Notification::info(hexa_i18n::tf!(
                    "Unlock the vault first to use the identity \"{}\"",
                    "Buka Vault dulu untuk memakai identitas \"{}\"",
                    identity.name
                )),
                cx,
            );
            return;
        }
        let auth = match self.vault.update(cx, |v, _| v.secret(identity.id)) {
            Ok(Secret::Password(p)) => Auth::Password(p),
            Ok(Secret::Key(k)) => Auth::Key(k),
            Err(err) => {
                window.push_notification(Notification::error(err.to_string()), cx);
                return;
            }
        };
        match username {
            Some(username) => self.launch(host, username, auth, purpose, window, cx),
            None => self.prompt_login(host, None, Some(auth), purpose, window, cx),
        }
    }

    fn launch(
        &mut self,
        host: Host,
        username: String,
        auth: Auth,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(via) = self.jump_login(&host, 0, window, cx) else {
            return;
        };
        let login = Login {
            host: host.address.clone(),
            port: host.port,
            username,
            auth,
            agent_forwarding: host.agent_forwarding,
            proxy: hexa_session::Proxy::parse(&host.proxy),
            via,
        };
        match purpose {
            Purpose::Shell | Purpose::ShellBeside(..) => {
                self.start_session(host, login, purpose.place(), window, cx)
            }
            Purpose::Sftp => self.sftp_connect(host, login, false, window, cx),
            _ => self.open_connection(host, login, purpose, window, cx),
        }
    }

    /// Host chaining: the login for the host's jump host (and its own jump
    /// host, and so on). `Err` after telling the user why it can't be built.
    fn jump_login(
        &mut self,
        host: &Host,
        depth: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<Box<Login>>, ()> {
        let Some(jump_id) = host.jump_host_id else {
            return Ok(None);
        };
        let fail = |text: String, window: &mut Window, cx: &mut Context<Self>| {
            window.push_notification(Notification::error(text), cx);
            Err(())
        };
        if depth > 4 || jump_id == host.id {
            return fail(
                hexa_i18n::t(
                    "The host chain loops back on itself",
                    "Rantai host berputar ke dirinya sendiri",
                )
                .into(),
                window,
                cx,
            );
        }
        let Some(jump) = self.store.host(jump_id).ok().flatten() else {
            return Ok(None);
        };
        let (username, identity_id) = self.store.effective_login(&jump).unwrap_or_default();
        let identity = identity_id.and_then(|id| self.vault.read(cx).identity(id));
        let username = username.or_else(|| identity.as_ref().and_then(|i| i.username.clone()));
        let (Some(identity), Some(username)) = (identity, username) else {
            return fail(
                hexa_i18n::tf!(
                    "The jump host \"{}\" needs a username and an identity",
                    "Host lompatan \"{}\" perlu nama pengguna dan identitas",
                    jump.label
                ),
                window,
                cx,
            );
        };
        if !self.vault.read(cx).is_unlocked() {
            return fail(
                hexa_i18n::t(
                    "Unlock the vault first to use the jump host",
                    "Buka Vault dulu untuk memakai host lompatan",
                )
                .into(),
                window,
                cx,
            );
        }
        let auth = match self.vault.update(cx, |v, _| v.secret(identity.id)) {
            Ok(Secret::Password(p)) => Auth::Password(p),
            Ok(Secret::Key(k)) => Auth::Key(k),
            Err(err) => return fail(err.to_string(), window, cx),
        };
        let via = self.jump_login(&jump, depth + 1, window, cx)?;
        Ok(Some(Box::new(Login {
            host: jump.address.clone(),
            port: jump.port,
            username,
            auth,
            agent_forwarding: false,
            proxy: hexa_session::Proxy::parse(&jump.proxy),
            via,
        })))
    }

    /// Connects without a terminal (for SFTP or a forward), answering the
    /// host-key question in a dialog.
    fn open_connection(
        &mut self,
        host: Host,
        login: Login,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = format!("{}@{}", login.username, login.target());
        let kind = match purpose {
            Purpose::Forward(_) => "forward",
            _ => "sftp",
        };
        let mut events = hexa_session::open_in_background(login);
        let store = self.store.clone();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let host = host.clone();
                let done = this.update_in(cx, |this, window, cx| match event {
                    SessionEvent::VerifyHostKey { key, reply } => {
                        verify_host_key(
                            &host.label,
                            key,
                            reply,
                            &host.address,
                            host.port,
                            store.clone(),
                            window,
                            cx,
                        );
                        false
                    }
                    SessionEvent::Connected(connection) => {
                        let entry =
                            HistoryEntry::now(kind, Some(host.id), &host.label, &target, None);
                        let _ = store.add_history(&entry);
                        this.on_connection(host.id, &connection, window, cx);
                        this.use_connection(&host, connection, purpose, window, cx);
                        true
                    }
                    SessionEvent::Closed { error } => {
                        if let Some(error) = error {
                            let entry = HistoryEntry::now(
                                kind,
                                Some(host.id),
                                &host.label,
                                &target,
                                Some(error.clone()),
                            );
                            let _ = store.add_history(&entry);
                            window.push_notification(Notification::error(error), cx);
                        }
                        true
                    }
                    SessionEvent::Status(_)
                    | SessionEvent::Data(_)
                    | SessionEvent::Opened
                    | SessionEvent::LoginRejected => false,
                });
                if !matches!(done, Ok(false)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Remembers a host's connection and starts its autostart forwards.
    fn on_connection(
        &mut self,
        host_id: i64,
        connection: &Connection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.live.insert(host_id, connection.downgrade());
        self.detect_os(host_id, connection, cx);
        let rules = self.store.forward_rules().unwrap_or_default();
        self.forwarder.update(cx, |forwarder, cx| {
            for rule in rules.iter().filter(|r| r.host_id == host_id && r.autostart) {
                if !forwarder.is_running(rule.id) {
                    forwarder.start(rule, connection.clone(), cx);
                }
            }
        });
    }

    /// Asks a host which OS it runs, once, so its tile can show the logo.
    fn detect_os(&mut self, host_id: i64, connection: &Connection, cx: &mut Context<Self>) {
        if !self
            .store
            .host(host_id)
            .ok()
            .flatten()
            .is_some_and(|h| h.os.is_empty())
        {
            return;
        }
        let connection = connection.clone();
        let (tx, rx) = futures::channel::oneshot::channel();
        hexa_session::runtime().spawn(async move {
            let unix = connection
                .run("cat /etc/os-release 2>/dev/null; uname -s 2>/dev/null")
                .await
                .unwrap_or_default();
            let os = match hexa_theme::os::Os::detect(&unix) {
                Some(os) => Some(os),
                None => {
                    hexa_theme::os::Os::detect(&connection.run("ver").await.unwrap_or_default())
                }
            };
            let _ = tx.send(os);
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(os)) = rx.await else {
                return;
            };
            _ = this.update(cx, |this, cx| {
                if this.store.set_host_os(host_id, os.id()).is_err() {
                    return;
                }
                this.hosts.update(cx, |h, cx| h.reload(cx));
                if let Some(sftp) = this.sftp.clone() {
                    this.fill_sftp_hosts(&sftp, cx);
                }
                for panel in this.sessions.iter().filter_map(|p| p.upgrade()) {
                    panel.update(cx, |p, cx| p.set_os(host_id, os.id(), cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn use_connection(
        &mut self,
        host: &Host,
        connection: Connection,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match purpose {
            Purpose::Shell | Purpose::ShellBeside(..) => {}
            Purpose::Sftp => self.open_sftp(host.id, host.label.clone(), connection, window, cx),
            Purpose::Forward(rule_id) => {
                if let Some(rule) = self.store.forward_rule(rule_id).ok().flatten() {
                    self.forwarder
                        .update(cx, |f, cx| f.start(&rule, connection, cx));
                }
            }
        }
    }

    fn start_forward(&mut self, rule_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rule) = self.store.forward_rule(rule_id).ok().flatten() {
            self.connect_host(rule.host_id, Purpose::Forward(rule_id), window, cx);
        }
    }

    /// The SFTP tab's panel, made with just the local side the first time.
    fn ensure_sftp(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<SftpPanel> {
        if let Some(panel) = &self.sftp {
            return panel.clone();
        }
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let panel = SftpPanel::new(None, None, home, window, cx);
        cx.subscribe_in(&panel, window, |this, _, _: &PickHost, window, cx| {
            crate::palette::open_sftp_hosts(this, window, cx)
        })
        .detach();
        cx.subscribe_in(
            &panel,
            window,
            |this, _, event: &ConnectHost, window, cx| {
                this.connect_host(event.0, Purpose::Sftp, window, cx)
            },
        )
        .detach();
        cx.subscribe(&panel, |this, _, picked: &hexa_sftp::ExtraPicked, cx| {
            this.sftp_item_picked(picked, cx)
        })
        .detach();
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        self.sftp = Some(panel.clone());
        self.sync_sftp_menu(cx);
        self.fill_sftp_hosts(&panel, cx);
        panel
    }

    /// Gives the SFTP picker the saved hosts, as Termius lists them:
    /// "ssh, user, tags" under each name, grouped by their folder.
    fn fill_sftp_hosts(&self, panel: &Entity<SftpPanel>, cx: &mut Context<Self>) {
        let groups = self.store.groups().unwrap_or_default();
        let hosts = self
            .store
            .hosts()
            .unwrap_or_default()
            .into_iter()
            .filter(|h| h.protocol != "telnet")
            .map(|h| {
                let (username, _) = self.store.effective_login(&h).unwrap_or_default();
                let mut detail = vec!["ssh".to_string()];
                detail.extend(username);
                detail.extend(h.tags.iter().cloned());
                PickerHost {
                    id: h.id,
                    label: h.label.clone(),
                    detail: detail.join(", "),
                    group: h
                        .group_id
                        .and_then(|g| groups.iter().find(|x| x.id == g))
                        .map(|g| g.name.clone()),
                    os: h.os.clone(),
                }
            })
            .collect();
        panel.update(cx, |p, cx| p.set_hosts(hosts, cx));
    }

    /// Connects the SFTP tab's remote side through a connection page, like
    /// Termius: progress, the host key, a login when one is missing, and the
    /// log when it fails.
    fn sftp_connect(
        &mut self,
        host: Host,
        login: Login,
        ask: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sftp = self.ensure_sftp(window, cx);
        self.select_tab(ActiveTab::Sftp, window, cx);
        let params = ConnectParams {
            login,
            cols: 100,
            rows: 30,
            env: host.env.clone(),
        };
        let page = SshPanel::sftp(
            host.id,
            host.label.clone(),
            params,
            ask,
            self.store.clone(),
            window,
            cx,
        );
        let vault = self.vault.clone();
        page.update(cx, |p, _| p.set_vault(vault));
        let id = page.entity_id();
        let label = host.label.clone();
        let weak_sftp = sftp.downgrade();
        cx.subscribe_in(
            &page,
            window,
            move |this, _, event: &SshPanelEvent, window, cx| match event {
                SshPanelEvent::Ready(connection) => {
                    this.on_connection(host.id, connection, window, cx);
                    this.open_sftp(host.id, label.clone(), connection.clone(), window, cx);
                    let os = this
                        .store
                        .host(host.id)
                        .ok()
                        .flatten()
                        .map(|h| h.os)
                        .unwrap_or_default();
                    _ = weak_sftp.update(cx, |p, cx| p.set_remote_os(os, cx));
                }
                SshPanelEvent::Close => {
                    _ = weak_sftp.update(cx, |p, cx| p.set_connecting(None, cx));
                }
                _ => this.on_panel_event(id, event, window, cx),
            },
        )
        .detach();
        sftp.update(cx, |p, cx| p.set_connecting(Some(page.into()), cx));
    }

    fn open_sftp(
        &mut self,
        host_id: i64,
        label: String,
        connection: Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.ensure_sftp(window, cx);
        panel.update(cx, |panel, cx| {
            panel.set_host_id(host_id);
            panel.connect(label, connection, window, cx)
        });
        self.select_tab(ActiveTab::Sftp, window, cx);
    }

    /// Ctrl+Shift+S in a session tab: SFTP on the same connection (PRD 7.5
    /// step 4).
    fn open_sftp_for_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = match self.active_tab {
            ActiveTab::Session(id) => self.tabs.iter().find_map(|t| match t {
                SessionTab::Ssh(panel) if t.id() == id => Some(panel.clone()),
                _ => None,
            }),
            _ => None,
        };
        let Some(session) = focused else {
            window.push_notification(
                Notification::info(hexa_i18n::t(
                    "Open SFTP from an SSH session tab or from the Hosts list",
                    "Buka SFTP dari tab sesi SSH, atau dari daftar Hosts",
                )),
                cx,
            );
            return;
        };
        let (label, host_id, connection) = {
            let s = session.read(cx);
            (s.label().to_string(), s.host_id(), s.connection())
        };
        match connection {
            Some(connection) => self.open_sftp(host_id, label, connection, window, cx),
            None => self.connect_host(host_id, Purpose::Sftp, window, cx),
        }
    }

    /// Asks for the username and/or password the saved login lacks.
    fn prompt_login(
        &mut self,
        host: Host,
        username: Option<String>,
        auth: Option<Auth>,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if purpose.is_shell() && auth.is_none() {
            self.ask_login_tab(host, username, purpose.place(), window, cx);
            return;
        }
        if matches!(purpose, Purpose::Sftp) && auth.is_none() {
            let Ok(via) = self.jump_login(&host, 0, window, cx) else {
                return;
            };
            let login = Login {
                host: host.address.clone(),
                port: host.port,
                username: username.unwrap_or_default(),
                auth: Auth::Password(Zeroizing::new(String::new())),
                agent_forwarding: host.agent_forwarding,
                proxy: hexa_session::Proxy::parse(&host.proxy),
                via,
            };
            self.sftp_connect(host, login, true, window, cx);
            return;
        }
        let ask_password = auth.is_none();
        let form = cx.new(|cx| LoginForm::new(username, ask_password, window, cx));
        let first_field = form.read(cx).first_empty(cx);

        // The dialog builder may run again; the login is consumed once.
        let pending = Rc::new(std::cell::RefCell::new(Some((host.clone(), auth))));
        let this = cx.entity().downgrade();
        let submit = {
            let form = form.clone();
            let pending = pending.clone();
            let this = this.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let Some((username, password)) = form.update(cx, |f, cx| f.values(cx)) else {
                    return;
                };
                let Some((host, auth)) = pending.borrow_mut().take() else {
                    return;
                };
                let auth = match (auth, password) {
                    (Some(auth), _) => auth,
                    (None, Some(password)) => Auth::Password(password),
                    (None, None) => Auth::Password(Zeroizing::new(String::new())),
                };
                window.close_dialog(cx);
                // Enter arrives through a subscription the workspace owns, so
                // the workspace may be mid-update here; open the tab after.
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    _ = this.update(cx, |this, cx| {
                        this.launch(host, username, auth, purpose, window, cx)
                    });
                });
            })
        };
        let enter = submit.clone();
        let subscription = cx.subscribe_in(
            &form,
            window,
            move |_, _, _: &LoginFormEvent, window, cx| enter(window, cx),
        );
        // Dropped with the dialog's builder, i.e. when the dialog goes away.
        let subscription = Rc::new(subscription);

        let title: SharedString = hexa_i18n::tf!("Log in to {}", "Login ke {}", host.label).into();
        window.open_dialog(cx, move |dialog, _, cx| {
            let submit = submit.clone();
            let _keep = subscription.clone();
            dialog
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .close_button(false)
                .child(form.clone())
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("cancel")
                                .label(hexa_i18n::t("Cancel", "Batal"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("connect")
                                .primary()
                                .label(hexa_i18n::t("Connect", "Konek"))
                                .on_click(move |_, window, cx| submit(window, cx)),
                        ),
                )
        });
        // Opening the dialog focuses its first field; move on to the one
        // that still needs typing.
        window.defer(cx, move |window, cx| first_field.focus(window, cx));
    }

    fn host_options(&self, host: &Host) -> HostOptions {
        HostOptions {
            backspace: host.backspace.clone(),
            scheme: host.scheme.clone(),
            charset: host.charset.clone(),
            startup: host
                .startup_snippet_id
                .and_then(|id| self.store.snippet(id).ok().flatten())
                .map(|s| s.body),
        }
    }

    /// Opens a Serial tab: the port settings first, then the console.
    fn open_serial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let page = cx.new(|cx| crate::serial::SerialPage::new(store, cx));
        let id = page.entity_id();
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &page,
            window,
            move |this, _, _: &crate::serial::CloseSerial, window, cx| {
                this.close_tab(id, window, cx)
            },
        )
        .detach();
        self.add_tab(SessionTab::Serial(page), None, window, cx);
    }

    fn start_telnet(
        &mut self,
        host: Host,
        place: Option<(EntityId, Dir)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let params = hexa_session::TelnetParams {
            host: host.address.clone(),
            port: host.port,
            cols: 100,
            rows: 30,
            proxy: hexa_session::Proxy::parse(&host.proxy),
        };
        let options = self.host_options(&host);
        let panel = SshPanel::telnet(
            host.id,
            host.label.clone(),
            params,
            options,
            self.store.clone(),
            window,
            cx,
        );
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        self.sessions.push(panel.downgrade());
        self.add_tab(SessionTab::Ssh(panel), place, window, cx);
    }

    fn start_session(
        &mut self,
        host: Host,
        login: Login,
        place: Option<(EntityId, Dir)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let params = ConnectParams {
            login,
            cols: 100,
            rows: 30,
            env: host.env.clone(),
        };
        let options = self.host_options(&host);
        // The login came from the host's saved identity (see `connect`).
        let (_, identity) = self.store.effective_login(&host).unwrap_or_default();
        let panel = SshPanel::connect(
            host.id,
            host.label.clone(),
            params,
            options,
            self.store.clone(),
            window,
            cx,
        );
        panel.update(cx, |panel, _| panel.set_identity(identity));
        self.add_ssh_tab(panel, place, window, cx);
    }

    /// Opens an SSH tab that asks for the login on its connection page.
    fn ask_login_tab(
        &mut self,
        host: Host,
        username: Option<String>,
        place: Option<(EntityId, Dir)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(via) = self.jump_login(&host, 0, window, cx) else {
            return;
        };
        let login = Login {
            host: host.address.clone(),
            port: host.port,
            username: username.unwrap_or_default(),
            auth: Auth::Password(Zeroizing::new(String::new())),
            agent_forwarding: host.agent_forwarding,
            proxy: hexa_session::Proxy::parse(&host.proxy),
            via,
        };
        let params = ConnectParams {
            login,
            cols: 100,
            rows: 30,
            env: host.env.clone(),
        };
        let options = self.host_options(&host);
        let panel = SshPanel::ask_login(
            host.id,
            host.label.clone(),
            params,
            options,
            self.store.clone(),
            window,
            cx,
        );
        self.add_ssh_tab(panel, place, window, cx);
    }

    fn add_ssh_tab(
        &mut self,
        panel: Entity<SshPanel>,
        place: Option<(EntityId, Dir)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vault = self.vault.clone();
        panel.update(cx, |p, _| p.set_vault(vault));
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &panel,
            window,
            |this, _, event: &SshConnected, window, cx| {
                this.on_connection(event.host_id, &event.connection, window, cx);
            },
        )
        .detach();
        let id = panel.entity_id();
        cx.subscribe_in(
            &panel,
            window,
            move |this, _, event: &SshPanelEvent, window, cx| {
                this.on_panel_event(id, event, window, cx)
            },
        )
        .detach();
        self.sessions.push(panel.downgrade());
        self.add_tab(SessionTab::Ssh(panel), place, window, cx);
    }

    /// What a session's connection page asks for.
    fn on_panel_event(
        &mut self,
        id: EntityId,
        event: &SshPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SshPanelEvent::Close => self.close_tab(id, window, cx),
            SshPanelEvent::Ready(_) => {}
            SshPanelEvent::EditHost(host_id) => {
                self.open_section(Section::Hosts, window, cx);
                let host_id = *host_id;
                self.hosts
                    .update(cx, |h, cx| h.edit_host_by_id(host_id, window, cx));
            }
            SshPanelEvent::SaveLogin {
                host_id,
                username,
                login,
            } => {
                let Some(mut host) = self.store.host(*host_id).ok().flatten() else {
                    return;
                };
                let identity = match login {
                    SavedLogin::Key(key) => Ok(*key),
                    SavedLogin::Password(password) => {
                        let name = hexa_i18n::tf!("{} password", "Password {}", host.label);
                        self.vault.update(cx, |v, cx| {
                            v.add_password(&name, Some(username.clone()), password.as_str(), cx)
                        })
                    }
                };
                match identity {
                    Ok(identity) => {
                        host.username = Some(username.clone());
                        host.identity_id = Some(identity);
                        if let Err(err) = self.store.save_host(&mut host) {
                            window.push_notification(Notification::error(err.to_string()), cx);
                        }
                        self.hosts.update(cx, |h, cx| h.reload(cx));
                    }
                    Err(err) => window.push_notification(Notification::error(err.to_string()), cx),
                }
            }
        }
    }

    pub fn plugins(&self) -> &Entity<PluginHost> {
        &self.plugins
    }

    pub fn store(&self) -> &Rc<Store> {
        &self.store
    }

    pub fn key_commands(&self) -> &[KeyCommand] {
        &self.commands
    }

    /// Runs a Hexa action directly; the palette uses this, since its
    /// dialog sits outside the workspace's own action handlers.
    pub fn run_action(&mut self, action: &dyn Action, window: &mut Window, cx: &mut Context<Self>) {
        let any = action.as_any();
        if any.is::<OpenPalette>() {
            crate::palette::open(self, window, cx);
        } else if any.is::<OpenLocalTerminal>() {
            self.open_terminal(window, cx);
        } else if any.is::<OpenSftp>() {
            self.open_sftp_for_focused(window, cx);
        } else if any.is::<NewTab>() {
            self.open_new_tab(window, cx);
        } else if any.is::<CloseTab>() {
            self.close_active_tab(window, cx);
        } else if any.is::<CloseWindow>() {
            window.remove_window();
        } else if any.is::<FocusSessionLeft>() {
            self.focus_session(Dir::Left, window, cx);
        } else if any.is::<FocusSessionRight>() {
            self.focus_session(Dir::Right, window, cx);
        } else if any.is::<FocusSessionUp>() {
            self.focus_session(Dir::Up, window, cx);
        } else if any.is::<FocusSessionDown>() {
            self.focus_session(Dir::Down, window, cx);
        } else if any.is::<SaveWorkspace>() {
            if let ActiveTab::Session(id) = self.active_tab {
                self.save_template(id, window, cx);
            }
        } else if let Some(n) = tab_number(action) {
            self.go_to_tab(n, window, cx);
        } else if any.is::<ToggleSidebar>() {
            self.toggle_sidebar(cx);
        } else if let Some(run) = any.downcast_ref::<RunPluginCommand>() {
            self.plugins.read(cx).run_command(&run.plugin, &run.command);
        } else if any.is::<ToggleTheme>() {
            self.toggle_theme(window, cx);
        } else if let Some(section) = section_for(action) {
            self.open_section(section, window, cx);
        }
    }

    /// The title-bar tabs in order: Vaults, SFTP, the session tabs, then
    /// New Tab and About when they are open, and the plugins' tabs.
    fn title_tabs(&self) -> Vec<ActiveTab> {
        let mut tabs = vec![ActiveTab::Vaults, ActiveTab::Sftp];
        tabs.extend(self.groups.iter().map(|g| ActiveTab::Session(g.focused)));
        if self.new_tab {
            tabs.push(ActiveTab::NewTab);
        }
        if self.about {
            tabs.push(ActiveTab::About);
        }
        tabs.extend(self.plugin_tabs.iter().map(|t| ActiveTab::Plugin(t.key)));
        tabs
    }

    fn go_to_tab(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.title_tabs().get(n).copied() {
            self.select_tab(tab, window, cx);
            cx.notify();
        }
    }

    fn focus_session(&mut self, direction: Dir, window: &mut Window, cx: &mut Context<Self>) {
        if let ActiveTab::Session(current) = self.active_tab
            && let Some(group) = self.group_of(current)
            && matches!(group.layout, Layout::Split { .. })
        {
            if let Some(next) = group.layout.adjacent_pane(current, direction) {
                self.select_tab(ActiveTab::Session(next), window, cx);
            }
        } else {
            cx.propagate();
        }
    }

    /// The session tabs for the palette: the pane to jump to, its name and
    /// its host's OS.
    pub(crate) fn open_tabs(&self, cx: &App) -> Vec<(EntityId, SharedString, Option<String>)> {
        self.groups
            .iter()
            .filter_map(|group| {
                let tab = self.pane(group.focused)?;
                let several = group.len() > 1;
                let name: SharedString = match &group.name {
                    Some(name) => name.clone(),
                    None if several => hexa_i18n::t("Workspace", "Workspace").into(),
                    None => tab.label(cx),
                };
                Some((group.focused, name, if several { None } else { tab.os(cx) }))
            })
            .collect()
    }

    pub(crate) fn jump_to(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.select_tab(ActiveTab::Session(pane), window, cx);
        cx.notify();
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = if cx.theme().is_dark() {
            Appearance::Light
        } else {
            Appearance::Dark
        };
        hexa_settings::set_appearance(&self.store, next, window, cx);
        cx.notify();
    }

    pub fn import_hosts(
        &mut self,
        source: ImportSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_section(Section::Hosts, window, cx);
        self.hosts
            .update(cx, |hosts, cx| hosts.import(source, window, cx));
    }

    pub fn open_shortcut_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_section(Section::Settings, window, cx);
        if let Some(view) = self.settings_view.clone() {
            let focus = view.read(cx).search_focus_handle(cx);
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
    }

    /// The terminals a snippet can be typed into: connected SSH sessions
    /// and local shells still running, in tab order.
    fn run_targets(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Vec<(RunTarget, Entity<TerminalView>, EntityId)> {
        let mut targets = Vec::new();
        for tab in &self.tabs {
            if tab.state(cx) != SshState::Connected {
                continue;
            }
            let Some(terminal) = tab.terminal(cx) else {
                continue;
            };
            let target = RunTarget {
                key: targets.len(),
                label: tab.label(cx),
                kind: match tab {
                    SessionTab::Ssh(_) => "SSH".into(),
                    SessionTab::Local(_) => hexa_i18n::t("Local", "Lokal").into(),
                    SessionTab::Serial(_) => "Serial".into(),
                    SessionTab::Plugin(_) => "Plugin".into(),
                },
            };
            targets.push((target, terminal, tab.id()));
        }
        targets
    }

    /// Asks for a snippet's variables and sessions, then types it in (PRD
    /// T-6).
    pub fn run_snippet(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snippet) = self.store.snippet(id).ok().flatten() else {
            return;
        };
        let targets = self.run_targets(cx);
        if targets.is_empty() {
            window.push_notification(
                Notification::info(hexa_i18n::t(
                    "Open an SSH session or a local terminal first to run a snippet",
                    "Buka sesi SSH atau terminal lokal dulu untuk menjalankan snippet",
                )),
                cx,
            );
            return;
        }
        let preselected: Vec<usize> = targets
            .iter()
            .filter(|(_, terminal, _)| self.last_targets.contains(&terminal.entity_id()))
            .map(|(t, _, _)| t.key)
            .collect();
        let name = snippet.name.clone();
        let list = targets.iter().map(|(t, _, _)| t.clone()).collect();
        let form = cx.new(|cx| RunForm::new(snippet, list, preselected, window, cx));
        let first = form.read(cx).first_field(cx);
        let targets = Rc::new(targets);
        let this = cx.entity().downgrade();

        let submit = {
            let form = form.clone();
            let this = this.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let Some((command, keys)) = form.update(cx, |f, cx| f.submit(cx)) else {
                    return;
                };
                window.close_dialog(cx);
                let targets = targets.clone();
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    let chosen: Vec<_> = targets
                        .iter()
                        .filter(|(t, _, _)| keys.contains(&t.key))
                        .collect();
                    for (_, terminal, _) in &chosen {
                        terminal.update(cx, |t, cx| t.run_text(&command, cx));
                    }
                    _ = this.update(cx, |this, cx| {
                        this.last_targets = chosen.iter().map(|(_, t, _)| t.entity_id()).collect();
                        // Show where it ran.
                        if let Some((_, terminal, id)) = chosen.first() {
                            this.select_tab(ActiveTab::Session(*id), window, cx);
                            terminal.focus_handle(cx).focus(window, cx);
                        }
                    });
                });
            })
        };
        let enter = submit.clone();
        let subscription = Rc::new(cx.subscribe_in(
            &form,
            window,
            move |_, _, _: &hexa_snippets::RunFormSubmit, window, cx| enter(window, cx),
        ));

        let title: SharedString = hexa_i18n::tf!("Run {name}", "Jalankan {name}").into();
        window.open_dialog(cx, move |dialog, _, cx| {
            let submit = submit.clone();
            let _keep = subscription.clone();
            dialog
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .close_button(false)
                .child(form.clone())
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("cancel")
                                .label(hexa_i18n::t("Cancel", "Batal"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("run")
                                .primary()
                                .label(hexa_i18n::t("Run", "Jalankan"))
                                .on_click(move |_, window, cx| submit(window, cx)),
                        ),
                )
        });
        if let Some(first) = first {
            window.defer(cx, move |window, cx| first.focus(window, cx));
        }
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    /// Runs `f` on the workspace after the current event (menus and the
    /// title bar call back from outside the workspace's own update).
    fn later(
        this: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let this = this.clone();
        window.defer(cx, move |window, cx| {
            _ = this.update(cx, |this, cx| f(this, window, cx));
        });
    }

    fn render_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        div().id("app-menu").occlude().child(
            Button::new("app-menu-button")
                .ghost()
                .small()
                .icon(IconName::Menu)
                .accessibility_label("Menu")
                .dropdown_menu(move |menu, _, _| {
                    let item = |label: &'static str,
                                f: fn(&mut Workspace, &mut Window, &mut Context<Workspace>)| {
                        let this = this.clone();
                        PopupMenuItem::new(label)
                            .on_click(move |_, window, cx| Self::later(&this, window, cx, f))
                    };
                    menu.item(item("Command palette", crate::palette::open))
                        .item(item(
                            hexa_i18n::t("New local terminal", "Terminal lokal baru"),
                            |ws, w, cx| ws.open_terminal(w, cx),
                        ))
                        .separator()
                        .item(item(hexa_i18n::t("Settings", "Pengaturan"), |ws, w, cx| {
                            ws.open_section(Section::Settings, w, cx)
                        }))
                        .item(item(
                            hexa_i18n::t("Change shortcuts", "Ubah shortcut"),
                            |ws, w, cx| ws.open_shortcut_settings(w, cx),
                        ))
                        .item(item(
                            hexa_i18n::t("Switch light/dark theme", "Ganti tema terang/gelap"),
                            |ws, w, cx| ws.toggle_theme(w, cx),
                        ))
                        .separator()
                        .item(item(
                            hexa_i18n::t("Check for updates", "Cek pembaruan"),
                            |_, _, cx| crate::updater::check_now(cx),
                        ))
                        .item(item(
                            hexa_i18n::t("About Hexa", "Tentang Hexa"),
                            |ws, w, cx| ws.open_about(w, cx),
                        ))
                }),
        )
    }

    fn render_title_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let connecting = self
            .tabs
            .iter()
            .any(|t| t.state(cx) == SshState::Connecting);
        let pulse = if connecting {
            connecting_pulse(window, cx)
        } else {
            1.0
        };
        let theme = cx.theme().clone();
        let active_tab = self.active_tab;
        let in_session = matches!(active_tab, ActiveTab::Session(_));

        let chip = |id: ElementId, active: bool| {
            h_flex()
                .id(id)
                .occlude()
                .flex_shrink_0()
                .h(rems(2.))
                .px_3()
                .gap_2()
                .items_center()
                .rounded(theme.radius_lg)
                .cursor_pointer()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if active { theme.tab_active } else { theme.tab })
                .text_color(if active {
                    theme.tab_active_foreground
                } else {
                    theme.tab_foreground
                })
                .when(!active, |this| {
                    this.hover(|this| this.bg(theme.secondary_hover))
                })
        };

        let this = cx.entity().downgrade();
        let shortcuts = tab_actions();
        let sessions: Vec<AnyElement> = self
            .groups
            .iter()
            .enumerate()
            .filter_map(|(gx, group)| {
                let focused = group.focused;
                let tab = self.pane(focused)?;
                let key = group.key;
                let several = group.len() > 1;
                let active =
                    matches!(active_tab, ActiveTab::Session(a) if group.layout.contains(a));
                let states: Vec<SshState> = group
                    .layout
                    .leaves()
                    .into_iter()
                    .filter_map(|id| self.pane(id).map(|t| t.state(cx)))
                    .collect();
                let state = if states.contains(&SshState::Connecting) {
                    SshState::Connecting
                } else if states.contains(&SshState::Connected) {
                    SshState::Connected
                } else {
                    SshState::Closed
                };
                let icon = if several {
                    IconName::LayoutGrid
                } else {
                    tab.icon(cx)
                };
                let os = if several { None } else { tab.os(cx) };
                let dot = match state {
                    // Amber while connecting (PRD 7.2), green when up, grey once closed.
                    SshState::Connecting => theme.warning.opacity(pulse),
                    SshState::Closed => theme.muted_foreground,
                    SshState::Connected => theme.success,
                };
                let renaming = self
                    .renaming
                    .as_ref()
                    .filter(|(k, _, _)| *k == key)
                    .map(|(_, input, _)| input.clone());
                let label: SharedString = match &group.name {
                    Some(name) => name.clone(),
                    None if several => hexa_i18n::t("Workspace", "Workspace").into(),
                    None => tab.label(cx),
                };
                let broadcast = group.broadcast;
                let can_again = tab.again(cx).is_some();
                let this = this.clone();
                // Vaults and SFTP are tabs 1 and 2.
                let shortcut = shortcuts.get(gx + 2).map(|a| a.boxed_clone());
                let tip = label.clone();
                Some(
                    chip(("session-tab", key).into(), active)
                        .tooltip(move |window, cx| {
                            let mut tooltip =
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone());
                            if let Some(action) = &shortcut {
                                tooltip = tooltip.action(action.as_ref(), None);
                            }
                            tooltip.build(window, cx)
                        })
                        .group("session-tab")
                        .pl_1p5()
                        .pr_1()
                        .max_w(rems(14.))
                        .when(active, |this| this.min_w(rems(12.)))
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            this.select_tab(ActiveTab::Session(focused), window, cx);
                            if e.click_count() == 2 {
                                this.rename_group(focused, window, cx);
                            }
                        }))
                        .when(self.dragging == Some((focused, false)), |this| {
                            this.opacity(0.5)
                        })
                        .on_drag(
                            DraggedTab {
                                pane: focused,
                                label: label.clone(),
                                single: false,
                                offset: Point::default(),
                            },
                            Self::drag_preview(cx.entity().downgrade()),
                        )
                        .on_drag_move::<DraggedTab>(cx.listener(
                            move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                                let dragged = e.drag(cx);
                                if !dragged.single {
                                    let pane = dragged.pane;
                                    this.drag_tab_past(
                                        pane,
                                        focused,
                                        e.bounds,
                                        e.event.position,
                                        cx,
                                    );
                                }
                            },
                        ))
                        .debug_selector(|| format!("session-tab-{key}"))
                        .context_menu(move |menu, _, cx| {
                            let menu =
                                tab_menu(menu, &this, focused, several, broadcast, can_again);
                            with_plugin_items(menu, &this, MenuPlace::Tab, focused, cx)
                        })
                        // Like Termius: the host's logo, or a close button on
                        // the tab in front (and on hover).
                        .child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .size(rems(1.25))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(!active, |this| {
                                    this.child(match &os {
                                        Some(os) => hexa_theme::os::host_tile(os, rems(1.25), cx)
                                            .into_any_element(),
                                        None => Icon::new(icon).small().into_any_element(),
                                    })
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(theme.radius)
                                        .bg(if active { theme.tab_active } else { theme.tab })
                                        .when(!active, |this| {
                                            this.invisible()
                                                .group_hover("session-tab", |this| this.visible())
                                        })
                                        .child(
                                            Button::new(("close-tab", key))
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Close)
                                                .tooltip(hexa_i18n::t("Close tab", "Tutup tab"))
                                                .accessibility_label(hexa_i18n::t(
                                                    "Close tab",
                                                    "Tutup tab",
                                                ))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.close_group(focused, window, cx)
                                                    },
                                                )),
                                        ),
                                ),
                        )
                        .map(|this| match renaming {
                            Some(input) => this.child(
                                div()
                                    .id(("rename-tab", key))
                                    .w(rems(9.))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                        if e.keystroke.key == "escape" {
                                            this.finish_rename(false, cx);
                                        }
                                    }))
                                    .child(Input::new(&input).xsmall().appearance(false)),
                            ),
                            None => this.child(div().min_w_0().truncate().child(label)),
                        })
                        .when(broadcast, |this| {
                            this.child(
                                Icon::new(IconName::Split)
                                    .xsmall()
                                    .text_color(theme.warning),
                            )
                        })
                        // The session's state, on the tab in front only.
                        .when(active, |this| {
                            this.child(div().flex_1()).child(
                                div()
                                    .id(("save-template", key))
                                    .flex_shrink_0()
                                    .p_1()
                                    .rounded(theme.radius)
                                    // A template is a layout of several sessions;
                                    // on one session the dot is only its state.
                                    .when(several, |this| {
                                        this.cursor_pointer()
                                            .hover(|s| s.bg(theme.secondary_hover))
                                            .tooltip(|window, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    hexa_i18n::t(
                                                        "Save as workspace template",
                                                        "Simpan sebagai template workspace",
                                                    ),
                                                )
                                                .build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.save_template(focused, window, cx)
                                            }))
                                    })
                                    .child(div().size(rems(0.5)).rounded_full().bg(dot)),
                            )
                        })
                        .into_any_element(),
                )
            })
            .collect();

        let plugin_chips: Vec<AnyElement> =
            self.plugin_tabs
                .iter()
                .map(|t| t.key)
                .filter_map(|key| {
                    let (_, page) = self.plugin_tab(key, cx)?;
                    let tab = ActiveTab::Plugin(key);
                    Some(
                        chip(("tab-plugin", key).into(), active_tab == tab)
                            .pl_1p5()
                            .max_w(rems(14.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_tab(tab, window, cx)
                            }))
                            .child(
                                Button::new(("close-plugin-tab", key))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip(hexa_i18n::t("Close tab", "Tutup tab"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_plugin_tab(key, window, cx)
                                    })),
                            )
                            .child(div().min_w_0().truncate().child(page.title))
                            .into_any_element(),
                    )
                })
                .collect();

        TitleBar::new().h(rems(3.)).child(
            h_flex()
                .w_full()
                .h_full()
                .min_w_0()
                .gap_1p5()
                .pr_1()
                .items_center()
                .child(self.render_menu_button(cx))
                .child(
                    chip("tab-vaults".into(), active_tab == ActiveTab::Vaults)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.select_tab(ActiveTab::Vaults, window, cx)
                        }))
                        .child(Icon::new(IconName::ShieldCheck).small())
                        .child("Vaults"),
                )
                .child(
                    chip("tab-sftp".into(), active_tab == ActiveTab::Sftp)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.select_tab(ActiveTab::Sftp, window, cx)
                        }))
                        .child(Icon::new(IconName::Folder).small())
                        .child("SFTP"),
                )
                .when(!sessions.is_empty(), |this| {
                    this.child(div().flex_shrink_0().w_px().h(rems(1.25)).bg(theme.border))
                })
                .child(h_flex().min_w_0().gap_1p5().children(sessions))
                .when(self.new_tab, |this| {
                    let active = active_tab == ActiveTab::NewTab;
                    this.child(
                        chip("tab-new".into(), active)
                            .pl_1p5()
                            .when(active, |this| this.min_w(rems(12.)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_tab(ActiveTab::NewTab, window, cx)
                            }))
                            .child(
                                Button::new("close-new-tab")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip(hexa_i18n::t("Close tab", "Tutup tab"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_new_tab(window, cx)
                                    })),
                            )
                            .child(hexa_i18n::t("New Tab", "Tab Baru")),
                    )
                })
                .when(self.about, |this| {
                    let active = active_tab == ActiveTab::About;
                    this.child(
                        chip("tab-about".into(), active)
                            .pl_1p5()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_tab(ActiveTab::About, window, cx)
                            }))
                            .child(
                                Button::new("close-about-tab")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip(hexa_i18n::t("Close tab", "Tutup tab"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_about(window, cx)
                                    })),
                            )
                            .child(hexa_i18n::t("About", "Tentang")),
                    )
                })
                .children(plugin_chips)
                .child(self.detach_zone("detach-zone-tabs", cx))
                .child(
                    div().id("new-tab").occlude().flex_shrink_0().child(
                        Button::new("new-tab-button")
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .tooltip(hexa_i18n::t(
                                "New tab: a host or a local terminal",
                                "Tab baru: host atau terminal lokal",
                            ))
                            .accessibility_label(hexa_i18n::t("New tab", "Tab baru"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_new_tab(window, cx)),
                            ),
                    ),
                )
                .child(div().flex_1())
                .children(self.plugin_toolbar(cx))
                .when(in_session, |this| {
                    let open = self.side_panel;
                    this.child(
                        div()
                            .id("side-panel-toggle")
                            .occlude()
                            .flex_shrink_0()
                            .child(
                                Button::new("side-panel-button")
                                    .ghost()
                                    .small()
                                    .selected(open)
                                    .icon(IconName::PanelRight)
                                    .tooltip(if open {
                                        hexa_i18n::t("Hide snippets panel", "Tutup panel snippet")
                                    } else {
                                        hexa_i18n::t("Show snippets panel", "Buka panel snippet")
                                    })
                                    .accessibility_label(hexa_i18n::t(
                                        "Snippets panel",
                                        "Panel snippet",
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.side_panel = !this.side_panel;
                                        cx.notify();
                                    })),
                            ),
                    )
                }),
        )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let collapsed = self.sidebar_collapsed;
        v_flex()
            .id("sidebar")
            .h_full()
            .flex_shrink_0()
            .w(if collapsed { rems(3.75) } else { rems(11.5) })
            .p_2()
            .gap_1()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .children(self.sidebar_pages(cx).into_iter().map(|page| {
                let active = page.active;
                let target = page.target;
                h_flex()
                    .id(ElementId::Name(page.id))
                    .role(Role::Tab)
                    .aria_label(page.title.clone())
                    .aria_selected(active)
                    .h(rems(2.5))
                    .px_3()
                    .gap_3()
                    .items_center()
                    .rounded(theme.radius_lg)
                    .cursor_pointer()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.sidebar_foreground)
                    .when(active, |this| {
                        this.bg(theme.sidebar_accent)
                            .text_color(theme.sidebar_accent_foreground)
                    })
                    .when(!active, |this| {
                        this.hover(|this| this.bg(theme.secondary_hover))
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_page(&target, window, cx)),
                    )
                    .child(page.icon.small())
                    .when(!collapsed, |this| {
                        this.child(div().min_w_0().truncate().child(page.title))
                    })
            }))
    }

    /// The terminal of the session in front, for the side panel's tools.
    fn front_terminal(&self, cx: &App) -> Option<Entity<TerminalView>> {
        let ActiveTab::Session(id) = self.active_tab else {
            return None;
        };
        let pane = self.group_of(id).map(|g| g.focused).unwrap_or(id);
        self.tabs
            .iter()
            .find(|t| t.id() == pane)
            .and_then(|t| t.terminal(cx))
    }

    /// Next match of "Search terminal": `up` looks towards older output.
    fn find_next(&mut self, up: bool, cx: &mut Context<Self>) {
        let query = self.find.read(cx).value().to_string();
        let Some(terminal) = self.front_terminal(cx) else {
            return;
        };
        let hit = terminal.update(cx, |t, cx| t.find(&query, up, cx));
        self.find_missed = !query.is_empty() && !hit;
        cx.notify();
    }

    /// Tools, snippets and themes beside a session, as Termius has them.
    fn render_side_panel(&self, tab: EntityId, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let has_plugin_panel = !self.plugins.read(cx).ui().panels().is_empty();
        // The plugin tab goes away with the last panel.
        let side_tab = match self.side_tab {
            SideTab::Plugins if !has_plugin_panel => SideTab::Snippets,
            other => other,
        };
        let tab_button = |id: &'static str, icon: IconName, label: &'static str, value: SideTab| {
            Button::new(id)
                .ghost()
                .small()
                .flex_1()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .selected(side_tab == value)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.side_tab = value;
                    if value == SideTab::Find {
                        this.find.read(cx).focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                }))
        };
        v_flex()
            .id("side-panel")
            .w(rems(20.))
            .h_full()
            .flex_shrink_0()
            .p_3()
            .gap_3()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .gap_1()
                    .p_0p5()
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .child(tab_button(
                        "side-find-tab",
                        IconName::Search,
                        hexa_i18n::t("Tools", "Alat"),
                        SideTab::Find,
                    ))
                    .child(tab_button(
                        "side-snippets-tab",
                        IconName::Braces,
                        "Snippets",
                        SideTab::Snippets,
                    ))
                    .child(tab_button(
                        "side-themes-tab",
                        IconName::Palette,
                        hexa_i18n::t("Themes", "Tema"),
                        SideTab::Themes,
                    ))
                    .when(has_plugin_panel, |this| {
                        this.child(tab_button(
                            "side-plugins-tab",
                            IconName::Puzzle,
                            "Plugins",
                            SideTab::Plugins,
                        ))
                    }),
            )
            .map(|this| match side_tab {
                SideTab::Find => this.child(self.render_side_find(cx)),
                SideTab::Snippets => this.child(self.render_side_snippets(tab, cx)),
                SideTab::Themes => this.child(self.render_side_themes(cx)),
                SideTab::Plugins => this.child(self.render_side_plugins(cx)),
            })
    }

    fn render_side_find(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(hexa_i18n::t("Search terminal", "Cari di terminal")),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.find)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).small()),
                        ),
                    )
                    .child(
                        Button::new("find-up")
                            .ghost()
                            .small()
                            .icon(IconName::ChevronUp)
                            .tooltip(hexa_i18n::t("Older match (Enter)", "Hasil lebih lama (Enter)"))
                            .on_click(cx.listener(|this, _, _, cx| this.find_next(true, cx))),
                    )
                    .child(
                        Button::new("find-down")
                            .ghost()
                            .small()
                            .icon(IconName::ChevronDown)
                            .tooltip(hexa_i18n::t("Newer match (Shift+Enter)", "Hasil lebih baru (Shift+Enter)"))
                            .on_click(cx.listener(|this, _, _, cx| this.find_next(false, cx))),
                    ),
            )
            .when(self.find_missed, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(hexa_i18n::t("No matches", "Tidak ditemukan")),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(hexa_i18n::t(
                        "Searches the screen and scrollback. Lowercase ignores case.",
                        "Mencari di layar dan riwayat gulir. Huruf kecil mengabaikan besar-kecil huruf.",
                    )),
            )
    }

    /// Saves and applies the terminal colors and text size.
    fn set_terminal_style(&mut self, style: TerminalStyle, cx: &mut Context<Self>) {
        let _ = self
            .store
            .set_setting(SCHEME_KEY, style.scheme.map(|s| s.name));
        let size = style.font_size.map(|v| v.to_string());
        let _ = self.store.set_setting(FONT_SIZE_KEY, size.as_deref());
        let _ = self
            .store
            .set_setting(FONT_FAMILY_KEY, style.font_family.as_deref());
        TerminalStyle::set(style, cx);
    }

    fn font_step(
        delta: f32,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            let mut style = TerminalStyle::get(cx);
            let base = style
                .font_size
                .unwrap_or(f32::from(cx.theme().mono_font_size));
            style.font_size = Some((base + delta).clamp(*FONT_SIZES.start(), *FONT_SIZES.end()));
            this.set_terminal_style(style, cx);
        })
    }

    /// A menu of the installed monospaced fonts for every terminal.
    fn font_family_button(
        &self,
        style: &TerminalStyle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current: SharedString = style
            .font_family
            .clone()
            .unwrap_or_else(|| hexa_i18n::t("App default", "Bawaan aplikasi").into());
        let this = cx.entity().downgrade();
        Button::new("font-family")
            .ghost()
            .xsmall()
            .label(current)
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, cx| {
                let chosen = TerminalStyle::get(cx).font_family;
                let pick = |family: Option<SharedString>| {
                    let this = this.clone();
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let family = family.clone();
                        Workspace::later(&this, window, cx, move |ws, _, cx| {
                            let style = TerminalStyle {
                                font_family: family,
                                ..TerminalStyle::get(cx)
                            };
                            ws.set_terminal_style(style, cx);
                        });
                    }
                };
                let menu = menu
                    .item(
                        PopupMenuItem::new(hexa_i18n::t("App default", "Bawaan aplikasi"))
                            .checked(chosen.is_none())
                            .on_click(pick(None)),
                    )
                    .separator();
                mono_fonts(cx).into_iter().fold(menu, |menu, name| {
                    let checked = chosen.as_ref() == Some(&name);
                    menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(checked)
                            .on_click(pick(Some(name))),
                    )
                })
            })
    }

    fn render_side_themes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let style = TerminalStyle::get(cx);
        let size = style.font_size.unwrap_or(f32::from(theme.mono_font_size));
        let current = match self.active_tab {
            ActiveTab::Session(id) => self.scheme_of(id, cx),
            _ => style.scheme,
        };
        let in_session = matches!(self.active_tab, ActiveTab::Session(_));
        let (base_bg, base_fg) = crate::chrome::base(cx);
        let hexa = (
            None,
            "Hexa",
            base_bg,
            base_fg,
            [
                theme.red,
                theme.green,
                theme.yellow,
                theme.blue,
                theme.magenta,
                theme.cyan,
            ],
        );
        let choices = std::iter::once(hexa).chain(hexa_terminal::schemes().into_iter().map(|s| {
            (
                Some(s),
                s.name,
                s.background(),
                s.foreground(),
                [
                    s.ansi(1),
                    s.ansi(2),
                    s.ansi(3),
                    s.ansi(4),
                    s.ansi(5),
                    s.ansi(6),
                ],
            )
        }));
        v_flex()
            .id("side-themes")
            .flex_1()
            .min_h_0()
            .gap_3()
            .overflow_y_scrollbar()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(hexa_i18n::t("Font", "Font")),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_sm().child(hexa_i18n::t("Typeface", "Jenis huruf")))
                    .child(self.font_family_button(&style, cx)),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_sm().child(hexa_i18n::t("Text size", "Ukuran teks")))
                    .child(
                        Button::new("font-smaller")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Minus)
                            .tooltip(hexa_i18n::t("Smaller", "Lebih kecil"))
                            .disabled(size <= *FONT_SIZES.start())
                            .on_click(Self::font_step(-1., cx)),
                    )
                    .child(
                        div()
                            .min_w(rems(2.))
                            .text_center()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(format!("{size}")),
                    )
                    .child(
                        Button::new("font-larger")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .tooltip(hexa_i18n::t("Larger", "Lebih besar"))
                            .disabled(size >= *FONT_SIZES.end())
                            .on_click(Self::font_step(1., cx)),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t("Themes", "Tema")),
                    )
                    .child(
                        Button::new("scheme-add")
                            .ghost()
                            .xsmall()
                            .icon(IconName::FolderOpen)
                            .label(hexa_i18n::t("Add theme", "Tambah tema"))
                            .tooltip(hexa_i18n::t(
                                "Opens the themes folder: put a .json theme there and restart Hexa",
                                "Membuka folder tema: taruh file tema .json di sana lalu buka ulang Hexa",
                            ))
                            .on_click(|_, _, cx| {
                                if let Some(dir) = hexa_terminal::user_themes_dir()
                                    && std::fs::create_dir_all(&dir).is_ok()
                                {
                                    cx.open_with_system(&dir);
                                }
                            }),
                    ),
            )
            .when(in_session, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(hexa_i18n::t(
                                    "Applies to this terminal",
                                    "Berlaku untuk terminal ini",
                                )),
                        )
                        .child(
                            Button::new("scheme-default")
                                .ghost()
                                .xsmall()
                                .label(hexa_i18n::t("Make default", "Jadikan bawaan"))
                                .tooltip(hexa_i18n::t(
                                    "Use these colors for new sessions",
                                    "Pakai warna ini untuk sesi baru",
                                ))
                                .disabled(current.map(|s| s.name) == style.scheme.map(|s| s.name))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let style = TerminalStyle { scheme: current, ..TerminalStyle::get(cx) };
                                    this.set_terminal_style(style, cx);
                                })),
                        ),
                )
            })
            .child(v_flex().gap_1().children(choices.enumerate().map(
                |(ix, (scheme, name, bg, fg, colors))| {
                    let selected = current.map(|s| s.name) == scheme.map(|s| s.name);
                    h_flex()
                        .id(("scheme", ix))
                        .role(Role::RadioButton)
                        .aria_label(name)
                        .aria_selected(selected)
                        .gap_3()
                        .p_1p5()
                        .rounded(theme.radius_lg)
                        .cursor_pointer()
                        .when(selected, |this| this.bg(theme.secondary))
                        .hover(|this| this.bg(theme.secondary_hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_scheme(scheme, cx)))
                        .child(
                            v_flex()
                                .flex_shrink_0()
                                .w(rems(4.5))
                                .h(rems(2.75))
                                .p_1()
                                .gap_0p5()
                                .rounded(theme.radius)
                                .border_1()
                                .border_color(if selected { theme.ring } else { theme.sidebar_border })
                                .bg(bg)
                                .text_xs()
                                .font_family(theme.mono_font_family.clone())
                                .child(
                                    h_flex()
                                        .gap_0p5()
                                        .child(div().text_color(colors[1]).child("$"))
                                        .child(div().text_color(fg).child("ls")),
                                )
                                .child(h_flex().gap_0p5().children(
                                    colors.into_iter().map(|c| div().size(rems(0.4)).rounded_full().bg(c)),
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(if selected { theme.foreground } else { theme.muted_foreground })
                                .child(if scheme.is_none() {
                                    hexa_i18n::t("Hexa (follows app)", "Hexa (ikut aplikasi)")
                                } else {
                                    name
                                }),
                        )
                        .when(selected, |this| {
                            this.child(Icon::new(IconName::Check).small().text_color(theme.primary))
                        })
                },
            )))
    }

    fn render_side_snippets(&self, tab: EntityId, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self.side_snippet_search.read(cx).value().to_lowercase();
        let all = self.store.snippets().unwrap_or_default();
        let empty = all.is_empty();
        let mut snippets: Vec<_> = all
            .into_iter()
            .filter(|s| {
                query.is_empty()
                    || s.name.to_lowercase().contains(&query)
                    || s.body.to_lowercase().contains(&query)
                    || s.package.to_lowercase().contains(&query)
            })
            .collect();
        // Loose snippets first, then each package under its name.
        snippets.sort_by_key(|s| {
            (
                !s.package.is_empty(),
                s.package.to_lowercase(),
                s.name.to_lowercase(),
            )
        });
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut package: Option<String> = None;
        for snippet in snippets {
            if !snippet.package.is_empty() && package.as_deref() != Some(snippet.package.as_str()) {
                package = Some(snippet.package.clone());
                rows.push(
                    h_flex()
                        .pt_2()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(IconName::Folder).xsmall())
                        .child(snippet.package.clone())
                        .into_any_element(),
                );
            }
            let id = snippet.id;
            let first_line = snippet.body.lines().next().unwrap_or("").to_string();
            rows.push(
                v_flex()
                    .id(("side-snippet", id as u64))
                    .role(Role::Button)
                    .aria_label(hexa_i18n::tf!("Run {}", "Jalankan {}", snippet.name))
                    .px_3()
                    .py_2()
                    .rounded(theme.radius_lg)
                    .bg(theme.secondary)
                    .cursor_pointer()
                    .hover(|this| this.bg(theme.secondary_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_snippet_in(id, tab, window, cx)
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(snippet.name),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(first_line),
                    )
                    .into_any_element(),
            );
        }
        let no_match = !empty && rows.is_empty();
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.side_snippet_search)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).small()),
                        ),
                    )
                    .child(
                        Button::new("manage-snippets")
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .tooltip(hexa_i18n::t("New snippet", "Snippet baru"))
                            .accessibility_label(hexa_i18n::t("New snippet", "Snippet baru"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_section(Section::Snippets, window, cx)
                            })),
                    ),
            )
            .when(empty, |this| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(hexa_i18n::t("No snippets yet. Save commands you use often, then run them from here.", "Belum ada snippet. Simpan perintah yang sering dipakai, lalu jalankan dari sini.")),
                )
            })
            .when(no_match, |this| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(hexa_i18n::t("No snippets match.", "Tidak ada snippet yang cocok.")),
                )
            })
            .child(
                v_flex()
                    .id("side-snippets")
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .overflow_y_scrollbar()
                    .children(rows),
            )
    }

    /// Runs a snippet in one session: at once when it has no variables,
    /// through the form otherwise.
    fn run_snippet_in(
        &mut self,
        id: i64,
        tab: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self
            .tabs
            .iter()
            .find(|t| t.id() == tab)
            .and_then(|t| t.terminal(cx))
        else {
            return;
        };
        let Some(snippet) = self.store.snippet(id).ok().flatten() else {
            return;
        };
        if variables(&snippet.body).is_empty() {
            terminal.update(cx, |t, cx| t.run_text(&snippet.body, cx));
            terminal.focus_handle(cx).focus(window, cx);
        } else {
            self.last_targets = vec![terminal.entity_id()];
            self.run_snippet(id, window, cx);
        }
    }

    fn render_sftp(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(panel) = &self.sftp {
            return panel.clone().into_any_element();
        }
        let theme = cx.theme().clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .size_12()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme.radius_lg)
                    .bg(theme.secondary)
                    .child(Icon::new(IconName::Folder)),
            )
            .child(div().pt_2().font_weight(FontWeight::SEMIBOLD).child(hexa_i18n::t("Connect to host", "Konek ke host")))
            .child(
                div()
                    .max_w(rems(20.))
                    .text_sm()
                    .text_center()
                    .text_color(theme.muted_foreground)
                    .child(hexa_i18n::t("Start by connecting to a saved host to manage your files with SFTP.", "Mulai dengan menyambung ke host tersimpan untuk mengelola file lewat SFTP.")),
            )
            .child(
                div().pt_2().child(
                    Button::new("sftp-select-host")
                        .label(hexa_i18n::t("Select host", "Pilih host"))
                        .on_click(cx.listener(|this, _, window, cx| crate::palette::open(this, window, cx))),
                ),
            )
            .into_any_element()
    }

    fn render_layout(
        &self,
        layout: &Layout,
        focused: EntityId,
        key: u64,
        path: Vec<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match layout {
            Layout::Leaf(id) => self.render_pane(*id, focused, cx),
            Layout::Split {
                row,
                children,
                sizes,
            } => {
                let row = *row;
                let here = path.clone();
                let mut split = div()
                    .id(SharedString::from(format!("split-{key}-{path:?}")))
                    .flex()
                    .when(row, |this| this.flex_row())
                    .when(!row, |this| this.flex_col())
                    .size_full()
                    .on_drag_move::<DraggedDivider>(cx.listener(
                        move |this, e: &DragMoveEvent<DraggedDivider>, _, cx| {
                            let d = e.drag(cx).clone();
                            if d.group != key || d.path != here {
                                return;
                            }
                            let (b, at) = (e.bounds, e.event.position);
                            let position = if row {
                                f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.)
                            } else {
                                f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.)
                            };
                            this.resizing = true;
                            if let Some(g) = this.groups.iter_mut().find(|g| g.key == key)
                                && g.layout.resize(&d.path, d.ix, position)
                            {
                                cx.notify();
                            }
                        },
                    ));
                for (ix, (child, size)) in children.iter().zip(sizes).enumerate() {
                    if ix > 0 {
                        split = split.child(self.divider(key, &path, ix - 1, row, cx));
                    }
                    let mut child_path = path.clone();
                    child_path.push(ix);
                    split = split.child(
                        div()
                            .flex_basis(relative(0.))
                            .flex_grow(*size)
                            .min_w_0()
                            .min_h_0()
                            .when(row, |this| this.h_full())
                            .when(!row, |this| this.w_full())
                            .child(self.render_layout(child, focused, key, child_path, cx)),
                    );
                }
                split.into_any_element()
            }
        }
    }

    /// One session of a split tab: a header naming it, with its own
    /// broadcast, maximize and close buttons, around the terminal.
    fn render_pane(&self, id: EntityId, focused: EntityId, cx: &mut Context<Self>) -> AnyElement {
        let Some(tab) = self.pane(id).cloned() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let active = id == focused;
        let broadcast = self.group_of(id).is_some_and(|g| g.broadcast);
        let key = id.as_u64();
        let dropped = tab.can_reconnect(cx);
        let group_name: SharedString = format!("pane-{key}").into();
        // The header shares the terminal's colors, so the pane reads as one piece.
        let (pane_bg, pane_fg) = self
            .scheme_of(id, cx)
            .map_or((theme.background, theme.foreground), |s| {
                (s.background(), s.foreground())
            });
        let pane = v_flex()
            .id(("pane", key))
            .when(self.dragging == Some((id, true)), |this| this.opacity(0.4))
            .group(group_name.clone())
            .size_full()
            .overflow_hidden()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(if dropped {
                theme.danger
            } else if active {
                theme.muted_foreground
            } else {
                theme.border
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if this.active_tab != ActiveTab::Session(id) {
                        this.select_tab(ActiveTab::Session(id), window, cx);
                    }
                }),
            )
            .child(
                h_flex()
                    .id(("pane-head", key))
                    .flex_shrink_0()
                    .h(rems(2.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .bg(pane_bg)
                    .text_color(pane_fg)
                    .cursor_pointer()
                    .on_drag(
                        DraggedTab {
                            pane: id,
                            label: tab.label(cx),
                            single: true,
                            offset: Point::default(),
                        },
                        Self::drag_preview(cx.entity().downgrade()),
                    )
                    .child(
                        match tab
                            .os(cx)
                            .and_then(|os| hexa_theme::os::host_logo(&os, rems(0.875)))
                        {
                            Some(logo) => logo.text_color(pane_fg).into_any_element(),
                            None => Icon::new(tab.icon(cx))
                                .xsmall()
                                .text_color(pane_fg)
                                .into_any_element(),
                        },
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(tab.label(cx)),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(tab.subtitle(cx)),
                    )
                    .when(dropped, |this| {
                        let tab = tab.clone();
                        this.child(
                            Button::new(("pane-reconnect", key))
                                .ghost()
                                .xsmall()
                                .text_color(theme.danger)
                                .icon(IconName::RotateCcw)
                                .label(hexa_i18n::t("Reconnect", "Sambung ulang"))
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    if let SessionTab::Ssh(panel) = &tab {
                                        panel.update(cx, |p, cx| p.reconnect(window, cx));
                                    }
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .gap_1()
                            .when(!active && !broadcast, |this| {
                                this.invisible()
                                    .group_hover(group_name.clone(), |this| this.visible())
                            })
                            .child(
                                Button::new(("pane-broadcast", key))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Split)
                                    .when(broadcast, |b| b.text_color(theme.warning))
                                    .selected(broadcast)
                                    .tooltip(hexa_i18n::t(
                                        "Type in every session of this tab at once",
                                        "Ketik di semua sesi tab ini sekaligus",
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_broadcast(id, cx)
                                    })),
                            )
                            .child(
                                Button::new(("pane-maximize", key))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Expand)
                                    .tooltip(hexa_i18n::t("Maximize", "Perbesar"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_maximized(id, window, cx)
                                    })),
                            )
                            .child(
                                Button::new(("pane-close", key))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip(hexa_i18n::t("Close", "Tutup"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.close_tab(id, window, cx)
                                    })),
                            ),
                    ),
            )
            .child(div().relative().flex_1().min_h_0().child(tab.view()));
        let this = cx.entity().downgrade();
        let can_again = tab.again(cx).is_some();
        self.droppable(pane, id, cx)
            .context_menu(move |menu, _, cx| {
                let menu = pane_menu(menu, &this, id, broadcast, can_again);
                with_plugin_items(menu, &this, MenuPlace::Terminal, id, cx)
            })
            .into_any_element()
    }

    /// A maximized tab: the sessions listed on the left, the chosen one
    /// filling the rest.
    fn render_maximized(&self, focused: EntityId, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(group) = self.group_of(focused) else {
            return div().into_any_element();
        };
        let ids = group.layout.leaves();
        let broadcast = group.broadcast;
        let rows: Vec<AnyElement> = ids
            .iter()
            .filter_map(|id| {
                let id = *id;
                let tab = self.pane(id)?;
                let active = id == focused;
                Some(
                    v_flex()
                        .id(("pane-row", id.as_u64()))
                        .px_3()
                        .py_2()
                        .rounded(theme.radius_lg)
                        .cursor_pointer()
                        .when(active, |this| this.bg(theme.secondary))
                        .hover(|this| this.bg(theme.secondary_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_tab(ActiveTab::Session(id), window, cx)
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .text_sm()
                                .child(Icon::new(tab.icon(cx)).xsmall())
                                .child(div().truncate().child(tab.label(cx))),
                        )
                        .child(
                            div()
                                .pl_5()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(tab.subtitle(cx)),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        let view = self.pane(focused).map(|t| t.view());
        h_flex()
            .size_full()
            .child(
                v_flex()
                    .w(rems(15.))
                    .h_full()
                    .flex_shrink_0()
                    .p_2()
                    .gap_1()
                    .bg(theme.sidebar)
                    .border_r_1()
                    .border_color(theme.sidebar_border)
                    .child(
                        h_flex()
                            .px_2()
                            .pb_2()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(hexa_i18n::tf!(
                                        "Terminals · {}",
                                        "Terminal · {}",
                                        ids.len()
                                    )),
                            )
                            .child(
                                Button::new("restore-split")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Minimize)
                                    .tooltip(hexa_i18n::t(
                                        "Back to split view",
                                        "Kembali ke tampilan terbagi",
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_maximized(focused, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("list-broadcast")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Radio)
                                    .selected(broadcast)
                                    .tooltip("Broadcast")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_broadcast(focused, cx)
                                    })),
                            ),
                    )
                    .children(rows),
            )
            .child(div().flex_1().min_w_0().h_full().children(view))
            .into_any_element()
    }

    /// Termius' New Tab: a search box, the saved workspace templates and
    /// the hosts connected to lately.
    fn render_new_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let hosts = self.store.hosts().unwrap_or_default();
        let groups = self.store.groups().unwrap_or_default();
        let group_path = |id: Option<i64>| -> String {
            let mut parts = Vec::new();
            let mut next = id;
            while let Some(id) = next {
                let Some(group) = groups.iter().find(|g| g.id == id) else {
                    break;
                };
                parts.push(group.name.clone());
                next = group.parent_id;
                if parts.len() > groups.len() {
                    break;
                }
            }
            parts.reverse();
            parts.join(" / ")
        };
        // Hosts by when they were last opened; every host when none was yet.
        let mut recent: Vec<i64> = Vec::new();
        for entry in self.store.history().unwrap_or_default() {
            if let Some(id) = entry.host_id
                && entry.kind == "ssh"
                && !recent.contains(&id)
                && hosts.iter().any(|h| h.id == id)
            {
                recent.push(id);
            }
        }
        if recent.is_empty() {
            recent = hosts.iter().map(|h| h.id).collect();
        }
        let saved = templates::templates(&self.store);
        let can_restore = templates::has_closed(&self.store);
        let picking = self.picking.clone();

        let card = |title: &'static str| {
            v_flex()
                .gap_1()
                .p_4()
                .rounded(theme.radius_lg)
                .bg(theme.secondary)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        };
        let row = |id: ElementId| {
            h_flex()
                .id(id)
                .gap_3()
                .px_3()
                .py_2()
                .items_center()
                .rounded(theme.radius)
                .cursor_pointer()
                .hover(|s| s.bg(theme.secondary_active))
        };

        let renaming = self
            .renaming_template
            .as_ref()
            .map(|(key, input, _)| (key.clone(), input.clone()));
        let template_rows: Vec<AnyElement> = saved
            .into_iter()
            .enumerate()
            .map(|(ix, template)| {
                let count = template.plan.leaves().len();
                let key = template.key.clone();
                let name = template.name.clone();
                let plan = template.plan.clone();
                let group: SharedString = format!("template-row-{ix}").into();
                let editing = renaming
                    .as_ref()
                    .filter(|(k, _)| *k == key)
                    .map(|(_, input)| input.clone());
                let (rename_key, rename_name, delete_key) =
                    (key.clone(), name.clone(), key.clone());
                row(("template", ix).into())
                    .group(group.clone())
                    .bg(theme.secondary_hover)
                    .when(editing.is_none(), |this| {
                        this.on_click(cx.listener(move |this, _, window, cx| {
                            this.open_plan(Some(name.clone()), plan.clone(), window, cx)
                        }))
                    })
                    .child(
                        div()
                            .size(rems(1.5))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(theme.radius)
                            .bg(theme.background)
                            .text_color(theme.success)
                            .child(Icon::new(IconName::LayoutGrid).xsmall()),
                    )
                    .child(match editing {
                        Some(input) => div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&input).small())
                            .into_any_element(),
                        None => div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(template.name)
                            .into_any_element(),
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .group_hover(group.clone(), |this| this.invisible())
                            .child(if count == 1 {
                                hexa_i18n::t("1 connection", "1 koneksi").to_string()
                            } else {
                                hexa_i18n::tf!("{count} connections", "{count} koneksi")
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .invisible()
                            .group_hover(group, |this| this.visible())
                            .child(
                                Button::new(("template-rename", ix))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Pencil)
                                    .tooltip(hexa_i18n::t("Rename", "Ganti nama"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.rename_template(
                                            rename_key.clone(),
                                            rename_name.clone(),
                                            window,
                                            cx,
                                        )
                                    })),
                            )
                            .child(
                                Button::new(("template-delete", ix))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .tooltip(hexa_i18n::t("Delete", "Hapus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        if let Err(err) =
                                            templates::delete_template(&this.store, &delete_key)
                                        {
                                            window.push_notification(
                                                Notification::error(err.to_string()),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        let host_rows: Vec<AnyElement> = recent
            .into_iter()
            .filter_map(|id| hosts.iter().find(|h| h.id == id))
            .take(30)
            .enumerate()
            .map(|(ix, host)| {
                let id = host.id;
                let picked = picking.as_ref().map(|p| p.contains(&id));
                row(("recent-host", id as u64).into())
                    .when(ix % 2 == 1, |this| this.bg(theme.secondary_hover))
                    .when(picked == Some(true), |this| this.bg(theme.secondary_active))
                    .on_click(
                        cx.listener(move |this, _, window, cx| match this.picking.as_mut() {
                            Some(picked) => {
                                if let Some(ix) = picked.iter().position(|p| *p == id) {
                                    picked.remove(ix);
                                } else {
                                    picked.push(id);
                                }
                                cx.notify();
                            }
                            None => this.open_from_new_tab(id, window, cx),
                        }),
                    )
                    .child(if host.os.is_empty() {
                        div()
                            .size(rems(1.5))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(theme.radius)
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .child(Icon::new(IconName::Server).xsmall())
                    } else {
                        hexa_theme::os::host_tile(&host.os, rems(1.5), cx)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(host.label.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(group_path(host.group_id)),
                    )
                    .when_some(picked, |this, picked| {
                        this.child(
                            Icon::new(if picked {
                                IconName::CircleCheck
                            } else {
                                IconName::CircleDashed
                            })
                            .small()
                            .text_color(if picked {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            }),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        let picked_count = picking.as_ref().map_or(0, Vec::len);
        let recent_card = v_flex()
            .gap_1()
            .p_4()
            .rounded(theme.radius_lg)
            .bg(theme.secondary)
            .child(
                h_flex()
                    .gap_2()
                    .pb_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(hexa_i18n::t("Recent connections", "Koneksi terakhir")),
                    )
                    .child(
                        Button::new("create-workspace")
                            .small()
                            .selected(picking.is_some())
                            .label(hexa_i18n::t("Create a workspace", "Buat workspace"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.picking = if this.picking.is_some() {
                                    None
                                } else {
                                    Some(Vec::new())
                                };
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("restore-tab")
                            .small()
                            .disabled(!can_restore)
                            .label(hexa_i18n::t("Restore", "Pulihkan"))
                            .tooltip(hexa_i18n::t(
                                "Open the tab closed last again",
                                "Buka lagi tab yang terakhir ditutup",
                            ))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.restore_closed(window, cx)),
                            ),
                    ),
            )
            .when(picking.is_some(), |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .px_3()
                        .pb_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(hexa_i18n::t(
                                    "Pick the hosts to open side by side",
                                    "Pilih host yang dibuka berdampingan",
                                )),
                        )
                        .child(
                            Button::new("open-workspace")
                                .small()
                                .primary()
                                .disabled(picked_count < 2)
                                .label(hexa_i18n::tf!("Open {picked_count}", "Buka {picked_count}"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let Some(picked) = this.picking.take() else {
                                        return;
                                    };
                                    let share = 1. / picked.len() as f32;
                                    let plan = Plan::Split {
                                        row: true,
                                        sizes: vec![share; picked.len()],
                                        children: picked.into_iter().map(Plan::Host).collect(),
                                    };
                                    this.open_plan(None, plan, window, cx);
                                })),
                        ),
                )
            })
            .children(host_rows);

        div()
            .id("new-tab-page")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(56.))
                    .mx_auto()
                    .px_6()
                    .py_8()
                    .gap_5()
                    .child(
                        h_flex()
                            .id("new-tab-search")
                            .h(rems(2.75))
                            .px_3()
                            .gap_2()
                            .items_center()
                            .rounded(theme.radius_lg)
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted)
                            .cursor_text()
                            .text_color(theme.muted_foreground)
                            .on_click(cx.listener(|this, _, window, cx| {
                                crate::palette::open(this, window, cx)
                            }))
                            .child(Icon::new(IconName::Search).small())
                            .child(
                                div().flex_1().child(hexa_i18n::t(
                                    "Search hosts or tabs",
                                    "Cari host atau tab",
                                )),
                            )
                            .child(div().text_sm().child(crate::palette::OPEN_HINT)),
                    )
                    .when(!template_rows.is_empty(), |this| {
                        this.child(
                            card(hexa_i18n::t("Workspace templates", "Template workspace"))
                                .children(template_rows),
                        )
                    })
                    .child(recent_card),
            )
            .into_any_element()
    }

    fn render_content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.active_tab {
            ActiveTab::Vaults => h_flex()
                .size_full()
                .child(self.render_sidebar(cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.render_page(cx)),
                )
                .into_any_element(),
            ActiveTab::Sftp => self.render_sftp(cx),
            ActiveTab::NewTab => self.render_new_tab(cx),
            ActiveTab::About => crate::about::render(cx),
            ActiveTab::Plugin(key) => self.render_plugin_tab(key, cx),
            ActiveTab::Session(id) => {
                let Some(group) = self.group_of(id) else {
                    return div().into_any_element();
                };
                let body = if group.len() == 1 {
                    match self.pane(id) {
                        Some(tab) => {
                            let view = self.droppable(div().size_full().child(tab.view()), id, cx);
                            // A lone session has no menu of its own.
                            if self.has_plugin_menu(MenuPlace::Terminal, cx) {
                                let this = cx.entity().downgrade();
                                view.context_menu(move |menu, _, cx| {
                                    with_plugin_items(menu, &this, MenuPlace::Terminal, id, cx)
                                })
                                .into_any_element()
                            } else {
                                view.into_any_element()
                            }
                        }
                        None => div().into_any_element(),
                    }
                } else if group.maximized {
                    self.render_maximized(id, cx)
                } else {
                    // The pane being dragged leaves the layout while it moves,
                    // so the others show the space it would leave.
                    let layout = match self.dragging {
                        Some((dragged, true)) if group.layout.contains(dragged) => group
                            .layout
                            .clone()
                            .remove(dragged)
                            .unwrap_or_else(|| group.layout.clone()),
                        _ => group.layout.clone(),
                    };
                    let key = group.key;
                    div()
                        .size_full()
                        .p_2()
                        .child(self.render_layout(&layout, id, key, Vec::new(), cx))
                        .into_any_element()
                };
                h_flex()
                    .size_full()
                    .child(div().flex_1().min_w_0().h_full().child(body))
                    .when(self.side_panel, |this| {
                        this.child(self.render_side_panel(id, cx))
                    })
                    .into_any_element()
            }
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.drop_hint = None;
            self.resizing = false;
            self.dragging = None;
        }
        self.sync_chrome(window, cx);
        self.sync_plugin_sessions(window, cx);
        self.sync_plugin_theme(cx);
        self.sync_output_taps(cx);
        self.sync_plugin_inputs(window, cx);
        self.sync_plugin_tabs(window, cx);
        v_flex()
            .id("hexa-workspace")
            .track_focus(&self.focus_handle)
            .key_context("Workspace")
            .on_action(
                cx.listener(|this, _: &OpenLocalTerminal, window, cx| {
                    this.open_terminal(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, run: &RunPluginCommand, _, cx| {
                this.plugins.read(cx).run_command(&run.plugin, &run.command)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleTheme, window, cx| this.toggle_theme(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| {
                crate::palette::open(this, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ShowHosts, w, cx| this.open_section(Section::Hosts, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowVault, w, cx| this.open_section(Section::Vault, w, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowSnippets, w, cx| {
                this.open_section(Section::Snippets, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowForwarding, w, cx| {
                this.open_section(Section::Forwarding, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowKnownHosts, w, cx| {
                this.open_section(Section::KnownHosts, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowSettings, w, cx| {
                this.open_section(Section::Settings, w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenSftp, window, cx| {
                    this.open_sftp_for_focused(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.open_new_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseTab, window, cx| this.close_active_tab(window, cx)),
            )
            .on_action(cx.listener(|_, _: &CloseWindow, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &ShowAbout, window, cx| this.open_about(window, cx)))
            .on_action(
                cx.listener(|this, _: &FocusSessionLeft, w, cx| {
                    this.focus_session(Dir::Left, w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &FocusSessionRight, w, cx| {
                this.focus_session(Dir::Right, w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &FocusSessionUp, w, cx| this.focus_session(Dir::Up, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusSessionDown, w, cx| {
                    this.focus_session(Dir::Down, w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &GoToTab1, w, cx| this.go_to_tab(0, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab2, w, cx| this.go_to_tab(1, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab3, w, cx| this.go_to_tab(2, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab4, w, cx| this.go_to_tab(3, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab5, w, cx| this.go_to_tab(4, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab6, w, cx| this.go_to_tab(5, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab7, w, cx| this.go_to_tab(6, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab8, w, cx| this.go_to_tab(7, w, cx)))
            .on_action(cx.listener(|this, _: &GoToTab9, w, cx| this.go_to_tab(8, w, cx)))
            .on_action(cx.listener(|this, _: &SaveWorkspace, window, cx| {
                if let ActiveTab::Session(id) = this.active_tab {
                    this.save_template(id, window, cx);
                }
            }))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_title_bar(window, cx))
            .child(div().flex_1().min_h_0().child(self.render_content(cx)))
            .child(self.status_bar.clone())
            .relative()
            .child(self.decor_layer.clone())
    }
}

fn section_for(action: &dyn Action) -> Option<Section> {
    let any = action.as_any();
    Some(if any.is::<ShowHosts>() {
        Section::Hosts
    } else if any.is::<ShowVault>() {
        Section::Vault
    } else if any.is::<ShowSnippets>() {
        Section::Snippets
    } else if any.is::<ShowForwarding>() {
        Section::Forwarding
    } else if any.is::<ShowKnownHosts>() {
        Section::KnownHosts
    } else if any.is::<ShowSettings>() {
        Section::Settings
    } else {
        return None;
    })
}

/// The "connecting" dot's breathing opacity (PRD 7.3): a slow loop that
/// stops when nothing is connecting, since the dot goes away.
fn connecting_pulse(window: &mut Window, cx: &mut App) -> f32 {
    use gpui_kit::base::motion::{
        IterationCount, Keyframe, Keyframes, PlaybackDirection, Timing, animate_keyframes,
    };
    let motion = cx.theme().motion_tokens().clone();
    #[expect(clippy::expect_used, reason = "the keyframes are constant and ordered")]
    let frames = Keyframes::try_new([Keyframe::new(0.0, 1.0_f32), Keyframe::new(1.0, 0.35_f32)])
        .expect("two ordered keyframes");
    let timing = Timing::new(motion.duration_slow * 2)
        .iterations(IterationCount::Infinite)
        .direction(PlaybackDirection::Alternate)
        .ease(motion.easing_move.clone());
    animate_keyframes("connecting-pulse", &frames, timing, window, cx).value
}

fn later_item(
    label: impl Into<SharedString>,
    this: &WeakEntity<Workspace>,
    f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> PopupMenuItem {
    let this = this.clone();
    let f = Rc::new(f);
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let f = f.clone();
        Workspace::later(&this, window, cx, move |ws, window, cx| f(ws, window, cx))
    })
}

/// Adds the plugins' items for a session's menu.
fn with_plugin_items(
    menu: PopupMenu,
    this: &WeakEntity<Workspace>,
    place: MenuPlace,
    pane: EntityId,
    cx: &App,
) -> PopupMenu {
    match this.upgrade() {
        Some(ws) => ws.read(cx).plugin_menu(menu, place, pane, cx),
        None => menu,
    }
}

/// The menu on a title-bar tab (right click).
fn tab_menu(
    menu: PopupMenu,
    this: &WeakEntity<Workspace>,
    pane: EntityId,
    several: bool,
    broadcast: bool,
    can_again: bool,
) -> PopupMenu {
    let mut menu = menu;
    if can_again {
        menu = menu
            .item(later_item(
                hexa_i18n::t("Duplicate", "Duplikat"),
                this,
                move |ws, w, cx| ws.duplicate(pane, None, w, cx),
            ))
            .item(later_item(
                hexa_i18n::t("Duplicate in new window", "Duplikat di jendela baru"),
                this,
                move |ws, w, cx| ws.duplicate_in_window(pane, w, cx),
            ))
            .separator()
            .item(
                later_item(
                    hexa_i18n::t("Split right", "Split ke kanan"),
                    this,
                    move |ws, w, cx| ws.duplicate(pane, Some(Dir::Right), w, cx),
                )
                .icon(IconName::Columns2),
            )
            .item(
                later_item(
                    hexa_i18n::t("Split down", "Split ke bawah"),
                    this,
                    move |ws, w, cx| ws.duplicate(pane, Some(Dir::Down), w, cx),
                )
                .icon(IconName::Rows2),
            )
            .separator();
    }
    if several {
        menu = menu.item(later_item(
            if broadcast {
                hexa_i18n::t("Stop broadcast", "Hentikan broadcast")
            } else {
                hexa_i18n::t("Broadcast input", "Broadcast input")
            },
            this,
            move |ws, _, cx| ws.toggle_broadcast(pane, cx),
        ));
        menu = menu.separator();
    }
    menu.item(later_item(
        hexa_i18n::t("Rename", "Ganti nama"),
        this,
        move |ws, w, cx| ws.rename_group(pane, w, cx),
    ))
    // A template is a layout of several sessions; one session is a host.
    .when(several, |menu| {
        menu.item(later_item(
            hexa_i18n::t(
                "Save as workspace template",
                "Simpan sebagai template workspace",
            ),
            this,
            move |ws, w, cx| ws.save_template(pane, w, cx),
        ))
    })
    .separator()
    .item(later_item(
        hexa_i18n::t("Close", "Tutup"),
        this,
        move |ws, w, cx| ws.close_group(pane, w, cx),
    ))
}

/// The menu on one session of a split tab (right click on its header).
fn pane_menu(
    menu: PopupMenu,
    this: &WeakEntity<Workspace>,
    pane: EntityId,
    broadcast: bool,
    can_again: bool,
) -> PopupMenu {
    let menu = if can_again {
        menu.item(later_item(
            hexa_i18n::t("Duplicate", "Duplikat"),
            this,
            move |ws, w, cx| ws.duplicate(pane, None, w, cx),
        ))
        .separator()
    } else {
        menu
    };
    menu.item(later_item(
        if broadcast {
            hexa_i18n::t("Stop broadcast", "Hentikan broadcast")
        } else {
            hexa_i18n::t("Broadcast input", "Broadcast input")
        },
        this,
        move |ws, _, cx| ws.toggle_broadcast(pane, cx),
    ))
    .item(later_item(
        hexa_i18n::t("Maximize", "Perbesar"),
        this,
        move |ws, w, cx| ws.toggle_maximized(pane, w, cx),
    ))
    .separator()
    .item(later_item(
        hexa_i18n::t("Close", "Tutup"),
        this,
        move |ws, w, cx| ws.close_tab(pane, w, cx),
    ))
}

#[cfg(test)]
mod tests {
    // Explicit imports: the `gpui_kit::*` glob in the parent carries GPUI's
    // `test` macro, which would shadow the built-in one.
    use std::rc::Rc;

    use gpui_kit::Action as _;
    use gpui_kit::AppContext as _;
    use gpui_kit::Entity;
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, VisualTestContext};
    use hexa_store::Store;

    use super::{ActiveTab, CloseTab, CloseWindow, Workspace, key_commands};

    fn default_of(name: &str) -> gpui_kit::SharedString {
        key_commands()
            .iter()
            .find(|command| command.name() == name)
            .unwrap_or_else(|| panic!("no key command named {name:?}"))
            .default
            .clone()
    }

    #[test]
    fn macos_close_shortcuts_are_macos_only_by_default() {
        let expected_close_tab = if cfg!(target_os = "macos") {
            "cmd-w"
        } else {
            ""
        };
        let expected_close_window = if cfg!(target_os = "macos") {
            "cmd-shift-w"
        } else {
            ""
        };
        assert_eq!(default_of("hexa::CloseTab"), expected_close_tab);
        assert_eq!(default_of("hexa::CloseWindow"), expected_close_window);
    }

    type WorkspaceWindow<'a> = (Entity<Workspace>, &'a mut VisualTestContext);

    /// Builds a workspace in a headless window. `add_window_view` returns a
    /// `VisualTestContext` borrowing the app context; its `window_handle`
    /// is the `AnyWindowHandle` tests dispatch actions on. The window's
    /// root view must be `gpui_kit::base::Root`: `gpui_kit::init` only
    /// registers the dialog/sheet plugin factories, and without a Root
    /// there is no `WindowState` (`has_active_dialog` panics). Registers
    /// the global menu handlers (`crate::menus::init`) and activates the
    /// window, so dialog-stage dispatch (`cx.active_window()` in the
    /// global `CloseTab`/`CloseWindow` handlers) resolves to this window.
    fn workspace(cx: &mut TestAppContext) -> WorkspaceWindow<'_> {
        cx.update(|app| {
            gpui_kit::init(app);
            hexa_theme::init(app);
            hexa_terminal::init(app);
            crate::menus::init(app);
        });
        let store = Rc::new(Store::open_in_memory().unwrap());
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.activate_window();
            let ws = cx.new(|cx| Workspace::new(store, window, cx));
            gpui_kit::base::Root::new(ws.clone(), window, cx)
        });
        // `view` is the Root entity; the Workspace is its content.
        let ws = cx.update(|_, app| {
            let root = view.read(app);
            root.view()
                .clone()
                .downcast::<Workspace>()
                .expect("workspace under Root")
        });
        (ws, cx)
    }

    fn render_frame(cx: &mut VisualTestContext) {
        cx.update(|window, app| {
            window.render_frame(app);
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn palette_enter_opens_the_selected_host(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);
        let selected_id = view.update_in(cx, |this, _, _| {
            let mut host = hexa_store::Host {
                label: "First host".into(),
                address: "first.invalid".into(),
                ..Default::default()
            };
            this.store.save_host(&mut host).unwrap();
            host.id = 0;
            host.label = "Second host".into();
            host.address = "second.invalid".into();
            this.store.save_host(&mut host).unwrap();
            host.id
        });
        for (index, input_action_only) in [true, false].into_iter().enumerate() {
            view.update_in(cx, crate::palette::open);
            render_frame(cx);
            cx.update(|window, app| {
                window.press("down", app);
                if input_action_only {
                    window.dispatch_action(
                        Box::new(gpui_kit::base::input::Enter {
                            secondary: false,
                            shift: false,
                        }),
                        app,
                    );
                } else {
                    window.press("enter", app);
                }
            });
            cx.run_until_parked();

            cx.read(|app| {
                let workspace = view.read(app);
                assert_eq!(
                    workspace.tabs.len(),
                    index + 1,
                    "Enter should open one host session"
                );
                let Some(super::SessionTab::Ssh(panel)) = workspace.tabs.last() else {
                    panic!("Enter should open an SSH session");
                };
                assert_eq!(panel.read(app).host_id(), selected_id);
            });
            cx.cx
                .background_executor
                .advance_clock(std::time::Duration::from_millis(300));
            render_frame(cx);
        }
    }

    #[gpui_kit::test]
    fn session_shortcuts_follow_pane_positions_in_the_current_workspace(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);
        let [top_left, top_right, bottom_left, bottom_right] =
            view.update_in(cx, |this, window, cx| {
                let host = hexa_store::Host {
                    label: "Test host".into(),
                    ..Default::default()
                };
                this.ask_login_tab(host.clone(), None, None, window, cx);
                let top_left = this.tabs.last().unwrap().id();
                this.ask_login_tab(
                    host.clone(),
                    None,
                    Some((top_left, super::Dir::Right)),
                    window,
                    cx,
                );
                let top_right = this.tabs.last().unwrap().id();
                this.ask_login_tab(
                    host.clone(),
                    None,
                    Some((top_right, super::Dir::Down)),
                    window,
                    cx,
                );
                let bottom_right = this.tabs.last().unwrap().id();
                this.ask_login_tab(
                    host.clone(),
                    None,
                    Some((top_left, super::Dir::Down)),
                    window,
                    cx,
                );
                let bottom_left = this.tabs.last().unwrap().id();
                this.ask_login_tab(host, None, None, window, cx);
                this.jump_to(top_left, window, cx);
                [top_left, top_right, bottom_left, bottom_right]
            });
        render_frame(cx);
        cx.update(|window, app| {
            assert!(view.read(app).focus_handle.contains_focused(window, app));
        });

        for (key, expected) in [
            ("ctrl-shift-right", top_right),
            ("ctrl-shift-right", top_right),
            ("ctrl-shift-down", bottom_right),
            ("ctrl-shift-left", bottom_left),
            ("ctrl-shift-up", top_left),
        ] {
            cx.update(|window, app| window.press(key, app));
            render_frame(cx);
            cx.update(|window, app| {
                let workspace = view.read(app);
                assert_eq!(workspace.active_tab, ActiveTab::Session(expected), "{key}");
                assert!(
                    workspace
                        .pane(expected)
                        .unwrap()
                        .focus_handle(app)
                        .contains_focused(window, app)
                );
            });
        }
    }

    #[gpui_kit::test]
    fn dragging_a_tab_along_the_title_bar_reorders_it(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);
        let keys = view.update_in(cx, |this, window, cx| {
            // Names of different lengths, so the tabs differ in width.
            for label in ["A", "A much longer name", "C"] {
                let host = hexa_store::Host {
                    label: label.into(),
                    ..Default::default()
                };
                this.ask_login_tab(host, None, None, window, cx);
            }
            this.groups.iter().map(|g| g.key).collect::<Vec<_>>()
        });
        let [a, b, c] = keys[..] else {
            panic!("three tabs should be open");
        };
        render_frame(cx);
        let active = cx.read(|app| view.read(app).active_tab);
        let order = |cx: &mut VisualTestContext| {
            cx.read(|app| {
                view.read(app)
                    .groups
                    .iter()
                    .map(|g| g.key)
                    .collect::<Vec<_>>()
            })
        };
        let tab = |cx: &mut VisualTestContext, key: u64| {
            let name: &'static str = Box::leak(format!("session-tab-{key}").into_boxed_str());
            cx.debug_bounds(name).unwrap()
        };
        let none = gpui_kit::Modifiers::default();
        let held = Some(super::MouseButton::Left);
        let nudge = super::point(super::px(4.), super::px(0.));

        // Right, past one tab: a still pointer must not swap them back.
        let start = tab(cx, a).center();
        cx.simulate_mouse_down(start, super::MouseButton::Left, none);
        cx.simulate_mouse_move(start + nudge, held, none);
        let short = tab(cx, b).center() - nudge;
        cx.simulate_mouse_move(short, held, none);
        assert_eq!(order(cx), [a, b, c], "not past the middle yet");
        let past = tab(cx, b).center() + nudge;
        for _ in 0..3 {
            cx.simulate_mouse_move(past, held, none);
            render_frame(cx);
            assert_eq!(order(cx), [b, a, c]);
        }
        // On past the last tab in one jump, then down to a terminal.
        let end = tab(cx, c).top_right() + super::point(super::px(20.), super::px(5.));
        cx.simulate_mouse_move(end, held, none);
        render_frame(cx);
        assert_eq!(order(cx), [b, c, a]);
        let below = super::point(tab(cx, b).left(), super::px(300.));
        cx.simulate_mouse_move(below, held, none);
        assert_eq!(order(cx), [b, c, a], "only the title bar reorders");

        // Back to the front in one jump.
        let front = tab(cx, b).center() - nudge;
        cx.simulate_mouse_move(front, held, none);
        render_frame(cx);
        assert_eq!(order(cx), [a, b, c]);
        cx.simulate_mouse_up(front, super::MouseButton::Left, none);
        render_frame(cx);
        cx.read(|app| {
            let this = view.read(app);
            assert_eq!(this.active_tab, active, "moving a tab doesn't switch to it");
            assert_eq!(this.dragging, None);
        });
    }

    #[gpui_kit::test]
    fn close_tab_action_closes_dialog_then_active_tab_then_window(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);

        // --- NewTab page: close it, window stays. ---
        view.update_in(cx, |this, window, cx| this.open_new_tab(window, cx));
        cx.run_until_parked();
        render_frame(cx);
        assert!(
            cx.read(|app| view.read(app).new_tab),
            "setup: NewTab page should be open"
        );
        // cmd-w is bound only on macOS; dispatch the action directly so
        // the test is meaningful on every platform.
        cx.update(|window, app| {
            window.dispatch_action(CloseTab.boxed_clone(), app);
        });
        cx.run_until_parked();
        assert!(
            !cx.read(|app| view.read(app).new_tab),
            "CloseTab should close the NewTab page"
        );
        assert_eq!(cx.cx.windows().len(), 1, "window must stay open");

        // --- About page: close it, window stays. ---
        view.update_in(cx, |this, window, cx| this.open_about(window, cx));
        cx.run_until_parked();
        render_frame(cx);
        assert!(
            cx.read(|app| view.read(app).about),
            "setup: About should be open"
        );
        cx.dispatch_action(CloseTab);
        cx.run_until_parked();
        assert!(
            !cx.read(|app| view.read(app).about),
            "CloseTab should close the About page"
        );
        assert_eq!(cx.cx.windows().len(), 1, "window must stay open");

        // --- Palette dialog: close it, window stays. ---
        // The palette's search input owns focus inside the dialog subtree,
        // which is a sibling of the workspace root (mounted on Root):
        // window-level dispatch never reaches the workspace handlers, so
        // this goes through the global handler registered in
        // `crate::menus::init` (bubble phase, `cx.active_window()`).
        view.update_in(cx, crate::palette::open);
        cx.run_until_parked();
        render_frame(cx);
        let has_dialog = cx.update(|window, app| window.has_active_dialog(app));
        assert!(has_dialog, "setup: palette dialog should be open");
        let active = cx.read(|app| app.active_window().is_some());
        assert!(active, "setup: window should be the platform-active window");
        // `CloseTab` closes via the global handler: the dialog begins its
        // exit transition (0.25s of test-clock time) instead of vanishing
        // instantly, so advance the clock and render a frame to finish it.
        cx.cx
            .background_executor
            .advance_clock(std::time::Duration::from_millis(300));
        cx.dispatch_action(CloseTab);
        cx.cx
            .background_executor
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        render_frame(cx);
        assert!(
            !cx.read(|app| view.read(app).new_tab) && !cx.read(|app| view.read(app).about),
            "dialog close must not touch tabs"
        );
        let has_dialog = cx.update(|window, app| window.has_active_dialog(app));
        assert!(!has_dialog, "CloseTab should close the dialog");
        assert_eq!(cx.cx.windows().len(), 1, "window must stay open");

        // --- Vaults with nothing open: CloseTab removes the window. ---
        assert_eq!(cx.read(|app| view.read(app).active_tab), ActiveTab::Vaults);
        cx.dispatch_action(CloseTab);
        cx.run_until_parked();
        assert!(
            cx.cx.windows().is_empty(),
            "CloseTab on Vaults should close the window"
        );
    }

    #[gpui_kit::test]
    fn close_window_action_removes_active_window_even_with_open_new_tab(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);
        view.update_in(cx, |this, window, cx| this.open_new_tab(window, cx));
        cx.run_until_parked();
        render_frame(cx);
        cx.dispatch_action(CloseWindow);
        cx.run_until_parked();
        assert!(
            cx.cx.windows().is_empty(),
            "CloseWindow should remove the window"
        );
    }

    /// With a dialog open, dispatch targets the dialog subtree, so
    /// CloseWindow reaches the window only through the global handler.
    #[gpui_kit::test]
    fn close_window_action_removes_active_window_with_open_dialog(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);
        view.update_in(cx, crate::palette::open);
        cx.run_until_parked();
        render_frame(cx);
        let has_dialog = cx.update(|window, app| window.has_active_dialog(app));
        assert!(has_dialog, "setup: palette dialog should be open");
        cx.dispatch_action(CloseWindow);
        cx.run_until_parked();
        assert!(
            cx.cx.windows().is_empty(),
            "CloseWindow should remove the window even with a dialog open"
        );
    }

    /// A see-through window must not show through its dialogs: what is
    /// behind them would mix with their text.
    #[gpui_kit::test]
    fn dialogs_stay_solid_in_a_see_through_window(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);
        cx.update(|_, app| {
            hexa_theme::WindowLook {
                backdrop: hexa_theme::Backdrop::Transparent,
                opacity: 0.6,
            }
            .set(app);
            let background = gpui_kit::component::Theme::global(app).background;
            assert!(background.a < 1.0, "setup: see-through");
        });
        view.update_in(cx, crate::palette::open);
        cx.run_until_parked();
        render_frame(cx);
        // Past the fade it opens with.
        cx.background_executor
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        render_frame(cx);
        let bounds = cx.debug_bounds("dialog-0").expect("the palette's dialog");
        let alpha = cx.update(|window, _| {
            let scale = window.scale_factor();
            let near = |a: f32, b: gpui_kit::Pixels| (a - f32::from(b) * scale).abs() < 1.0;
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| {
                    near(quad.bounds.origin.x.0, bounds.origin.x)
                        && near(quad.bounds.size.width.0, bounds.size.width)
                        && near(quad.bounds.size.height.0, bounds.size.height)
                })
                .filter_map(|quad| quad.background.as_solid().map(|color| color.a))
                .fold(0.0_f32, f32::max)
        });
        assert_eq!(alpha, 1.0);
    }

    /// The palette runs commands through `run_action` (its dialog sits
    /// outside the workspace's handlers), so Close Tab/Window must work
    /// there too — `key_commands()` lists them automatically.
    #[gpui_kit::test]
    fn run_action_handles_close_tab_and_close_window(cx: &mut TestAppContext) {
        let (view, cx) = workspace(cx);

        // CloseTab via run_action closes the NewTab page, window stays.
        view.update_in(cx, |this, window, cx| this.open_new_tab(window, cx));
        cx.run_until_parked();
        render_frame(cx);
        assert!(
            cx.read(|app| view.read(app).new_tab),
            "setup: NewTab page should be open"
        );
        view.update_in(cx, |this, window, cx| {
            this.run_action(&CloseTab, window, cx)
        });
        cx.run_until_parked();
        assert!(
            !cx.read(|app| view.read(app).new_tab),
            "run_action(CloseTab) should close the NewTab page"
        );
        assert_eq!(cx.cx.windows().len(), 1, "window must stay open");

        // CloseWindow via run_action removes the window.
        view.update_in(cx, |this, window, cx| {
            this.run_action(&CloseWindow, window, cx)
        });
        cx.run_until_parked();
        assert!(
            cx.cx.windows().is_empty(),
            "run_action(CloseWindow) should remove the window"
        );
    }
}
