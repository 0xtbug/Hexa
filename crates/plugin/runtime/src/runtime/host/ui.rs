//! `ui`: status items, panels, tabs, menus and dialogs.

use crate::runtime::bindings::hexa::plugin::ui;
use crate::runtime::{Effect, MenuPick, State};
use crate::{
    ButtonStyle, Choice, Group, Image, Layout, MenuItem, MenuPlace, PANELS_MAX, Panel, Permission,
    Row, STATUS_SLOTS, StatusItem, TABS_MAX, TableRow, TextSize, Widget, WidgetColor, WidgetPart,
    check_image, check_menu, clip_panel, clip_status, nest, short, valid_panel_id, walk,
};

pub(super) fn menu_place(place: ui::MenuPlace) -> MenuPlace {
    match place {
        ui::MenuPlace::Host => MenuPlace::Host,
        ui::MenuPlace::Terminal => MenuPlace::Terminal,
        ui::MenuPlace::Tab => MenuPlace::Tab,
        ui::MenuPlace::Toolbar => MenuPlace::Toolbar,
        ui::MenuPlace::Sftp => MenuPlace::Sftp,
    }
}

pub(crate) fn menu_pick(pick: MenuPick) -> ui::MenuPick {
    ui::MenuPick {
        id: pick.id,
        place: match pick.place {
            MenuPlace::Host => ui::MenuPlace::Host,
            MenuPlace::Terminal => ui::MenuPlace::Terminal,
            MenuPlace::Tab => ui::MenuPlace::Tab,
            MenuPlace::Toolbar => ui::MenuPlace::Toolbar,
            MenuPlace::Sftp => ui::MenuPlace::Sftp,
        },
        host: pick.host,
        session: pick.session,
        files: pick
            .files
            .into_iter()
            .map(|f| ui::FilePick {
                path: f.path,
                is_folder: f.is_folder,
                on_this_pc: f.on_this_pc,
            })
            .collect(),
    }
}

pub(super) fn color(c: ui::Color) -> WidgetColor {
    match c {
        ui::Color::Text => WidgetColor::Text,
        ui::Color::Muted => WidgetColor::Muted,
        ui::Color::Accent => WidgetColor::Accent,
        ui::Color::Success => WidgetColor::Success,
        ui::Color::Warning => WidgetColor::Warning,
        ui::Color::Danger => WidgetColor::Danger,
        ui::Color::Info => WidgetColor::Info,
        ui::Color::Rgb(rgb) => WidgetColor::Rgb(rgb & 0xff_ff_ff),
    }
}

pub(super) fn widget_part(w: ui::Widget) -> WidgetPart {
    match w {
        ui::Widget::GroupStart(g) => WidgetPart::Start(Group {
            layout: match g.layout {
                ui::Layout::Column => Layout::Column,
                ui::Layout::Row => Layout::Row,
                ui::Layout::Flow => Layout::Flow,
                ui::Layout::Grid(columns) => Layout::Grid(columns),
            },
            gap: g.gap,
            padding: g.padding,
            background: g.background.map(color),
            border: g.border.map(color),
        }),
        ui::Widget::GroupEnd => WidgetPart::End,
        other => WidgetPart::Widget(widget(other)),
    }
}

pub(super) fn widget(w: ui::Widget) -> Widget {
    match w {
        // `widget_part` takes these; alone they are nothing to draw.
        ui::Widget::GroupStart(_) | ui::Widget::GroupEnd => Widget::Separator,
        ui::Widget::Label(l) => Widget::Label {
            text: l.text,
            color: color(l.color),
            size: match l.size {
                ui::TextSize::Small => TextSize::Small,
                ui::TextSize::Normal => TextSize::Normal,
                ui::TextSize::Large => TextSize::Large,
                ui::TextSize::Title => TextSize::Title,
            },
            bold: l.bold,
            mono: l.mono,
        },
        ui::Widget::Meter(m) => Widget::Meter {
            label: m.label,
            value: m.value,
            fraction: m.fraction.clamp(0.0, 1.0),
            color: color(m.color),
        },
        ui::Widget::StyledButton(b) => Widget::StyledButton {
            id: b.id,
            label: b.label,
            style: match b.style {
                ui::ButtonStyle::Normal => ButtonStyle::Normal,
                ui::ButtonStyle::Primary => ButtonStyle::Primary,
                ui::ButtonStyle::Danger => ButtonStyle::Danger,
                ui::ButtonStyle::Quiet => ButtonStyle::Quiet,
            },
            icon: b.icon.filter(|name| crate::valid_icon_name(name)),
        },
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
        ui::Widget::Markdown(text) => Widget::Markdown(text),
        ui::Widget::Table(t) => Widget::Table {
            columns: t.columns,
            rows: t
                .rows
                .into_iter()
                .map(|r| TableRow {
                    id: r.id,
                    cells: r.cells,
                })
                .collect(),
        },
        ui::Widget::Select(s) => Widget::Select {
            id: s.id,
            label: s.label,
            options: s
                .options
                .into_iter()
                .map(|c| Choice {
                    id: c.id,
                    label: c.label,
                })
                .collect(),
            selected: s.selected,
        },
        ui::Widget::Password(p) => Widget::Password {
            id: p.id,
            label: p.label,
        },
        ui::Widget::TextArea(t) => Widget::TextArea {
            id: t.id,
            label: t.label,
            value: t.value,
        },
    }
}

