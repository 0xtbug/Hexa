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
/// Rows kept in one `table` widget.
pub const TABLE_ROWS_MAX: usize = 500;
/// Columns kept in one `table` widget.
pub const TABLE_COLUMNS_MAX: usize = 12;
/// Choices kept in one `select` widget.
pub const CHOICES_MAX: usize = 200;
/// Characters kept in one `markdown` widget.
pub const MARKDOWN_MAX: usize = 20_000;
/// Tabs one plugin may have at once.
pub const TABS_MAX: usize = 8;
/// How deep `group-start` may nest.
pub const GROUP_DEPTH_MAX: usize = 6;
/// The most pixels between and around the widgets of a group.
const GAP_MAX: u8 = 48;
const GRID_COLUMNS_MAX: u8 = 6;
/// Menu items one plugin may have in each menu.
pub const MENU_ITEMS_MAX: usize = 5;
/// Toolbar buttons one plugin may have.
pub const TOOLBAR_ITEMS_MAX: usize = 2;
/// Characters of a menu item's label.
pub const MENU_LABEL_MAX: usize = 40;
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
    Markdown(String),
    Table {
        columns: Vec<String>,
        rows: Vec<TableRow>,
    },
    Select {
        id: String,
        label: String,
        options: Vec<Choice>,
        /// The id of the choice shown.
        selected: Option<String>,
    },
    /// A field that hides what is typed.
    Password {
        id: String,
        label: String,
    },
    TextArea {
        id: String,
        label: String,
        value: String,
    },
    Label {
        text: String,
        color: WidgetColor,
        size: TextSize,
        bold: bool,
        mono: bool,
    },
    /// A bar in a color; `fraction` from 0 to 1.
    Meter {
        label: String,
        value: String,
        fraction: f32,
        color: WidgetColor,
    },
    StyledButton {
        id: String,
        label: String,
        style: ButtonStyle,
        /// A Lucide name.
        icon: Option<String>,
    },
    Group(Group, Vec<Widget>),
}

/// A color that follows the theme, or a fixed `0xrrggbb`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetColor {
    Text,
    Muted,
    Accent,
    Success,
    Warning,
    Danger,
    Info,
    Rgb(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSize {
    Small,
    Normal,
    Large,
    Title,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    Normal,
    Primary,
    Danger,
    Quiet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Column,
    Row,
    /// Side by side, wrapping.
    Flow,
    /// This many columns.
    Grid(u8),
}

/// How a group lays out its widgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    pub layout: Layout,
    /// Pixels between the widgets.
    pub gap: u8,
    /// Pixels around them.
    pub padding: u8,
    pub background: Option<WidgetColor>,
    pub border: Option<WidgetColor>,
}

/// One entry of the flat list a plugin sends: WIT types can't hold
/// themselves, so groups come as a start and an end.
#[derive(Clone, Debug, PartialEq)]
pub enum WidgetPart {
    Widget(Widget),
    Start(Group),
    End,
}

/// Puts the widgets between a group's start and end into it, and says
/// whether any were left out for being over [`PANEL_WIDGETS_MAX`].
pub fn nest(parts: Vec<WidgetPart>) -> Result<(Vec<Widget>, bool), String> {
    let mut open: Vec<(Group, Vec<Widget>)> = Vec::new();
    let mut top = Vec::new();
    let mut cut = false;
    for (ix, part) in parts.into_iter().enumerate() {
        // Ends still count past the limit, so every group is closed.
        let over = ix >= PANEL_WIDGETS_MAX;
        cut |= over;
        let done = match part {
            WidgetPart::Start(group) => {
                if open.len() >= GROUP_DEPTH_MAX {
                    return Err(format!("groups nest at most {GROUP_DEPTH_MAX} deep"));
                }
                check_group(&group)?;
                open.push((group, Vec::new()));
                continue;
            }
            WidgetPart::End => {
                let (group, inside) = open.pop().ok_or("a group-end without a group-start")?;
                Widget::Group(group, inside)
            }
            WidgetPart::Widget(_) if over => continue,
            WidgetPart::Widget(widget) => widget,
        };
        match open.last_mut() {
            Some((_, inside)) => inside.push(done),
            None => top.push(done),
        }
    }
    if open.is_empty() {
        Ok((top, cut))
    } else {
        Err("a group-start without a group-end".into())
    }
}

