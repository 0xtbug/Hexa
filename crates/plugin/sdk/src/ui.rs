//! Status items and panels. [`PanelBuilder`] keeps building a panel short:
//!
//! ```ignore
//! ui::PanelBuilder::new("Server")
//!     .stat("Uptime", "3 days")
//!     .bar("CPU", "42%", 0.42)
//!     .chart("Network", &history)
//!     .show()?;
//! ```
//!
//! [`PanelBuilder::row`], [`PanelBuilder::grid`] and [`PanelBuilder::card`]
//! lay widgets out:
//!
//! ```ignore
//! panel.row(|r| r.button("start", "Start").button("stop", "Stop"))
//! ```
//!
//! A plugin may show up to 4 panels; [`PanelBuilder::id`] picks one, and
//! without it the panel is [`MAIN_PANEL`].

pub use crate::bindings::hexa::plugin::ui::*;

/// The panel [`PanelBuilder`] shows unless given another id.
pub const MAIN_PANEL: &str = "main";

/// Sets the status item in `slot` (0 to 2). Clicking it opens the plugin's
/// [`MAIN_PANEL`].
pub fn status(slot: u8, text: &str, tooltip: Option<&str>) -> Result<(), String> {
    let item = StatusItem {
        text: text.to_string(),
        tooltip: tooltip.map(str::to_string),
        opens_panel: Some(MAIN_PANEL.to_string()),
    };
    set_status(slot, Some(&item))
}

/// Removes the status item in `slot`.
pub fn clear_status(slot: u8) -> Result<(), String> {
    set_status(slot, None)
}

/// A panel's widgets, top to bottom. [`Self::show`] replaces the panel with
/// its id (by default [`MAIN_PANEL`]) with them.
#[derive(Clone, Debug)]
pub struct PanelBuilder {
    id: String,
    title: String,
    widgets: Vec<Widget>,
}