impl State {
    /// Records a call from the plugin that can't fail.
    pub(super) fn note(&mut self, name: &str, detail: String) {
        self.record(name, detail, Ok(()));
    }

    /// Runs a call from the plugin and records how it went.
    pub(super) fn traced<R>(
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

    /// The widgets of a panel or tab, within the limits. Fails for a bad id
    /// or image.
    pub(super) fn page(
        &self,
        id: &str,
        title: String,
        widgets: Vec<ui::Widget>,
    ) -> Result<Panel, String> {
        if !valid_panel_id(id) {
            return Err("ids are 1 to 32 lowercase letters, digits and dashes".into());
        }
        let (widgets, left_out) = nest(widgets.into_iter().map(widget_part).collect())?;
        let (panel, cut) = clip_panel(Panel {
            id: id.to_string(),
            title,
            widgets,
        });
        let mut images = Vec::new();
        walk(&panel.widgets, &mut |w| {
            if let Widget::Image(image) = w {
                images.push(image);
            }
        });
        for image in images {
            let root = self
                .plugin_dir()
                .ok_or_else(|| "images are unavailable here".to_string())?;
            check_image(root, image)?;
        }
        if cut || left_out {
            self.warn("widgets cut to their limits (see ui in the plugin API)");
        }
        Ok(panel)
    }

    pub(super) fn dialog_id(&mut self) -> u32 {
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
            let panel = this.page(&id, title, widgets)?;
            if !this.panels.contains(&id) && this.panels.len() >= PANELS_MAX {
                return Err("a plugin shows at most 4 panels; clear one first".into());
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

    fn set_tab(
        &mut self,
        id: String,
        title: String,
        widgets: Vec<ui::Widget>,
    ) -> Result<(), String> {
        let detail = format!("{id}: {} ({} widgets)", short(&title), widgets.len());
        self.traced("ui.set-tab", detail, |this| {
            this.allowed(Permission::Ui)?;
            let tab = this.page(&id, title, widgets)?;
            if !this.tabs.contains(&id) && this.tabs.len() >= TABS_MAX {
                return Err(format!(
                    "a plugin has at most {TABS_MAX} tabs; clear one first"
                ));
            }
            this.tabs.insert(id.clone());
            this.effects.push(Effect::Tab(id, Some(tab)));
            Ok(())
        })
    }

    fn open_tab(&mut self, id: String) -> Result<(), String> {
        self.traced("ui.open-tab", id.clone(), |this| {
            this.allowed(Permission::Ui)?;
            if !this.tabs.contains(&id) {
                return Err(format!("there is no tab {id:?}; set it first"));
            }
            this.effects.push(Effect::OpenTab(id));
            Ok(())
        })
    }

    fn clear_tab(&mut self, id: String) {
        self.note("ui.clear-tab", id.clone());
        if self.tabs.remove(&id) {
            self.effects.push(Effect::Tab(id, None));
        }
    }

    fn set_menu(&mut self, items: Vec<ui::MenuItem>) -> Result<(), String> {
        let detail = format!("{} items", items.len());
        self.traced("ui.set-menu", detail, |this| {
            this.allowed(Permission::Ui)?;
            let items: Vec<MenuItem> = items
                .into_iter()
                .map(|i| MenuItem {
                    id: i.id,
                    label: i.label.trim().to_string(),
                    place: menu_place(i.place),
                })
                .collect();
            check_menu(&items)?;
            this.effects.push(Effect::Menu(items));
            Ok(())
        })
    }

    fn reload_files(&mut self) {
        self.note("ui.reload-files", String::new());
        if self.allowed(Permission::Ui).is_ok() {
            self.effects.push(Effect::ReloadFiles);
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
