//! The search palette (PRD G-1), opened with Ctrl+K and laid out like
//! Termius': a search bar, a "Jump To" chip that lists the open tabs
//! (Ctrl+J), and the hosts with their OS tiles. Typing also finds
//! snippets, commands, SFTP, imports and settings.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_hosts::ImportSource;

use crate::workspace::{Purpose, Workspace};

/// How the palette's shortcut reads on this platform.
pub(crate) const OPEN_HINT: &str = if cfg!(target_os = "macos") {
    "⌘K"
} else {
    "Ctrl+K"
};
const JUMP_HINT: &str = if cfg!(target_os = "macos") {
    "⌘J"
} else {
    "Ctrl+J"
};

/// The platform's main modifier: Cmd on macOS, Ctrl elsewhere.
fn primary_held(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

type Run = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

fn run(f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) -> Run {
    Rc::new(f)
}

/// What sits before an item's name.
#[derive(Clone)]
enum Leading {
    /// A host's OS tile (an empty id draws a server tile).
    Os(String),
    Icon(IconName),
}

#[derive(Clone)]
struct Item {
    section: &'static str,
    label: SharedString,
    keywords: Vec<SharedString>,
    leading: Leading,
    /// A command's action, for its shortcut on the right.
    action: Option<Rc<dyn Action>>,
    run: Run,
}

impl Item {
    fn new(
        section: &'static str,
        label: impl Into<SharedString>,
        leading: Leading,
        run: Run,
    ) -> Self {
        Self {
            section,
            label: label.into(),
            keywords: Vec::new(),
            leading,
            action: None,
            run,
        }
    }

    fn keywords(mut self, keywords: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.keywords.extend(keywords.into_iter().map(Into::into));
        self
    }

    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.label.to_lowercase().contains(query)
            || self
                .keywords
                .iter()
                .any(|k| k.to_lowercase().contains(query))
    }
}

/// A line of the list: a section name, or an item by its index.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Header(&'static str),
    Row(usize),
}

pub struct Palette {
    input: Entity<InputState>,
    items: Vec<Item>,
    /// The open tabs, shown in Jump To mode.
    tabs: Vec<Item>,
    /// Ctrl+J: the list holds the open tabs instead.
    jump: bool,
    /// Without a query only this section shows (the hosts), as Termius does.
    resting: Option<&'static str>,
    /// Which row is picked, counted among the rows shown.
    selected: usize,
    scroll: ScrollHandle,
    workspace: WeakEntity<Workspace>,
    _subscription: Subscription,
}

