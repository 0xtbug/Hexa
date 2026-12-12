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
/// Panels one plugin may show at once.
pub const PANELS_MAX: usize = 4;
/// Rows kept in one `rows` widget.
pub const ROWS_MAX: usize = 100;
/// The largest image file a panel shows.
pub const IMAGE_MAX: usize = 1024 * 1024;
/// The most pixels an image is drawn at, each way.
pub const IMAGE_SIDE_MAX: u16 = 512;
/// Image files a panel shows, by extension.
pub const IMAGE_TYPES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg"];

#[derive(Clone, Debug, PartialEq)]
pub struct StatusItem {
    pub text: String,
    pub tooltip: Option<String>,
    /// Clicking opens the plugin's panel with this id.
    pub opens_panel: Option<String>,
}

/// One line of a `rows` widget.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Sent as `click(id)` when the row is clicked.
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub trailing: Option<String>,
}

/// An image from the plugin's `assets/` folder, checked when the panel was
/// set.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Relative to the plugin's folder, such as "assets/logo.png".
    pub path: String,
    pub width: u16,
    pub height: u16,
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
    Rows(Vec<Row>),
    Image(Image),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// One of the plugin's up to [`PANELS_MAX`] panels.
    pub id: String,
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
        match widget {
            Widget::Chart { points, .. } if points.len() > CHART_POINTS_MAX => {
                points.drain(..points.len() - CHART_POINTS_MAX);
                cut = true;
            }
            Widget::Rows(rows) if rows.len() > ROWS_MAX => {
                rows.truncate(ROWS_MAX);
                cut = true;
            }
            _ => {}
        }
    }
    (panel, cut)
}

/// Whether `id` can name a panel: 1 to 32 lowercase letters, digits and
/// dashes.
pub fn valid_panel_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Checks an image widget against the plugin's folder `root`: a file under
/// `assets/` of a known type, at most [`IMAGE_MAX`] bytes, drawn at 1 to
/// [`IMAGE_SIDE_MAX`] pixels each way.
pub fn check_image(root: &std::path::Path, image: &Image) -> Result<(), String> {
    let side = 1..=IMAGE_SIDE_MAX;
    if !side.contains(&image.width) || !side.contains(&image.height) {
        return Err("images are drawn at 1 to 512 pixels each way".into());
    }
    let inside_assets = image.path.strip_prefix("assets/").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
    }) && !image.path.contains(['\\', ':']);
    if !inside_assets {
        return Err(format!(
            "{}: images come from the plugin's assets/ folder",
            image.path
        ));
    }
    let known = std::path::Path::new(&image.path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_TYPES.contains(&e.to_ascii_lowercase().as_str()));
    if !known {
        return Err(format!(
            "{}: images are PNG, JPEG, GIF, WebP or SVG",
            image.path
        ));
    }
    let meta = std::fs::metadata(root.join(&image.path))
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| format!("{}: no file there", image.path))?;
    if meta.len() > IMAGE_MAX as u64 {
        return Err(format!("{}: images are at most 1 MB", image.path));
    }
    Ok(())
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
            id: "main".into(),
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
            id: "main".into(),
            title: "t".into(),
            widgets: vec![Widget::Separator],
        };
        assert_eq!(clip_panel(panel.clone()), (panel, false));
    }
}
