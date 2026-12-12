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

    pub fn separator(self) -> Self {
        self.with(Widget::Separator)
    }

    fn with(mut self, widget: Widget) -> Self {
        self.widgets.push(widget);
        self
    }

    /// Shows the panel, replacing the one with the same id.
    pub fn show(&self) -> Result<(), String> {
        set_panel(&self.id, &self.title, &self.widgets)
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
