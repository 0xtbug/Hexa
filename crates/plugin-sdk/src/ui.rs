//! Status items and panels. [`PanelBuilder`] keeps building a panel short:
//!
//! ```ignore
//! ui::PanelBuilder::new("Server")
//!     .stat("Uptime", "3 days")
//!     .bar("CPU", "42%", 0.42)
//!     .chart("Network", &history)
//!     .show()?;
//! ```

pub use crate::bindings::hexa::plugin::ui::*;

/// Sets the status item in `slot` (0 to 2). Clicking it opens the plugin's
/// panel.
pub fn status(slot: u8, text: &str, tooltip: Option<&str>) -> Result<(), String> {
    let item = StatusItem {
        text: text.to_string(),
        tooltip: tooltip.map(str::to_string),
        opens_panel: true,
    };
    set_status(slot, Some(&item))
}

/// Removes the status item in `slot`.
pub fn clear_status(slot: u8) -> Result<(), String> {
    set_status(slot, None)
}

/// A panel's widgets, top to bottom. [`Self::show`] replaces the plugin's
/// panel with them.
#[derive(Clone, Debug, Default)]
pub struct PanelBuilder {
    title: String,
    widgets: Vec<Widget>,
}

impl PanelBuilder {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            widgets: Vec::new(),
        }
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

    /// Shows the panel, replacing the plugin's previous one.
    pub fn show(&self) -> Result<(), String> {
        set_panel(&self.title, &self.widgets)
    }
}