impl PanelBuilder {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: MAIN_PANEL.to_string(),
            title: title.into(),
            widgets: Vec::new(),
        }
    }

    /// Which of the plugin's panels this is: 1 to 32 lowercase letters,
    /// digits and dashes.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// A list of clickable rows (at most 100); each click sends
    /// `on_click(row id)`.
    pub fn rows(self, rows: Vec<Row>) -> Self {
        self.with(Widget::Rows(rows))
    }

    /// A file from the plugin's `assets/` folder, such as
    /// `"assets/logo.png"`, drawn at `width` × `height` pixels (1 to 512).
    pub fn image(self, path: impl Into<String>, width: u16, height: u16) -> Self {
        self.with(Widget::Image(Image {
            path: path.into(),
            width,
            height,
        }))
    }

    pub fn heading(self, text: impl Into<String>) -> Self {
        self.with(Widget::Heading(text.into()))
    }

    pub fn text(self, text: impl Into<String>) -> Self {
        self.with(Widget::Text(text.into()))
    }

    /// A label with a value on the right.
    pub fn stat(self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.with(Widget::Stat((label.into(), value.into())))
    }

    /// A label, a value, and a bar filled `fraction` (0 to 1) of the way.
    pub fn bar(self, label: impl Into<String>, value: impl Into<String>, fraction: f32) -> Self {
        self.with(Widget::Bar(Bar {
            label: label.into(),
            value: value.into(),
            fraction,
        }))
    }

    /// A line chart; Hexa keeps the newest 120 points.
    pub fn chart(self, label: impl Into<String>, points: &[f32]) -> Self {
        self.with(Widget::Chart(Chart {
            label: label.into(),
            points: points.to_vec(),
        }))
    }

    /// A button; a click arrives as `on_click(id)`.
    pub fn button(self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.with(Widget::Button(Button {
            id: id.into(),
            label: label.into(),
        }))
    }

    /// A text field; changes arrive as `on_input(id, value)`.
    pub fn input(
        self,
        id: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.with(Widget::Input(Input {
            id: id.into(),
            label: label.into(),
            value: value.into(),
        }))
    }

    /// A switch; changes arrive as `on_toggle(id, on)`.
    pub fn toggle(self, id: impl Into<String>, label: impl Into<String>, on: bool) -> Self {
        self.with(Widget::Toggle(Toggle {
            id: id.into(),
            label: label.into(),
            on,
        }))
    }

    /// Markdown: headings, lists, emphasis, code and https links.
    pub fn markdown(self, text: impl Into<String>) -> Self {
        self.with(Widget::Markdown(text.into()))
    }

    /// A table; a click on a row with an id arrives as `on_click(id)`. See
    /// [`table_row`].
    pub fn table(self, columns: &[&str], rows: Vec<TableRow>) -> Self {
        self.with(Widget::Table(Table {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows,
        }))
    }

    /// A dropdown of `(id, label)` choices; a pick arrives as
    /// `on_input(id, choice id)`.
    pub fn select(
        self,
        id: impl Into<String>,
        label: impl Into<String>,
        options: &[(&str, &str)],
        selected: Option<&str>,
    ) -> Self {
        self.with(Widget::Select(Select {
            id: id.into(),
            label: label.into(),
            options: options
                .iter()
                .map(|(id, label)| Choice {
                    id: id.to_string(),
                    label: label.to_string(),
                })
                .collect(),
            selected: selected.map(str::to_string),
        }))
    }

    /// A field that hides what is typed; changes arrive as `on_input`.
    pub fn password(self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.with(Widget::Password(Button {
            id: id.into(),
            label: label.into(),
        }))
    }

    /// A field of several lines; changes arrive as `on_input`.
    pub fn text_area(
        self,
        id: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.with(Widget::TextArea(Input {
            id: id.into(),
            label: label.into(),
            value: value.into(),
        }))
    }

    pub fn separator(self) -> Self {
        self.with(Widget::Separator)
    }

    /// Text in a color that follows the theme (or [`Color::Rgb`]).
    pub fn colored(self, text: impl Into<String>, color: Color) -> Self {
        self.label(label(text, color))
    }

    /// Styled text; see [`label`].
    pub fn label(self, label: Label) -> Self {
        self.with(Widget::Label(label))
    }

    /// A [`Self::bar`] in a color.
    pub fn meter(
        self,
        label: impl Into<String>,
        value: impl Into<String>,
        fraction: f32,
        color: Color,
    ) -> Self {
        self.with(Widget::Meter(Meter {
            label: label.into(),
            value: value.into(),
            fraction,
            color,
        }))
    }

    /// A button with a style and a Lucide icon such as `"play"`; a click
    /// arrives as `on_click(id)`.
    pub fn styled_button(
        self,
        id: impl Into<String>,
        label: impl Into<String>,
        style: ButtonStyle,
        icon: Option<&str>,
    ) -> Self {
        self.with(Widget::StyledButton(StyledButton {
            id: id.into(),
            label: label.into(),
            style,
            icon: icon.map(str::to_string),
        }))
    }

    /// Widgets beside each other, sharing the width evenly.
    pub fn row(self, inside: impl FnOnce(Self) -> Self) -> Self {
        self.group(group(Layout::Row), inside)
    }

    /// Widgets below each other, such as one column of a [`Self::row`].
    pub fn column(self, inside: impl FnOnce(Self) -> Self) -> Self {
        self.group(group(Layout::Column), inside)
    }

    /// Widgets beside each other, each as wide as it needs, wrapping.
    pub fn flow(self, inside: impl FnOnce(Self) -> Self) -> Self {
        self.group(group(Layout::Flow), inside)
    }

    /// Widgets in this many columns (1 to 6), filled row by row.
    pub fn grid(self, columns: u8, inside: impl FnOnce(Self) -> Self) -> Self {
        self.group(group(Layout::Grid(columns)), inside)
    }

    /// Widgets below each other in a bordered box.
    pub fn card(self, inside: impl FnOnce(Self) -> Self) -> Self {
        let card = Group {
            padding: 12,
            border: Some(Color::Muted),
            ..group(Layout::Column)
        };
        self.group(card, inside)
    }

    /// The widgets `inside` adds, laid out as `group` says.
    pub fn group(self, group: Group, inside: impl FnOnce(Self) -> Self) -> Self {
        inside(self.with(Widget::GroupStart(group))).with(Widget::GroupEnd)
    }

    fn with(mut self, widget: Widget) -> Self {
        self.widgets.push(widget);
        self
    }

    /// Shows the panel, replacing the one with the same id.
    pub fn show(&self) -> Result<(), String> {
        set_panel(&self.id, &self.title, &self.widgets)
    }

    /// Sets the tab with this id instead of a panel. It stays hidden until
    /// [`open_tab`].
    pub fn show_as_tab(&self) -> Result<(), String> {
        set_tab(&self.id, &self.title, &self.widgets)
    }
}

/// Normal-sized text in `color`, to change before
/// [`PanelBuilder::label`].
pub fn label(text: impl Into<String>, color: Color) -> Label {
    Label {
        text: text.into(),
        color,
        size: TextSize::Normal,
        bold: false,
        mono: false,
    }
}

/// A plain group with a small gap, to change before
/// [`PanelBuilder::group`].
pub fn group(layout: Layout) -> Group {
    Group {
        layout,
        gap: 8,
        padding: 0,
        background: None,
        border: None,
    }
}

/// One row for [`PanelBuilder::table`]; an empty `id` makes it plain.
pub fn table_row(id: impl Into<String>, cells: &[&str]) -> TableRow {
    TableRow {
        id: id.into(),
        cells: cells.iter().map(|c| c.to_string()).collect(),
    }
}

/// One item for [`set_menu`].
pub fn menu_item(place: MenuPlace, id: impl Into<String>, label: impl Into<String>) -> MenuItem {
    MenuItem {
        id: id.into(),
        label: label.into(),
        place,
    }
}

/// One row for [`PanelBuilder::rows`].
pub fn row(id: impl Into<String>, title: impl Into<String>) -> Row {
    Row {
        id: id.into(),
        title: title.into(),
        detail: None,
        trailing: None,
    }
}
