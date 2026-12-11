//! What plugins show through the `ui` interface (status items and panels),
//! as plain Rust types, with the limits Hexa holds them to.

/// Status bar slots per plugin.
pub const STATUS_SLOTS: u8 = 3;
/// Characters of status text kept.
pub const STATUS_TEXT_MAX: usize = 80;
pub const PANEL_WIDGETS_MAX: usize = 200;
/// Points kept per chart (the newest).
pub const CHART_POINTS_MAX: usize = 120;
/// Panel updates Hexa applies per second per plugin; newer ones replace
/// the pending one.
pub const PANEL_UPDATES_PER_SEC: u32 = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct StatusItem {
    pub text: String,
    pub tooltip: Option<String>,
    /// Clicking opens the plugin's panel.
    pub opens_panel: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Widget {
    Heading(String),
    Text(String),
    Stat {
        label: String,
        value: String,
    },
    /// `fraction` from 0 to 1.
    Bar {
        label: String,
        value: String,
        fraction: f32,
    },
    /// Oldest point first.
    Chart {
        label: String,
        points: Vec<f32>,
    },
    Button {
        id: String,
        label: String,
    },
    Input {
        id: String,
        label: String,
        value: String,
    },
    Toggle {
        id: String,
        label: String,
        on: bool,
    },
    Separator,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub title: String,
    pub widgets: Vec<Widget>,
}

/// The first line of `text`, at most [`STATUS_TEXT_MAX`] characters, and
/// whether anything was cut.
pub fn clip_status(text: &str) -> (String, bool) {
    let line = text.lines().next().unwrap_or("");
    let clipped: String = line.chars().take(STATUS_TEXT_MAX).collect();
    let cut = clipped.len() != text.len();
    (clipped, cut)
}

/// The panel within [`PANEL_WIDGETS_MAX`] widgets and [`CHART_POINTS_MAX`]
/// points per chart, and whether anything was cut.
pub fn clip_panel(mut panel: Panel) -> (Panel, bool) {
    let mut cut = panel.widgets.len() > PANEL_WIDGETS_MAX;
    panel.widgets.truncate(PANEL_WIDGETS_MAX);
    for widget in &mut panel.widgets {
        if let Widget::Chart { points, .. } = widget
            && points.len() > CHART_POINTS_MAX
        {
            points.drain(..points.len() - CHART_POINTS_MAX);
            cut = true;
        }
    }
    (panel, cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_text_cut_to_80_chars_first_line() {
        assert_eq!(clip_status("cpu 1%"), ("cpu 1%".to_string(), false));
        assert_eq!(clip_status("one\ntwo"), ("one".to_string(), true));
        let (text, cut) = clip_status(&"é".repeat(100));
        assert_eq!(text.chars().count(), STATUS_TEXT_MAX);
        assert!(cut);
    }

    #[test]
    fn panel_cut_to_200_widgets_and_120_points() {
        let mut widgets = vec![Widget::Chart {
            label: "cpu".into(),
            points: (0..200).map(|n| n as f32).collect(),
        }];
        widgets.extend((0..249).map(|n| Widget::Text(n.to_string())));
        let (panel, cut) = clip_panel(Panel {
            title: "t".into(),
            widgets,
        });
        assert!(cut);
        assert_eq!(panel.widgets.len(), PANEL_WIDGETS_MAX);
        let Widget::Chart { points, .. } = &panel.widgets[0] else {
            panic!("chart moved");
        };
        // The newest points are kept.
        assert_eq!(points.len(), CHART_POINTS_MAX);
        assert_eq!(points.first(), Some(&80.0));
        assert_eq!(points.last(), Some(&199.0));
    }

    #[test]
    fn small_panel_is_untouched() {
        let panel = Panel {
            title: "t".into(),
            widgets: vec![Widget::Separator],
        };
        assert_eq!(clip_panel(panel.clone()), (panel, false));
    }
}