fn check_group(group: &Group) -> Result<(), String> {
    if group.gap > GAP_MAX || group.padding > GAP_MAX {
        return Err(format!("gap and padding are at most {GAP_MAX}"));
    }
    if let Layout::Grid(columns) = group.layout
        && !(1..=GRID_COLUMNS_MAX).contains(&columns)
    {
        return Err(format!("grids have 1 to {GRID_COLUMNS_MAX} columns"));
    }
    Ok(())
}

/// Calls `f` with every widget, those inside groups included.
pub fn walk<'a>(widgets: &'a [Widget], f: &mut impl FnMut(&'a Widget)) {
    for widget in widgets {
        f(widget);
        if let Widget::Group(_, inside) = widget {
            walk(inside, f);
        }
    }
}

/// One row of a `table` widget, with a cell for every column.
#[derive(Clone, Debug, PartialEq)]
pub struct TableRow {
    /// Sent as `click(id)`; empty for a row that isn't clickable.
    pub id: String,
    pub cells: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// Where a plugin's menu item shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuPlace {
    Host,
    Terminal,
    Tab,
    Toolbar,
    /// Files in the SFTP tab.
    Sftp,
}

/// A file or folder a menu item was picked on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePick {
    pub path: String,
    pub is_folder: bool,
    /// On this PC, not on the server.
    pub on_this_pc: bool,
}

impl MenuPlace {
    /// The name plugin authors know it by.
    fn name(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Terminal => "terminal",
            Self::Tab => "tab",
            Self::Toolbar => "toolbar",
            Self::Sftp => "sftp",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub id: String,
    pub label: String,
    pub place: MenuPlace,
}

/// Checks a `set-menu` list: how many items a place takes, their ids and
/// their labels.
pub fn check_menu(items: &[MenuItem]) -> Result<(), String> {
    for place in [
        MenuPlace::Host,
        MenuPlace::Terminal,
        MenuPlace::Tab,
        MenuPlace::Toolbar,
        MenuPlace::Sftp,
    ] {
        let max = if place == MenuPlace::Toolbar {
            TOOLBAR_ITEMS_MAX
        } else {
            MENU_ITEMS_MAX
        };
        let here: Vec<&MenuItem> = items.iter().filter(|i| i.place == place).collect();
        if here.len() > max {
            return Err(format!("at most {max} items in the {} menu", place.name()));
        }
        if here
            .iter()
            .enumerate()
            .any(|(ix, item)| here[..ix].iter().any(|other| other.id == item.id))
        {
            return Err(format!(
                "two items in the {} menu share an id",
                place.name()
            ));
        }
    }
    for item in items {
        if !(1..=64).contains(&item.id.chars().count()) {
            return Err("menu item ids are 1 to 64 characters".into());
        }
        let label = item.label.trim();
        if label.is_empty()
            || label.chars().count() > MENU_LABEL_MAX
            || label.chars().any(char::is_control)
        {
            return Err(format!(
                "menu labels are one line of 1 to {MENU_LABEL_MAX} characters"
            ));
        }
    }
    Ok(())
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
    cut |= clip_widgets(&mut panel.widgets);
    (panel, cut)
}

/// Cuts each widget to its own limits; whether anything was cut.
fn clip_widgets(widgets: &mut [Widget]) -> bool {
    let mut cut = false;
    for widget in widgets {
        match widget {
            Widget::Group(_, inside) => cut |= clip_widgets(inside),
            Widget::Chart { points, .. } if points.len() > CHART_POINTS_MAX => {
                points.drain(..points.len() - CHART_POINTS_MAX);
                cut = true;
            }
            Widget::Rows(rows) if rows.len() > ROWS_MAX => {
                rows.truncate(ROWS_MAX);
                cut = true;
            }
            Widget::Markdown(text) if text.chars().count() > MARKDOWN_MAX => {
                *text = text.chars().take(MARKDOWN_MAX).collect();
                cut = true;
            }
            Widget::Select { options, .. } if options.len() > CHOICES_MAX => {
                options.truncate(CHOICES_MAX);
                cut = true;
            }
            Widget::Table { columns, rows } => {
                cut |= columns.len() > TABLE_COLUMNS_MAX || rows.len() > TABLE_ROWS_MAX;
                columns.truncate(TABLE_COLUMNS_MAX);
                rows.truncate(TABLE_ROWS_MAX);
                for row in rows {
                    // Drawing counts on a cell for every column.
                    cut |= row.cells.len() > columns.len();
                    row.cells.resize(columns.len(), String::new());
                }
            }
            _ => {}
        }
    }
    cut
}

/// Whether `id` can name a panel: 1 to 32 lowercase letters, digits and
/// dashes.
pub fn valid_panel_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `path` names a file under the plugin's `assets/` folder.
pub(crate) fn inside_assets(path: &str) -> bool {
    path.strip_prefix("assets/").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
    }) && !path.contains(['\\', ':'])
}