impl Palette {
    fn new(
        items: Vec<Item>,
        tabs: Vec<Item>,
        resting: Option<&'static str>,
        placeholder: &'static str,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.selected = 0;
                    this.scroll.scroll_to_item(0);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.confirm(None, window, cx),
                _ => {}
            },
        );
        Self {
            input,
            items,
            tabs,
            jump: false,
            resting,
            selected: 0,
            scroll: ScrollHandle::new(),
            workspace,
            _subscription: subscription,
        }
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_lowercase()
    }

    fn source(&self) -> &[Item] {
        if self.jump { &self.tabs } else { &self.items }
    }

    /// What the list shows now: section names and the matching items.
    fn lines(&self, cx: &App) -> Vec<Line> {
        let query = self.query(cx);
        let mut lines = Vec::new();
        let mut section = None;
        for (ix, item) in self.source().iter().enumerate() {
            if !item.matches(&query) {
                continue;
            }
            if query.is_empty() && !self.jump && self.resting.is_some_and(|s| s != item.section) {
                continue;
            }
            if section != Some(item.section) {
                section = Some(item.section);
                lines.push(Line::Header(item.section));
            }
            lines.push(Line::Row(ix));
        }
        lines
    }

    fn rows(lines: &[Line]) -> Vec<(usize, usize)> {
        lines
            .iter()
            .enumerate()
            .filter_map(|(line, l)| match l {
                Line::Row(ix) => Some((line, *ix)),
                Line::Header(_) => None,
            })
            .collect()
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let rows = Self::rows(&lines);
        if rows.is_empty() {
            return;
        }
        let next = (self.selected as isize + by).rem_euclid(rows.len() as isize) as usize;
        self.selected = next;
        // Keep the section name in view above the first row.
        let line = rows[next].0;
        self.scroll.scroll_to_item(if next == 0 { 0 } else { line });
        cx.notify();
    }

    fn toggle_jump(&mut self, cx: &mut Context<Self>) {
        self.jump = !self.jump;
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    fn confirm(&mut self, item: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let ix = match item {
            Some(ix) => Some(ix),
            None => Self::rows(&self.lines(cx))
                .get(self.selected)
                .map(|(_, ix)| *ix),
        };
        let Some(run) = ix
            .and_then(|ix| self.source().get(ix))
            .map(|item| item.run.clone())
        else {
            return;
        };
        window.close_dialog(cx);
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            _ = workspace.update(cx, |ws, cx| run(ws, window, cx));
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        match keys.key.as_str() {
            "up" => self.step(-1, cx),
            "down" => self.step(1, cx),
            "tab" if !self.tabs.is_empty() => self.toggle_jump(cx),
            "j" if primary_held(&keys.modifiers) && !self.tabs.is_empty() => self.toggle_jump(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn leading(leading: &Leading, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let size = rems(1.25);
    match leading {
        Leading::Os(os) if !os.is_empty() => hexa_theme::os::host_tile(os, size, cx)
            .rounded(theme.radius)
            .into_any_element(),
        Leading::Os(_) => div()
            .size(size)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(theme.radius)
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .child(Icon::new(IconName::Server).xsmall())
            .into_any_element(),
        Leading::Icon(icon) => div()
            .size(size)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .text_color(theme.muted_foreground)
            .child(Icon::new(*icon).small())
            .into_any_element(),
    }
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let lines = self.lines(cx);
        let rows = Self::rows(&lines);
        self.selected = self.selected.min(rows.len().saturating_sub(1));
        let picked = rows.get(self.selected).map(|(_, ix)| *ix);

        let search = h_flex()
            .h(rems(2.5))
            .px_3()
            .gap_2()
            .items_center()
            .rounded(theme.radius_lg)
            .bg(theme.secondary_hover)
            .child(
                Icon::new(IconName::Search)
                    .small()
                    .text_color(theme.primary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.input).appearance(false)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(OPEN_HINT),
            );

        let chip = h_flex()
            .id("palette-jump")
            .gap_2()
            .px_3()
            .h(rems(1.75))
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .text_xs()
            .bg(if self.jump {
                theme.primary
            } else {
                theme.secondary_hover
            })
            .text_color(if self.jump {
                theme.primary_foreground
            } else {
                theme.muted_foreground
            })
            .on_click(cx.listener(|this, _, _, cx| this.toggle_jump(cx)))
            .child(hexa_i18n::t("Jump To", "Lompat ke"))
            .child(div().opacity(0.7).child(JUMP_HINT));

        let list = lines.iter().map(|line| match *line {
            Line::Header(section) => div()
                .px_3()
                .pt_3()
                .pb_1()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(section)
                .into_any_element(),
            Line::Row(ix) => {
                let item = &self.source()[ix];
                let on = picked == Some(ix);
                h_flex()
                    .id(("palette-row", ix))
                    .h(rems(2.25))
                    .px_3()
                    .gap_3()
                    .items_center()
                    .rounded(theme.radius_lg)
                    .cursor_pointer()
                    .text_sm()
                    .when(on, |this| {
                        this.bg(theme.secondary_hover).text_color(theme.foreground)
                    })
                    .when(!on, |this| this.hover(|s| s.bg(theme.secondary)))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.confirm(Some(ix), window, cx)),
                    )
                    .child(leading(&item.leading, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(item.label.clone()),
                    )
                    .when_some(
                        item.action
                            .as_ref()
                            .and_then(|a| Kbd::binding_for_action(a.as_ref(), None, window)),
                        |this, kbd| this.child(kbd),
                    )
                    .into_any_element()
            }
        });

        v_flex()
            .id("palette")
            .w_full()
            .gap_2()
            .capture_key_down(cx.listener(Self::on_key))
            .child(search)
            .when(!self.tabs.is_empty(), |this| {
                this.child(h_flex().child(chip))
            })
            .child(
                v_flex()
                    .id("palette-list")
                    .max_h(rems(27.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(list)
                    .when(rows.is_empty(), |this| {
                        this.child(
                            div()
                                .px_3()
                                .py_4()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(hexa_i18n::t("Nothing found", "Tidak ditemukan")),
                        )
                    }),
            )
    }
}

fn items(workspace: &Workspace, cx: &App) -> (Vec<Item>, Vec<Item>) {
    let store = workspace.store();
    let hosts = store.hosts().unwrap_or_default();
    let snippets = store.snippets().unwrap_or_default();
    let hosts_label = "Hosts";

    let tabs = workspace
        .open_tabs(cx)
        .into_iter()
        .map(|(pane, name, os)| {
            let leading = match os {
                Some(os) => Leading::Os(os),
                None => Leading::Icon(IconName::LayoutGrid),
            };
            Item::new(
                hexa_i18n::t("Tabs", "Tab"),
                name,
                leading,
                run(move |ws, window, cx| ws.jump_to(pane, window, cx)),
            )
        })
        .collect();

    let mut items: Vec<Item> = Vec::new();
    let keywords = |host: &hexa_store::Host| -> Vec<SharedString> {
        std::iter::once(host.address.clone().into())
            .chain(host.tags.iter().cloned().map(Into::into))
            .collect()
    };
    for host in &hosts {
        let id = host.id;
        items.push(
            Item::new(
                hosts_label,
                host.label.clone(),
                Leading::Os(host.os.clone()),
                run(move |ws, window, cx| ws.connect_host(id, Purpose::Shell, window, cx)),
            )
            .keywords(keywords(host)),
        );
    }
    for snippet in &snippets {
        let id = snippet.id;
        items.push(
            Item::new(
                "Snippets",
                hexa_i18n::tf!("Run {}", "Jalankan {}", snippet.name),
                Leading::Icon(IconName::Code),
                run(move |ws, window, cx| ws.run_snippet(id, window, cx)),
            )
            .keywords(
                std::iter::once(SharedString::from(snippet.body.clone()))
                    .chain(snippet.tags.iter().cloned().map(Into::into)),
            ),
        );
    }
    for command in workspace
        .key_commands()
        .iter()
        // Plugins' commands have their own group below.
        .filter(|c| c.action.name() != "hexa::OpenPalette" && !c.is_plugin())
    {
        let action = command.action.boxed_clone();
        let mut item = Item::new(
            hexa_i18n::t("Commands", "Perintah"),
            command.label(),
            Leading::Icon(IconName::Command),
            run(move |ws, window, cx| ws.run_action(action.as_ref(), window, cx)),
        )
        .keywords([command.group()]);
        item.action = Some(Rc::from(command.action.boxed_clone()));
        items.push(item);
    }
    for host in &hosts {
        let id = host.id;
        items.push(
            Item::new(
                "SFTP",
                hexa_i18n::tf!("SFTP to {}", "SFTP ke {}", host.label),
                Leading::Icon(IconName::FolderOpen),
                run(move |ws, window, cx| ws.connect_host(id, Purpose::Sftp, window, cx)),
            )
            .keywords(keywords(host)),
        );
    }
    for source in ImportSource::ALL.iter().copied() {
        items.push(
            Item::new(
                hexa_i18n::t("Import", "Impor"),
                hexa_i18n::tf!(
                    "Import hosts {}",
                    "Impor host {}",
                    source.label().to_lowercase()
                ),
                Leading::Icon(IconName::Upload),
                run(move |ws, window, cx| ws.import_hosts(source, window, cx)),
            )
            .keywords(["impor", "import"]),
        );
    }
    for command in workspace.plugins().read(cx).commands() {
        let (plugin_id, id) = (command.plugin_id.clone(), command.id.clone());
        let action = hexa_settings::RunPluginCommand {
            plugin: plugin_id.clone().into(),
            command: id.clone().into(),
        };
        let mut item = Item::new(
            hexa_i18n::t("Plugins", "Plugin"),
            format!("{}: {}", command.plugin_name, command.title),
            Leading::Icon(IconName::Puzzle),
            run(move |ws, _, cx| ws.plugins().read(cx).run_command(&plugin_id, &id)),
        )
        .keywords(command.keywords.into_iter().map(SharedString::from));
        item.action = Some(Rc::new(action));
        items.push(item);
    }
    let (allowed, any) = workspace.plugins().read(cx).customizing();
    if any {
        let label = if allowed {
            hexa_i18n::t(
                "Use Hexa's own look and pages",
                "Pakai tampilan dan halaman asli Hexa",
            )
        } else {
            hexa_i18n::t(
                "Use the plugins' look and pages",
                "Pakai tampilan dan halaman dari plugin",
            )
        };
        items.push(
            Item::new(
                hexa_i18n::t("Plugins", "Plugin"),
                label,
                Leading::Icon(IconName::Palette),
                run(move |ws, _, cx| {
                    ws.plugins()
                        .update(cx, |host, cx| host.set_customizing(!allowed, cx))
                }),
            )
            .keywords(["theme", "tema", "reset", "icon", "ikon"]),
        );
    }
    items.push(
        Item::new(
            hexa_i18n::t("Settings", "Pengaturan"),
            hexa_i18n::t("Change shortcuts", "Ubah shortcut"),
            Leading::Icon(IconName::Keyboard),
            run(|ws, window, cx| ws.open_shortcut_settings(window, cx)),
        )
        .keywords(["keybinding", "tombol", "pengaturan"]),
    );
    items.push(
        Item::new(
            hexa_i18n::t("Commands", "Perintah"),
            hexa_i18n::t("Check for updates", "Cek pembaruan"),
            Leading::Icon(IconName::RefreshCw),
            run(|_, _, cx| crate::updater::check_now(cx)),
        )
        .keywords(["update", "upgrade", "version", "pembaruan", "versi"]),
    );
    (items, tabs)
}

/// Opens the palette over the workspace.
pub fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let (items, tabs) = items(workspace, cx);
    show(
        items,
        tabs,
        Some("Hosts"),
        hexa_i18n::t("Search hosts or tabs", "Cari host atau tab"),
        window,
        cx,
    );
}

/// Picks a saved host for the SFTP tab's remote side.
pub fn open_sftp_hosts(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let items = workspace
        .store()
        .hosts()
        .unwrap_or_default()
        .into_iter()
        .map(|host| {
            let id = host.id;
            Item::new(
                "Hosts",
                host.label.clone(),
                Leading::Os(host.os.clone()),
                run(move |ws, window, cx| ws.connect_host(id, Purpose::Sftp, window, cx)),
            )
            .keywords([SharedString::from(host.address.clone())])
        })
        .collect();
    show(
        items,
        Vec::new(),
        None,
        hexa_i18n::t("Search hosts…", "Cari host…"),
        window,
        cx,
    );
}

fn show(
    items: Vec<Item>,
    tabs: Vec<Item>,
    resting: Option<&'static str>,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let workspace = cx.entity().downgrade();
    let palette =
        cx.new(|cx| Palette::new(items, tabs, resting, placeholder, workspace, window, cx));
    let width = rems(46.).to_pixels(window.rem_size());
    let top = rems(8.).to_pixels(window.rem_size());
    let view = palette.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .bg(hexa_theme::solid_background(cx))
            .w(width)
            .p_3()
            .margin_top(top)
            .close_button(false)
            .rounded(cx.theme().radius_lg * 2.)
            .border_0()
            .child(view.clone())
    });
    let focus = palette.read(cx).input.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| focus.focus(window, cx));
}