/// Checks an image widget against the plugin's folder `root`: a file under
/// `assets/` of a known type, at most [`IMAGE_MAX`] bytes, drawn at 1 to
/// [`IMAGE_SIDE_MAX`] pixels each way.
pub fn check_image(root: &std::path::Path, image: &Image) -> Result<(), String> {
    let side = 1..=IMAGE_SIDE_MAX;
    if !side.contains(&image.width) || !side.contains(&image.height) {
        return Err("images are drawn at 1 to 512 pixels each way".into());
    }
    if !inside_assets(&image.path) {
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
    fn tables_get_a_cell_for_every_column() {
        let row = |cells: &[&str]| TableRow {
            id: String::new(),
            cells: cells.iter().map(|c| c.to_string()).collect(),
        };
        let (panel, cut) = clip_panel(Panel {
            id: "main".into(),
            title: "t".into(),
            widgets: vec![Widget::Table {
                columns: vec!["a".into(), "b".into()],
                rows: vec![row(&["1"]), row(&["1", "2", "3"])],
            }],
        });
        assert!(cut);
        assert_eq!(
            panel.widgets,
            [Widget::Table {
                columns: vec!["a".into(), "b".into()],
                rows: vec![row(&["1", ""]), row(&["1", "2"])],
            }]
        );
    }

    #[test]
    fn menus_have_limits() {
        let item = |id: &str, label: &str, place| MenuItem {
            id: id.into(),
            label: label.into(),
            place,
        };
        let ok = item("a", "Ping", MenuPlace::Host);
        assert!(check_menu(&[ok.clone(), item("a", "Ping", MenuPlace::Tab)]).is_ok());
        assert!(check_menu(&[ok.clone(), ok.clone()]).is_err());
        assert!(check_menu(&[item("", "x", MenuPlace::Host)]).is_err());
        assert!(check_menu(&[item("a", "two\nlines", MenuPlace::Host)]).is_err());
        assert!(check_menu(&[item("a", " ", MenuPlace::Host)]).is_err());
        let toolbar: Vec<MenuItem> = (0..3)
            .map(|n| item(&n.to_string(), "x", MenuPlace::Toolbar))
            .collect();
        assert!(check_menu(&toolbar[..2]).is_ok());
        assert!(check_menu(&toolbar).is_err());
    }

    #[test]
    fn groups_nest() {
        let group = |layout| Group {
            layout,
            gap: 8,
            padding: 0,
            background: None,
            border: None,
        };
        let text = |t: &str| WidgetPart::Widget(Widget::Text(t.into()));
        let start = |layout| WidgetPart::Start(group(layout));
        let (widgets, cut) = nest(vec![
            text("a"),
            start(Layout::Row),
            text("b"),
            start(Layout::Column),
            text("c"),
            WidgetPart::End,
            WidgetPart::End,
        ])
        .unwrap();
        assert!(!cut);
        assert_eq!(widgets.len(), 2);
        let mut seen = Vec::new();
        walk(&widgets, &mut |w| {
            if let Widget::Text(t) = w {
                seen.push(t.as_str());
            }
        });
        assert_eq!(seen, ["a", "b", "c"]);

        assert!(nest(vec![WidgetPart::End]).is_err());
        assert!(nest(vec![start(Layout::Row)]).is_err());
        assert!(nest(vec![start(Layout::Grid(7)), WidgetPart::End]).is_err());
        assert!(
            nest(vec![start(Layout::Row); 7])
                .unwrap_err()
                .contains("deep")
        );
        // Over the limit the widgets go, and the group still closes.
        let mut parts = vec![start(Layout::Column)];
        parts.extend(vec![text("x"); PANEL_WIDGETS_MAX + 5]);
        parts.push(WidgetPart::End);
        let (widgets, cut) = nest(parts).unwrap();
        assert!(cut);
        let Widget::Group(_, inside) = &widgets[0] else {
            panic!("no group");
        };
        assert_eq!(inside.len(), PANEL_WIDGETS_MAX - 1);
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
