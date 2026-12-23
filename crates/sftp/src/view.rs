//! The SFTP dock tab (PRD S-1..S-3): local files on the left, remote on the
//! right, the transfer queue underneath. Drag a row across, double-click a
//! file, or use the buttons to copy; drop files from the OS on the remote
//! side to upload them.

use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use anyhow::Result;
use futures::channel::oneshot;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::table::{
    Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, Size, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_session::Connection;

use crate::fs::{
    Entry, Remote, list_local, local_drives, local_parent, remote_join, remote_parent,
};
use crate::transfer::{Direction, TransferInfo, TransferQueue, TransferState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

/// Runs `future` on the SSH runtime; the answer comes back on the receiver.
fn on_runtime<T: Send + 'static>(
    future: impl Future<Output = Result<T>> + Send + 'static,
) -> oneshot::Receiver<Result<T>> {
    let (tx, rx) = oneshot::channel();
    hexa_session::runtime().spawn(async move {
        let _ = tx.send(future.await);
    });
    rx
}

/// Opens a local file in its app; `choose` asks which app (Windows' "Open
/// with" dialog; elsewhere the default app opens it).
fn open_path(path: &std::path::Path, choose: bool, cx: &mut App) {
    if choose && cfg!(windows) {
        let opened = std::process::Command::new("rundll32.exe")
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .spawn();
        if opened.is_ok() {
            return;
        }
    }
    cx.open_with_system(path);
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn format_time(seconds: Option<i64>) -> String {
    let Some(seconds) = seconds else {
        return String::new();
    };
    jiff::Timestamp::from_second(seconds)
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%-m/%-d/%Y, %-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}

/// `rwxr-xr-x` for the low nine mode bits.
pub fn format_mode(mode: u32) -> String {
    (0..9)
        .map(|i| {
            let bit = 1 << (8 - i);
            if mode & bit == 0 {
                '-'
            } else {
                ['r', 'w', 'x'][i % 3]
            }
        })
        .collect()
}

/// A row being dragged to the other side.
#[derive(Clone)]
struct DraggedEntry {
    from: Side,
    name: String,
    is_dir: bool,
}

/// The row under the pointer while it is dragged: the whole row in the
/// accent color, as Termius shows it.
struct DragPreview {
    name: SharedString,
    icon: IconName,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .w(rems(22.))
            .gap_2()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .bg(theme.primary.opacity(0.9))
            .text_color(theme.primary_foreground)
            .shadow_lg()
            .text_sm()
            .child(Icon::new(self.icon).small())
            .child(div().truncate().child(self.name.clone()))
    }
}

/// The icon for a row, by kind and extension.
fn file_icon(entry: &Entry) -> IconName {
    if entry.is_dir {
        return IconName::Folder;
    }
    if entry.is_link {
        return IconName::FileSymlink;
    }
    let ext = entry
        .name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "ico" | "tif" | "tiff"
        | "heic" => IconName::FileImage,
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst" | "deb" | "rpm"
        | "jar" | "iso" => IconName::FileArchive,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => IconName::FileMusic,
        "mp4" | "mkv" | "mov" | "avi" | "webm" => IconName::FilePlay,
        "csv" | "xls" | "xlsx" | "ods" => IconName::FileSpreadsheet,
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" | "exe" => IconName::FileTerminal,
        "pem" | "key" | "pub" | "crt" | "cer" | "p12" | "pfx" | "ppk" => IconName::FileKey,
        "rs" | "py" | "js" | "ts" | "go" | "c" | "h" | "cpp" | "java" | "rb" | "php" | "html"
        | "css" | "json" | "yaml" | "yml" | "toml" | "xml" | "lua" => IconName::FileCode,
        "txt" | "md" | "log" | "pdf" | "doc" | "docx" | "rtf" | "conf" | "cfg" | "ini" | "env" => {
            IconName::FileText
        }
        _ => IconName::File,
    }
}

/// `drwxr-xr-x`: the kind, then the mode bits.
fn mode_line(entry: &Entry) -> Option<String> {
    let mode = entry.permissions?;
    let kind = if entry.is_link {
        'l'
    } else if entry.is_dir {
        'd'
    } else {
        '-'
    };
    Some(format!("{kind}{}", format_mode(mode)))
}

struct FileTable {
    side: Side,
    /// The rows shown: `all` through the filter, after a ".." row.
    entries: Vec<Entry>,
    all: Vec<Entry>,
    filter: String,
    /// The folder has a parent, so a ".." row leads up.
    has_parent: bool,
    /// Names starting with a dot show.
    show_hidden: bool,
    /// Select All: every row is picked until a row is clicked.
    all_selected: bool,
    /// The column the rows are sorted by.
    sort: (usize, ColumnSort),
    /// The Name column takes the room the others leave.
    name_width: f32,
    loading: bool,
    panel: WeakEntity<SftpPanel>,
}

/// The ".." row's name.
const PARENT: &str = "..";

impl FileTable {
    const NAME: usize = 0;
    const MODIFIED: usize = 1;
    const SIZE: usize = 2;
    const KIND: usize = 3;
    const DATE_WIDTH: f32 = 150.;
    const SIZE_WIDTH: f32 = 100.;
    const KIND_WIDTH: f32 = 110.;

    fn apply_filter(&mut self) {
        let needle = self.filter.trim().to_lowercase();
        let parent = self.has_parent && needle.is_empty();
        self.entries = parent
            .then(|| Entry {
                name: PARENT.into(),
                is_dir: true,
                size: 0,
                modified: None,
                permissions: None,
                is_link: false,
            })
            .into_iter()
            .collect();
        let mut rows: Vec<Entry> = self
            .all
            .iter()
            .filter(|e| self.show_hidden || !e.name.starts_with('.'))
            .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
            .cloned()
            .collect();
        let (col, sort) = self.sort;
        let by_name = |a: &Entry, b: &Entry| a.name.to_lowercase().cmp(&b.name.to_lowercase());
        rows.sort_by(|a, b| {
            let order = match col {
                Self::MODIFIED => a.modified.cmp(&b.modified),
                Self::SIZE => a.size.cmp(&b.size),
                Self::KIND => kind_of(a).cmp(&kind_of(b)),
                _ => std::cmp::Ordering::Equal,
            }
            .then_with(|| by_name(a, b));
            let order = if sort == ColumnSort::Descending {
                order.reverse()
            } else {
                order
            };
            // Folders stay on top, as Termius keeps them.
            b.is_dir.cmp(&a.is_dir).then(order)
        });
        self.entries.extend(rows);
    }

    /// The rows an action works on: every row after Select All, else none.
    fn picked(&self) -> Vec<Entry> {
        if self.all_selected {
            self.entries
                .iter()
                .filter(|e| e.name != PARENT)
                .cloned()
                .collect()
        } else {
            Vec::new()
        }
    }
}

/// "folder", or a file's extension as Termius shows it.
fn kind_of(entry: &Entry) -> String {
    if entry.is_dir {
        return "folder".into();
    }
    // "config-7.0.0-1016-oracle" has no extension: only a short, plain
    // ending after the last dot counts.
    match entry.name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            ext.to_lowercase()
        }
        _ => "file".into(),
    }
}

impl TableDelegate for FileTable {
    fn columns_count(&self, _: &App) -> usize {
        4
    }

    fn rows_count(&self, _: &App) -> usize {
        self.entries.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        match col_ix {
            Self::NAME => {
                Column::new("name", hexa_i18n::t("Name", "Nama")).width(px(self.name_width))
            }
            Self::MODIFIED => Column::new("modified", hexa_i18n::t("Date Modified", "Diubah"))
                .width(px(Self::DATE_WIDTH)),
            Self::SIZE => {
                Column::new("size", hexa_i18n::t("Size", "Ukuran")).width(px(Self::SIZE_WIDTH))
            }
            _ => Column::new("kind", hexa_i18n::t("Kind", "Jenis")).width(px(Self::KIND_WIDTH)),
        }
        // The arrow follows the sort; a refresh would otherwise reset it.
        .map(|column| {
            if self.sort.0 == col_ix {
                column.sort(self.sort.1)
            } else {
                column.sortable()
            }
        })
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .w_full()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().foreground)
            .child(self.column(col_ix, cx).name)
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        // Back to plain: by name, A to Z.
        self.sort = if sort == ColumnSort::Default {
            (Self::NAME, ColumnSort::Ascending)
        } else {
            (col_ix, sort)
        };
        self.apply_filter();
        cx.notify();
    }

    fn loading(&self, _: &App) -> bool {
        self.loading
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let row = div().id(("row", row_ix));
        let Some(entry) = self.entries.get(row_ix) else {
            return row;
        };
        if entry.name == PARENT {
            return row;
        }
        let row = row.when(self.all_selected, |row| row.bg(cx.theme().table_active));
        let dragged = DraggedEntry {
            from: self.side,
            name: entry.name.clone(),
            is_dir: entry.is_dir,
        };
        let icon = file_icon(entry);
        let panel = self.panel.clone();
        let side = self.side;
        row.on_drag(dragged, move |dragged, _, _, cx| {
            // The other side shows "Drop files here" while this drags.
            _ = panel.update(cx, |panel, cx| {
                panel.drag_from = Some(side);
                cx.notify();
            });
            cx.new(|_| DragPreview {
                name: dragged.name.clone().into(),
                icon,
            })
        })
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(entry) = self.entries.get(row_ix) else {
            return div().into_any_element();
        };
        let muted = cx.theme().muted_foreground;
        match col_ix {
            Self::NAME => h_flex()
                .gap_3()
                .min_w_0()
                .items_center()
                .child(if entry.is_dir {
                    hexa_theme::os::folder(rems(1.375))
                        .text_color(cx.theme().info)
                        .into_any_element()
                } else {
                    div()
                        .size(rems(1.375))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(file_icon(entry)).text_color(muted))
                        .into_any_element()
                })
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(entry.name.clone()),
                        )
                        .when_some(
                            (entry.name != PARENT).then(|| mode_line(entry)).flatten(),
                            |this, mode| {
                                this.child(
                                    div()
                                        .text_size(rems(0.6875))
                                        .line_height(rems(0.875))
                                        .text_color(muted)
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .child(mode),
                                )
                            },
                        ),
                )
                .into_any_element(),
            Self::SIZE => div()
                .text_sm()
                .text_color(muted)
                .child(if entry.is_dir {
                    "- -".to_string()
                } else {
                    format_size(entry.size)
                })
                .when(entry.name == PARENT, |this| this.invisible())
                .into_any_element(),
            Self::MODIFIED => div()
                .text_sm()
                .text_color(muted)
                .child(format_time(entry.modified))
                .into_any_element(),
            Self::KIND => div()
                .text_sm()
                .text_color(muted)
                .when(entry.name != PARENT, |this| this.child(kind_of(entry)))
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let entry = self.entries.get(row_ix)?;
        Some(match col_ix {
            Self::NAME => entry.name.clone().into(),
            Self::SIZE if !entry.is_dir => format_size(entry.size).into(),
            _ => return None,
        })
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(entry) = self.entries.get(row_ix).cloned() else {
            return menu;
        };
        if entry.name == PARENT {
            return menu;
        }
        let targets = if self.all_selected {
            self.picked()
        } else {
            vec![entry]
        };
        let panel = self.panel.upgrade();
        let ready = panel.as_ref().is_some_and(|p| p.read(cx).queue.is_some());
        let extra = panel.map(|p| p.read(cx).extra_items.clone());
        actions_menu(
            menu,
            self.panel.clone(),
            MenuState {
                side: self.side,
                targets,
                extra: extra.unwrap_or_default(),
                show_hidden: self.show_hidden,
                ready,
            },
        )
    }
}

/// An item someone else, such as a plugin, adds to the menu of files.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtraItem {
    pub label: SharedString,
    /// Whose it is, and what they call it.
    pub owner: String,
    pub id: String,
}

/// A file or folder an [`ExtraItem`] was picked on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickedFile {
    pub path: String,
    pub is_dir: bool,
    pub side: Side,
}

/// An [`ExtraItem`] was picked.
pub struct ExtraPicked {
    pub owner: String,
    pub item: String,
    /// The connected host, for files on the server.
    pub host: Option<i64>,
    pub files: Vec<PickedFile>,
}

/// What the Actions menu needs to know about a side.
struct MenuState {
    side: Side,
    /// The rows the file actions work on.
    targets: Vec<Entry>,
    extra: Rc<Vec<ExtraItem>>,
    show_hidden: bool,
    /// A host is connected, so rows can be copied across.
    ready: bool,
}

#[derive(Clone, Copy)]
enum MenuAction {
    Open,
    OpenWith,
    Copy,
    Rename,
    Delete,
    Refresh,
    NewFolder,
    ToggleHidden,
    SelectAll,
    Chmod,
    Close,
}

/// Termius's Actions list, for the header button and a row's right-click.
fn actions_menu(menu: PopupMenu, panel: WeakEntity<SftpPanel>, state: MenuState) -> PopupMenu {
    let MenuState {
        side,
        targets,
        extra,
        show_hidden,
        ready,
    } = state;
    let one = targets.len() == 1;
    let one_file = one && !targets[0].is_dir;
    let item = |label: &'static str, icon: IconName, action: MenuAction| {
        let panel = panel.clone();
        let targets = targets.clone();
        PopupMenuItem::new(label)
            .icon(Icon::new(icon))
            .on_click(move |_, window, cx| {
                let panel = panel.clone();
                let targets = targets.clone();
                // Runs once the menu has closed, outside its handlers.
                window.defer(cx, move |window, cx| {
                    _ = panel.update(cx, |panel, cx| {
                        panel.run_action(side, action, targets, window, cx)
                    });
                });
            })
    };
    let extra_item = |extra: &ExtraItem| {
        let (panel, targets) = (panel.clone(), targets.clone());
        let (owner, id) = (extra.owner.clone(), extra.id.clone());
        PopupMenuItem::new(extra.label.clone()).on_click(move |_, _, cx| {
            _ = panel.update(cx, |panel, cx| {
                panel.pick_extra(side, &owner, &id, &targets, cx)
            });
        })
    };
    let menu = menu
        .item(
            item(
                hexa_i18n::t("Open", "Buka"),
                IconName::FolderOpen,
                MenuAction::Open,
            )
            .disabled(!one),
        )
        .item(
            item(
                hexa_i18n::t("Open with...", "Buka dengan..."),
                IconName::AppWindow,
                MenuAction::OpenWith,
            )
            .disabled(!one_file),
        )
        .item(
            item(
                hexa_i18n::t("Copy to target directory", "Salin ke folder tujuan"),
                IconName::CopyPlus,
                MenuAction::Copy,
            )
            .disabled(targets.is_empty() || !ready),
        )
        .item(
            item(
                hexa_i18n::t("Rename", "Ganti nama"),
                IconName::Pencil,
                MenuAction::Rename,
            )
            .disabled(!one),
        )
        .when(side == Side::Remote, |menu| {
            menu.item(
                item(
                    hexa_i18n::t("Edit permissions", "Ubah izin"),
                    IconName::Lock,
                    MenuAction::Chmod,
                )
                .disabled(!one),
            )
        })
        .item(
            item(
                hexa_i18n::t("Delete", "Hapus"),
                IconName::Trash,
                MenuAction::Delete,
            )
            .danger()
            .disabled(targets.is_empty()),
        )
        .when(!extra.is_empty() && !targets.is_empty(), |menu| {
            let items = extra.iter().map(extra_item);
            items.fold(menu.separator(), |menu, item| menu.item(item))
        })
        .separator()
        .item(item(
            hexa_i18n::t("Refresh", "Muat ulang"),
            IconName::RefreshCw,
            MenuAction::Refresh,
        ))
        .item(item(
            hexa_i18n::t("New Folder", "Folder Baru"),
            IconName::FolderPlus,
            MenuAction::NewFolder,
        ))
        .item(
            item(
                hexa_i18n::t("Show Hidden Files", "Tampilkan File Tersembunyi"),
                IconName::Eye,
                MenuAction::ToggleHidden,
            )
            .checked(show_hidden),
        )
        .item(item(
            hexa_i18n::t("Select All", "Pilih Semua"),
            IconName::ListChecks,
            MenuAction::SelectAll,
        ));
    if side == Side::Remote {
        menu.separator().item(
            item(
                hexa_i18n::t("Close", "Tutup"),
                IconName::Close,
                MenuAction::Close,
            )
            .danger(),
        )
    } else {
        menu
    }
}

struct Pane {
    /// A local path or an absolute remote path.
    dir: String,
    table: Entity<TableState<FileTable>>,
    path: Entity<InputState>,
    filter: Entity<InputState>,
    error: Option<SharedString>,
    /// Folders before this one, for Back, and after it, for Forward.
    back: Vec<String>,
    forward: Vec<String>,
    /// The path shows as a text box instead of the breadcrumb.
    editing: bool,
    filtering: bool,
}

impl Pane {
    fn selected(&self, cx: &App) -> Option<Entry> {
        let table = self.table.read(cx);
        let row = table.selected_row()?;
        table
            .delegate()
            .entries
            .get(row)
            .filter(|e| e.name != PARENT)
            .cloned()
    }
}

/// Asks the workspace to pick a host for the remote side.
pub struct PickHost;

/// Asks the workspace to connect the remote side to a saved host.
pub struct ConnectHost(pub i64);

/// A saved host in the remote side's picker.
#[derive(Clone)]
pub struct PickerHost {
    pub id: i64,
    pub label: String,
    /// "ssh, root, tag", under the name.
    pub detail: String,
    pub group: Option<String>,
    /// The OS found on it, for its logo; empty when not known.
    pub os: String,
}

/// The breadcrumb of a folder: each part's name and the path it opens.
fn crumbs(side: Side, dir: &str) -> Vec<(String, String)> {
    let windows = side == Side::Local && cfg!(windows);
    if windows {
        if dir.is_empty() {
            return vec![(hexa_i18n::t("This PC", "PC ini").into(), String::new())];
        }
        let mut out = Vec::new();
        let mut path = String::new();
        for part in dir.split(['\\', '/']).filter(|p| !p.is_empty()) {
            if path.is_empty() {
                path = format!("{part}\\");
            } else {
                if !path.ends_with('\\') {
                    path.push('\\');
                }
                path.push_str(part);
            }
            out.push((part.to_string(), path.clone()));
        }
        return out;
    }
    let mut out = vec![("/".to_string(), "/".to_string())];
    let mut path = String::new();
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        path.push('/');
        path.push_str(part);
        out.push((part.to_string(), path.clone()));
    }
    out
}

pub struct SftpPanel {
    label: SharedString,
    /// Saved hosts for the picker, and the group open in it.
    hosts: Vec<PickerHost>,
    picker_group: Option<String>,
    search: Entity<InputState>,
    /// The picker shows even though a host is connected.
    picking: bool,
    /// A connection page while a host connects.
    connecting: Option<AnyView>,
    /// The connected host's OS, for its logo.
    remote_os: String,
    /// The side a row is being dragged from, so the other shows its drop
    /// hint.
    drag_from: Option<Side>,
    /// Remote files downloaded to open: transfer id, local copy, and whether
    /// to ask which app opens it.
    open_after: Vec<(u64, PathBuf, bool)>,
    /// The host on the remote side; `None` until one is picked.
    host: Option<SharedString>,
    /// Its id, 0 for one that isn't saved.
    host_id: i64,
    extra_items: Rc<Vec<ExtraItem>>,
    remote: Option<Remote>,
    queue: Option<TransferQueue>,
    local: Pane,
    remote_pane: Pane,
    focus_handle: FocusHandle,
    polling: bool,
    _subscriptions: Vec<Subscription>,
}

impl SftpPanel {
    /// Shows `local_dir` beside the remote home folder of `connection`, or
    /// beside a host picker when there is no connection yet.
    pub fn new(
        label: Option<String>,
        connection: Option<Connection>,
        local_dir: PathBuf,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let this = cx.entity().downgrade();
            let mut subscriptions = Vec::new();
            let mut pane = |side: Side, dir: String, cx: &mut Context<Self>| {
                let table = cx.new(|cx| {
                    TableState::new(
                        FileTable {
                            side,
                            entries: Vec::new(),
                            all: Vec::new(),
                            filter: String::new(),
                            has_parent: false,
                            show_hidden: false,
                            all_selected: false,
                            sort: (FileTable::NAME, ColumnSort::Ascending),
                            name_width: 280.,
                            loading: true,
                            panel: this.clone(),
                        },
                        window,
                        cx,
                    )
                    .row_selectable(true)
                    .col_movable(false)
                    .sortable(true)
                });
                let filter = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(hexa_i18n::t("Filter", "Saring"))
                });
                subscriptions.push(cx.subscribe_in(
                    &filter,
                    window,
                    move |this, input, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            this.pane(side).table.update(cx, |t, cx| {
                                t.delegate_mut().filter = text;
                                t.delegate_mut().apply_filter();
                                t.refresh(cx);
                            });
                        }
                    },
                ));
                subscriptions.push(cx.subscribe_in(
                    &table,
                    window,
                    move |this, _, event: &TableEvent, window, cx| {
                        match event {
                            TableEvent::DoubleClickedRow(row) => {
                                this.open_row(side, *row, window, cx)
                            }
                            // A click ends Select All.
                            TableEvent::SelectRow(_) => {
                                this.pane(side).table.update(cx, |t, cx| {
                                    if t.delegate().all_selected {
                                        t.delegate_mut().all_selected = false;
                                        cx.notify();
                                    }
                                })
                            }
                            _ => {}
                        }
                    },
                ));
                let value = dir.clone();
                let path = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(hexa_i18n::t("This PC", "PC ini"))
                        .default_value(value)
                });
                subscriptions.push(cx.subscribe_in(
                    &path,
                    window,
                    move |this, input, event: &InputEvent, window, cx| match event {
                        InputEvent::PressEnter { .. } => {
                            let dir = input.read(cx).value().trim().to_string();
                            this.pane_mut(side).editing = false;
                            this.go(side, dir, window, cx);
                        }
                        InputEvent::Blur => {
                            this.pane_mut(side).editing = false;
                            cx.notify();
                        }
                        _ => {}
                    },
                ));
                Pane {
                    dir,
                    table,
                    path,
                    filter,
                    error: None,
                    back: Vec::new(),
                    forward: Vec::new(),
                    editing: false,
                    filtering: false,
                }
            };
            let local = pane(Side::Local, local_dir.display().to_string(), cx);
            let remote_pane = pane(Side::Remote, String::new(), cx);

            let search = cx
                .new(|cx| InputState::new(window, cx).placeholder(hexa_i18n::t("Search", "Cari")));
            subscriptions.push(cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()));
            let mut panel = Self {
                hosts: Vec::new(),
                picker_group: None,
                search,
                picking: false,
                connecting: None,
                remote_os: String::new(),
                drag_from: None,
                open_after: Vec::new(),
                label: "SFTP".into(),
                host: None,
                host_id: 0,
                extra_items: Rc::default(),
                remote: None,
                queue: None,
                local,
                remote_pane,
                focus_handle: cx.focus_handle(),
                polling: false,
                _subscriptions: subscriptions,
            };
            let dir = panel.local.dir.clone();
            panel.navigate(Side::Local, dir, window, cx);
            if let (Some(label), Some(connection)) = (label, connection) {
                panel.connect(label, connection, window, cx);
            }
            panel
        })
    }

    /// Points the remote side at a new connection, keeping the local side.
    pub fn connect(
        &mut self,
        label: String,
        connection: Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.label = format!("SFTP · {label}").into();
        self.host = Some(label.into());
        self.picking = false;
        self.connecting = None;
        self.remote_pane.back.clear();
        self.remote_pane.forward.clear();
        self.remote = None;
        self.queue = None;
        self.remote_pane.error = None;
        self.remote_pane.table.update(cx, |t, cx| {
            t.delegate_mut().entries.clear();
            t.delegate_mut().all.clear();
            cx.notify();
        });
        self.set_loading(Side::Remote, true, cx);
        self.start(connection, window, cx);
        cx.notify();
    }

    fn start(&mut self, connection: Connection, window: &mut Window, cx: &mut Context<Self>) {
        let opened = on_runtime(async move {
            let remote = Remote::open(connection).await?;
            let home = remote.home().await?;
            Ok((remote, home))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = opened
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!(hexa_i18n::t("cancelled", "dibatalkan"))));
            _ = this.update_in(cx, |this, window, cx| match result {
                Ok((remote, home)) => {
                    this.queue = Some(TransferQueue::new(remote.clone()));
                    this.remote = Some(remote);
                    this.navigate(Side::Remote, home, window, cx);
                }
                Err(e) => {
                    this.remote_pane.error = Some(format!("{e:#}").into());
                    this.set_loading(Side::Remote, false, cx);
                }
            });
        })
        .detach();
    }

    /// The saved host the remote side is on.
    pub fn set_host_id(&mut self, id: i64) {
        self.host_id = id;
    }

    /// Items to add to the files' menus.
    pub fn set_extra_items(&mut self, items: Vec<ExtraItem>, cx: &mut Context<Self>) {
        if *self.extra_items != items {
            self.extra_items = Rc::new(items);
            cx.notify();
        }
    }

    fn pick_extra(
        &self,
        side: Side,
        owner: &str,
        item: &str,
        targets: &[Entry],
        cx: &mut Context<Self>,
    ) {
        let files = targets.iter().map(|entry| PickedFile {
            path: self.child_path(side, &entry.name),
            is_dir: entry.is_dir,
            side,
        });
        cx.emit(ExtraPicked {
            owner: owner.to_string(),
            item: item.to_string(),
            host: Some(self.host_id).filter(|id| *id > 0 && self.remote.is_some()),
            files: files.collect(),
        });
    }

    /// Reads both folders again, after something else changed files.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(Side::Local, window, cx);
        if self.remote.is_some() {
            self.refresh(Side::Remote, window, cx);
        }
    }

    /// The connected host's OS, for the remote side's logo.
    pub fn set_remote_os(&mut self, os: String, cx: &mut Context<Self>) {
        self.remote_os = os;
        cx.notify();
    }

    /// The saved hosts the picker lists.
    pub fn set_hosts(&mut self, hosts: Vec<PickerHost>, cx: &mut Context<Self>) {
        self.hosts = hosts;
        cx.notify();
    }

    /// Shows a connection page on the remote side, or takes it away.
    pub fn set_connecting(&mut self, view: Option<AnyView>, cx: &mut Context<Self>) {
        self.connecting = view;
        cx.notify();
    }

    /// Opens `dir`, remembering where the pane was for Back.
    fn go(&mut self, side: Side, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane_mut(side);
        if pane.dir != dir {
            let from = pane.dir.clone();
            pane.back.push(from);
            pane.forward.clear();
        }
        self.navigate(side, dir, window, cx);
    }

    fn go_back(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane_mut(side);
        let Some(dir) = pane.back.pop() else {
            return;
        };
        let from = pane.dir.clone();
        pane.forward.push(from);
        self.navigate(side, dir, window, cx);
    }

    fn go_forward(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane_mut(side);
        let Some(dir) = pane.forward.pop() else {
            return;
        };
        let from = pane.dir.clone();
        pane.back.push(from);
        self.navigate(side, dir, window, cx);
    }

    fn edit_path(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane_mut(side);
        pane.editing = true;
        let input = pane.path.clone();
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }

    fn toggle_filter(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane_mut(side);
        pane.filtering = !pane.filtering;
        let input = pane.filter.clone();
        if pane.filtering {
            input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    fn pane(&self, side: Side) -> &Pane {
        match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote_pane,
        }
    }

    fn pane_mut(&mut self, side: Side) -> &mut Pane {
        match side {
            Side::Local => &mut self.local,
            Side::Remote => &mut self.remote_pane,
        }
    }

    fn set_loading(&mut self, side: Side, loading: bool, cx: &mut Context<Self>) {
        self.pane(side).table.update(cx, |t, cx| {
            t.delegate_mut().loading = loading;
            cx.notify();
        });
    }

    /// Shows `dir` in a pane; the path box and the listing follow once it
    /// loads.
    fn navigate(&mut self, side: Side, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set_loading(side, true, cx);
        let listing: oneshot::Receiver<Result<Vec<Entry>>> = match side {
            Side::Local => {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(list_local(&PathBuf::from(&dir)));
                rx
            }
            Side::Remote => {
                let Some(remote) = self.remote.clone() else {
                    return;
                };
                let path = dir.clone();
                on_runtime(async move { remote.list(&path).await })
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = listing
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("dibatalkan")));
            _ = this.update_in(cx, |this, window, cx| {
                let pane = this.pane_mut(side);
                match result {
                    Ok(entries) => {
                        let has_parent = match side {
                            Side::Local => local_parent(&PathBuf::from(&dir)).is_some(),
                            Side::Remote => remote_parent(&dir).is_some(),
                        };
                        pane.dir = dir.clone();
                        pane.error = None;
                        pane.table.update(cx, |t, cx| {
                            let table = t.delegate_mut();
                            table.all = entries;
                            table.has_parent = has_parent;
                            table.all_selected = false;
                            table.apply_filter();
                            table.loading = false;
                            t.clear_selection(cx);
                            t.refresh(cx);
                        });
                    }
                    Err(e) => {
                        pane.error = Some(format!("{e:#}").into());
                        pane.table.update(cx, |t, cx| {
                            t.delegate_mut().loading = false;
                            cx.notify();
                        });
                    }
                }
                let shown = pane.dir.clone();
                pane.path
                    .update(cx, |input, cx| input.set_value(shown, window, cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.pane(side).dir.clone();
        self.navigate(side, dir, window, cx);
    }

    fn go_up(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let dir = &self.pane(side).dir;
        let parent = match side {
            Side::Local => local_parent(&PathBuf::from(dir)).map(|p| p.display().to_string()),
            Side::Remote => remote_parent(dir),
        };
        if let Some(parent) = parent {
            self.go(side, parent, window, cx);
        }
    }

    fn child_path(&self, side: Side, name: &str) -> String {
        let dir = &self.pane(side).dir;
        match side {
            Side::Local => PathBuf::from(dir).join(name).display().to_string(),
            Side::Remote => remote_join(dir, name),
        }
    }

    fn open_row(&mut self, side: Side, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .pane(side)
            .table
            .read(cx)
            .delegate()
            .entries
            .get(row)
            .cloned()
        else {
            return;
        };
        if entry.name == PARENT {
            self.go_up(side, window, cx);
        } else if entry.is_dir {
            let dir = self.child_path(side, &entry.name);
            self.go(side, dir, window, cx);
        } else {
            self.transfer(side, &entry.name, false, window, cx);
        }
    }

    /// Copies a row from `from` to the folder open on the other side.
    fn transfer(
        &mut self,
        from: Side,
        name: &str,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local.dir.is_empty() {
            window.push_notification(
                Notification::info(hexa_i18n::t(
                    "Open a folder on a drive first",
                    "Buka folder di salah satu drive dulu",
                )),
                cx,
            );
            return;
        }
        let local_dir = PathBuf::from(&self.local.dir);
        let remote_dir = self.remote_pane.dir.clone();
        let source = self.child_path(from, name);
        let Some(queue) = self.queue.as_mut() else {
            return;
        };
        match from {
            Side::Local => queue.upload(PathBuf::from(source), &remote_dir),
            Side::Remote => queue.download(source, is_dir, &local_dir),
        };
        self.poll(window, cx);
    }

    fn upload_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let remote_dir = self.remote_pane.dir.clone();
        let Some(queue) = self.queue.as_mut() else {
            return;
        };
        for path in paths.paths() {
            queue.upload(path.clone(), &remote_dir);
        }
        self.poll(window, cx);
    }

    /// Redraws the queue while transfers run, then refreshes both sides.
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let busy = this.update_in(cx, |this, window, cx| {
                    cx.notify();
                    this.open_downloaded(cx);
                    let busy = this.queue.as_ref().is_some_and(TransferQueue::is_busy);
                    if !busy {
                        this.polling = false;
                        this.refresh(Side::Local, window, cx);
                        this.refresh(Side::Remote, window, cx);
                        this.announce_finished(window, cx);
                    }
                    busy
                });
                if !matches!(busy, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// A toast for each transfer that finished since the last one.
    fn announce_finished(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(queue) = &self.queue else { return };
        let done: Vec<TransferInfo> = queue
            .items()
            .into_iter()
            .filter(|i| i.state == TransferState::Done)
            .collect();
        if let [only] = done.as_slice() {
            let verb = match only.direction {
                Direction::Upload => "terunggah",
                Direction::Download => "terunduh",
            };
            window.push_notification(Notification::success(format!("{} {verb}", only.name)), cx);
        }
    }

    fn run_remote(
        &mut self,
        what: impl Future<Output = Result<()>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = on_runtime(what);
        cx.spawn_in(window, async move |this, cx| {
            let result = done
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("dibatalkan")));
            _ = this.update_in(cx, |this, window, cx| {
                if let Err(e) = result {
                    window.push_notification(Notification::error(format!("{e:#}")), cx);
                }
                this.refresh(Side::Remote, window, cx);
            });
        })
        .detach();
    }

    /// The Actions menu state for `side`: the picked rows, or the selected
    /// one.
    fn menu_state(&self, side: Side, cx: &App) -> MenuState {
        let pane = self.pane(side);
        let table = pane.table.read(cx).delegate();
        let targets = if table.all_selected {
            table.picked()
        } else {
            pane.selected(cx).into_iter().collect()
        };
        MenuState {
            side,
            targets,
            extra: self.extra_items.clone(),
            show_hidden: table.show_hidden,
            ready: self.queue.is_some(),
        }
    }

    fn run_action(
        &mut self,
        side: Side,
        action: MenuAction,
        targets: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = targets.first().cloned();
        match action {
            MenuAction::Open | MenuAction::OpenWith => {
                let Some(entry) = first else { return };
                if entry.is_dir {
                    let dir = self.child_path(side, &entry.name);
                    self.go(side, dir, window, cx);
                } else {
                    self.open_file(
                        side,
                        &entry,
                        matches!(action, MenuAction::OpenWith),
                        window,
                        cx,
                    );
                }
            }
            MenuAction::Copy => {
                for entry in &targets {
                    self.transfer(side, &entry.name, entry.is_dir, window, cx);
                }
            }
            MenuAction::Rename => {
                if let Some(entry) = first {
                    self.ask_rename(side, entry, window, cx);
                }
            }
            MenuAction::Chmod => {
                if let Some(entry) = first {
                    self.ask_chmod(entry, window, cx);
                }
            }
            MenuAction::Delete => self.confirm_delete(side, targets, window, cx),
            MenuAction::Refresh => self.refresh(side, window, cx),
            MenuAction::NewFolder => self.ask_mkdir(side, window, cx),
            MenuAction::ToggleHidden => self.pane(side).table.update(cx, |t, cx| {
                let table = t.delegate_mut();
                table.show_hidden = !table.show_hidden;
                table.apply_filter();
                t.refresh(cx);
            }),
            MenuAction::SelectAll => self.pane(side).table.update(cx, |t, cx| {
                t.delegate_mut().all_selected = true;
                t.clear_selection(cx);
                cx.notify();
            }),
            MenuAction::Close => self.disconnect(cx),
        }
    }

    /// Opens a file in its app; a remote one is downloaded to a temporary
    /// folder first. `choose` asks which app.
    fn open_file(
        &mut self,
        side: Side,
        entry: &Entry,
        choose: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self.child_path(side, &entry.name);
        match side {
            Side::Local => open_path(&PathBuf::from(path), choose, cx),
            Side::Remote => {
                let dir = std::env::temp_dir().join("hexa-sftp");
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    window.push_notification(Notification::error(e.to_string()), cx);
                    return;
                }
                let Some(queue) = self.queue.as_mut() else {
                    return;
                };
                let id = queue.download(path, false, &dir);
                self.open_after.push((id, dir.join(&entry.name), choose));
                self.poll(window, cx);
            }
        }
    }

    /// Opens the remote files whose downloads have finished.
    fn open_downloaded(&mut self, cx: &mut Context<Self>) {
        if self.open_after.is_empty() {
            return;
        }
        let items = self
            .queue
            .as_ref()
            .map(TransferQueue::items)
            .unwrap_or_default();
        let mut ready = Vec::new();
        self.open_after.retain(
            |(id, path, choose)| match items.iter().find(|i| i.id == *id) {
                Some(item) if item.state == TransferState::Done => {
                    ready.push((path.clone(), *choose));
                    false
                }
                Some(item) => !item.state.is_finished(),
                None => false,
            },
        );
        for (path, choose) in ready {
            open_path(&path, choose, cx);
        }
    }

    /// Termius's Close: drops the host and shows the picker again.
    pub fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.host = None;
        self.remote = None;
        self.queue = None;
        self.open_after.clear();
        self.remote_os.clear();
        self.picking = false;
        self.connecting = None;
        self.label = "SFTP".into();
        let pane = &mut self.remote_pane;
        pane.dir.clear();
        pane.back.clear();
        pane.forward.clear();
        pane.error = None;
        pane.table.update(cx, |t, cx| {
            let table = t.delegate_mut();
            table.all.clear();
            table.entries.clear();
            table.all_selected = false;
            cx.notify();
        });
        cx.notify();
    }

    /// A one-field dialog; `apply` gets the trimmed text when it is not empty.
    fn ask_text(
        &mut self,
        title: SharedString,
        initial: String,
        ok: &'static str,
        apply: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let this = cx.entity().downgrade();
        let apply = std::rc::Rc::new(apply);
        let submit = {
            let input = input.clone();
            std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                let text = input.read(cx).value().trim().to_string();
                if text.is_empty() {
                    return;
                }
                window.close_dialog(cx);
                // Runs after this dialog's handlers, outside any update.
                let apply = apply.clone();
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    _ = this.update(cx, |this, cx| apply(this, text, window, cx));
                });
            })
        };
        let enter = submit.clone();
        let subscription = std::rc::Rc::new(cx.subscribe_in(
            &input,
            window,
            move |_, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    enter(window, cx);
                }
            },
        ));
        let focus = input.read(cx).focus_handle(cx);
        window.open_dialog(cx, move |dialog, _, cx| {
            let submit = submit.clone();
            let _keep = subscription.clone();
            dialog
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .close_button(false)
                .child(Input::new(&input))
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("cancel")
                                .label(hexa_i18n::t("Cancel", "Batal"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("ok")
                                .primary()
                                .label(ok)
                                .on_click(move |_, window, cx| submit(window, cx)),
                        ),
                )
        });
        window.defer(cx, move |window, cx| focus.focus(window, cx));
    }

    fn ask_mkdir(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_text(
            hexa_i18n::t("New folder", "Folder baru").into(),
            String::new(),
            hexa_i18n::t("Create", "Buat"),
            move |this, name, window, cx| {
                let path = this.child_path(side, &name);
                match side {
                    Side::Local => {
                        if let Err(e) = std::fs::create_dir(&path) {
                            window.push_notification(
                                Notification::error(hexa_i18n::tf!(
                                    "Folder not created: {e}",
                                    "Folder tidak dibuat: {e}"
                                )),
                                cx,
                            );
                        }
                        this.refresh(Side::Local, window, cx);
                    }
                    Side::Remote => {
                        let Some(remote) = this.remote.clone() else {
                            return;
                        };
                        this.run_remote(async move { remote.mkdir(&path).await }, window, cx);
                    }
                }
            },
            window,
            cx,
        );
    }

    fn ask_rename(
        &mut self,
        side: Side,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.child_path(side, &entry.name);
        self.ask_text(
            hexa_i18n::tf!("Rename \"{}\"", "Ganti nama \"{}\"", entry.name).into(),
            entry.name.clone(),
            hexa_i18n::t("Save", "Simpan"),
            move |this, name, window, cx| {
                let to = this.child_path(side, &name);
                let from = from.clone();
                match side {
                    Side::Local => {
                        if let Err(e) = std::fs::rename(&from, &to) {
                            window.push_notification(
                                Notification::error(hexa_i18n::tf!(
                                    "Not renamed: {e}",
                                    "Tidak diganti nama: {e}"
                                )),
                                cx,
                            );
                        }
                        this.refresh(Side::Local, window, cx);
                    }
                    Side::Remote => {
                        let Some(remote) = this.remote.clone() else {
                            return;
                        };
                        this.run_remote(async move { remote.rename(&from, &to).await }, window, cx);
                    }
                }
            },
            window,
            cx,
        );
    }

    fn confirm_delete(
        &mut self,
        side: Side,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = entries.first() else { return };
        let targets: Vec<(String, bool)> = entries
            .iter()
            .map(|e| (self.child_path(side, &e.name), e.is_dir))
            .collect();
        let this = cx.entity().downgrade();
        let title: SharedString = if let [only] = entries.as_slice() {
            hexa_i18n::tf!("Delete \"{}\"?", "Hapus \"{}\"?", only.name).into()
        } else {
            hexa_i18n::tf!("Delete {} items?", "Hapus {} item?", entries.len()).into()
        };
        let folder = entries.len() == 1 && first.is_dir;
        let description: SharedString = match (side, folder) {
            (Side::Remote, true) => hexa_i18n::t("This folder and everything in it is deleted from the server. This cannot be undone.", "Folder ini dan semua isinya dihapus dari server. Ini tidak bisa dibatalkan.").into(),
            (Side::Remote, false) => hexa_i18n::t("Deleted from the server. This cannot be undone.", "Dihapus dari server. Ini tidak bisa dibatalkan.").into(),
            (Side::Local, true) => hexa_i18n::t("This folder and everything in it is deleted from this computer, not moved to the Recycle Bin. This cannot be undone.", "Folder ini dan semua isinya dihapus dari komputer ini, tidak dipindah ke Recycle Bin. Ini tidak bisa dibatalkan.").into(),
            (Side::Local, false) => hexa_i18n::t("Deleted from this computer, not moved to the Recycle Bin. This cannot be undone.", "Dihapus dari komputer ini, tidak dipindah ke Recycle Bin. Ini tidak bisa dibatalkan.").into(),
        };
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let this = this.clone();
            let targets = targets.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .description(description.clone())
                .confirm()
                .cancel_text(hexa_i18n::t("Cancel", "Batal"))
                .ok_text(hexa_i18n::t("Delete", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let targets = targets.clone();
                    _ = this.update(cx, |this, cx| match side {
                        Side::Local => {
                            for (path, is_dir) in &targets {
                                let gone = if *is_dir {
                                    std::fs::remove_dir_all(path)
                                } else {
                                    std::fs::remove_file(path)
                                };
                                if let Err(e) = gone {
                                    window.push_notification(
                                        Notification::error(hexa_i18n::tf!(
                                            "{path} not deleted: {e}",
                                            "{path} tidak dihapus: {e}"
                                        )),
                                        cx,
                                    );
                                }
                            }
                            this.refresh(Side::Local, window, cx);
                        }
                        Side::Remote => {
                            let Some(remote) = this.remote.clone() else {
                                return;
                            };
                            this.run_remote(
                                async move {
                                    for (path, is_dir) in targets {
                                        remote.remove(&path, is_dir).await?;
                                    }
                                    Ok(())
                                },
                                window,
                                cx,
                            );
                        }
                    });
                    true
                })
        });
    }

    fn ask_chmod(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.child_path(Side::Remote, &entry.name);
        let mode = std::rc::Rc::new(std::cell::Cell::new(entry.permissions.unwrap_or(0o644)));
        let this = cx.entity().downgrade();
        let title: SharedString =
            hexa_i18n::tf!("Permissions for \"{}\"", "Izin \"{}\"", entry.name).into();
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let grid = [
                hexa_i18n::t("Owner", "Pemilik"),
                hexa_i18n::t("Group", "Grup"),
                hexa_i18n::t("Others", "Lainnya"),
            ]
            .into_iter()
            .enumerate()
            .map(|(who, label)| {
                h_flex()
                    .gap_4()
                    .child(div().w_20().text_sm().text_color(muted).child(label))
                    .children(
                        [
                            hexa_i18n::t("Read", "Baca"),
                            hexa_i18n::t("Write", "Tulis"),
                            hexa_i18n::t("Execute", "Jalankan"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(what, name)| {
                            let bit = 1u32 << (8 - (who * 3 + what));
                            let mode = mode.clone();
                            Checkbox::new(("perm", who * 3 + what))
                                .label(name)
                                .checked(mode.get() & bit != 0)
                                .on_click(move |checked, _, _| {
                                    let current = mode.get();
                                    mode.set(if *checked {
                                        current | bit
                                    } else {
                                        current & !bit
                                    });
                                })
                        }),
                    )
            });
            let preview = format!("{} ({:03o})", format_mode(mode.get()), mode.get() & 0o777);
            let apply = {
                let mode = mode.clone();
                let path = path.clone();
                let this = this.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    window.close_dialog(cx);
                    let path = path.clone();
                    let mode = mode.get();
                    _ = this.update(cx, |this, cx| {
                        let Some(remote) = this.remote.clone() else {
                            return;
                        };
                        this.run_remote(async move { remote.chmod(&path, mode).await }, window, cx);
                    });
                }
            };
            dialog
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .close_button(false)
                .child(
                    v_flex().gap_3().children(grid).child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(preview),
                    ),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("cancel")
                                .label(hexa_i18n::t("Cancel", "Batal"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("ok")
                                .primary()
                                .label(hexa_i18n::t("Save", "Simpan"))
                                .on_click(apply),
                        ),
                )
        });
    }

    fn render_pane(&self, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.pane(side);
        let theme = cx.theme().clone();
        let id: &'static str = match side {
            Side::Local => "local",
            Side::Remote => "remote",
        };
        let title: SharedString = match side {
            Side::Local => hexa_i18n::t("Local", "Lokal").into(),
            Side::Remote => self.host.clone().unwrap_or_else(|| "Remote".into()),
        };
        let go_to = {
            let view = cx.entity().downgrade();
            move |dir: String| {
                let view = view.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let view = view.clone();
                    let dir = dir.clone();
                    window.defer(cx, move |window, cx| {
                        _ = view.update(cx, |this, cx| this.go(side, dir, window, cx));
                    });
                }
            }
        };
        let actions = Button::new((id, 10usize))
            .ghost()
            .small()
            .label(hexa_i18n::t("Actions", "Aksi"))
            .dropdown_caret(true)
            .dropdown_menu({
                let view = cx.entity().downgrade();
                move |menu, _, cx| {
                    let Some(panel) = view.upgrade() else {
                        return menu;
                    };
                    let state = panel.read(cx).menu_state(side, cx);
                    actions_menu(menu, view.clone(), state)
                }
            });
        let header =
            h_flex()
                .gap_2()
                .px_3()
                .pt_3()
                .pb_2()
                .items_center()
                .child(if side == Side::Remote && !self.remote_os.is_empty() {
                    hexa_theme::os::host_tile(&self.remote_os, rems(1.75), cx)
                } else {
                    div()
                        .size(rems(1.75))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme.radius)
                        .bg(theme.secondary_hover)
                        .text_color(theme.info)
                        .child(
                            Icon::new(match side {
                                Side::Local => IconName::Monitor,
                                Side::Remote => IconName::Server,
                            })
                            .small(),
                        )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    Button::new((id, 11usize))
                        .ghost()
                        .small()
                        .icon(IconName::Search)
                        .label(hexa_i18n::t("Filter", "Saring"))
                        .selected(pane.filtering)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_filter(side, window, cx)
                        })),
                )
                .child(actions);

        let parts = crumbs(side, &pane.dir);
        let last = parts.len().saturating_sub(1);
        let path_row = h_flex()
            .gap_1()
            .px_2()
            .pb_2()
            .items_center()
            .child(
                Button::new((id, 12usize))
                    .ghost()
                    .icon(IconName::ChevronLeft)
                    .tooltip(hexa_i18n::t("Back", "Kembali"))
                    .disabled(pane.back.is_empty())
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.go_back(side, window, cx)),
                    ),
            )
            .child(
                Button::new((id, 13usize))
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .tooltip(hexa_i18n::t("Forward", "Maju"))
                    .disabled(pane.forward.is_empty())
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.go_forward(side, window, cx)),
                    ),
            )
            .child(if pane.editing {
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&pane.path).small())
                    .into_any_element()
            } else {
                h_flex()
                    .id((id, 14usize))
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .items_center()
                    .overflow_x_hidden()
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        if e.click_count() == 2 {
                            this.edit_path(side, window, cx)
                        }
                    }))
                    .children(parts.into_iter().enumerate().map(|(ix, (name, path))| {
                        if ix == 0 && side == Side::Local && cfg!(windows) {
                            // The drive: a menu of the others, as Termius has.
                            let go_to = go_to.clone();
                            return Button::new((id, 15usize))
                                .ghost()
                                .small()
                                .icon(
                                    Icon::empty()
                                        .path(hexa_theme::os::FOLDER)
                                        .text_color(theme.info),
                                )
                                .label(name)
                                .dropdown_caret(true)
                                .when(ix == last, |b| b.selected(true))
                                .dropdown_menu(move |menu, _, _| {
                                    let menu = menu.item(
                                        PopupMenuItem::new(hexa_i18n::t("This PC", "PC ini"))
                                            .icon(Icon::new(IconName::Monitor))
                                            .on_click(go_to(String::new())),
                                    );
                                    local_drives().into_iter().fold(menu, |menu, drive| {
                                        menu.item(
                                            PopupMenuItem::new(
                                                drive.trim_end_matches('\\').to_string(),
                                            )
                                            .icon(Icon::new(IconName::HardDrive))
                                            .on_click(go_to(drive)),
                                        )
                                    })
                                })
                                .into_any_element();
                        }
                        let go = go_to(path);
                        h_flex()
                            .id(SharedString::from(format!("{id}-crumb-{ix}")))
                            .flex_shrink_0()
                            .gap_1()
                            .items_center()
                            .when(ix > 0, |this| {
                                this.child(
                                    Icon::new(IconName::ChevronRight)
                                        .small()
                                        .text_color(theme.foreground),
                                )
                            })
                            .child(
                                h_flex()
                                    .id(SharedString::from(format!("{id}-crumb-go-{ix}")))
                                    .gap_1()
                                    .px_1()
                                    .rounded(theme.radius)
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme.secondary_hover))
                                    .when(ix == last, |this| this.font_weight(FontWeight::SEMIBOLD))
                                    .on_click(go)
                                    .child(
                                        hexa_theme::os::folder(rems(1.125)).text_color(theme.info),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(name),
                                    ),
                            )
                            .into_any_element()
                    }))
                    .into_any_element()
            });

        let header = v_flex()
            .border_b_1()
            .border_color(theme.border)
            .child(header)
            .child(path_row)
            .when(pane.filtering, |this| {
                this.child(
                    div().px_3().pb_2().child(
                        Input::new(&pane.filter)
                            .small()
                            .prefix(Icon::new(IconName::Search).xsmall()),
                    ),
                )
            });

        let dropping = cx.has_active_drag()
            && match self.drag_from {
                Some(from) => from != side,
                // Files from the desktop upload to the server.
                None => side == Side::Remote && self.queue.is_some(),
            };
        let corner = |top: bool, left: bool| {
            div()
                .absolute()
                .size(rems(1.5))
                .border_color(theme.primary)
                .map(|d| {
                    if top {
                        d.top_0().border_t_2()
                    } else {
                        d.bottom_0().border_b_2()
                    }
                })
                .map(|d| {
                    if left {
                        d.left_0().border_l_2()
                    } else {
                        d.right_0().border_r_2()
                    }
                })
        };
        let drop_hint = div().absolute().inset_0().p_3().child(
            v_flex()
                .relative()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .rounded(theme.radius_lg)
                .bg(theme.primary.opacity(0.08))
                .child(corner(true, true))
                .child(corner(true, false))
                .child(corner(false, true))
                .child(corner(false, false))
                .child(
                    div()
                        .size(rems(3.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .child(Icon::new(IconName::ArrowDown)),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(hexa_i18n::t("Drop files here", "Lepas file di sini")),
                ),
        );
        v_flex()
            .id(id)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .when_some(pane.error.clone(), |this, error| {
                this.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(
                div().flex_1().min_h_0().child(
                    DataTable::new(&pane.table)
                        .with_size(Size::Size(px(44.)))
                        .bordered(false),
                ),
            )
            .when(dropping, |this| this.child(drop_hint))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedEntry, window, cx| {
                    this.drag_from = None;
                    if dragged.from != side {
                        let dragged = dragged.clone();
                        this.transfer(dragged.from, &dragged.name, dragged.is_dir, window, cx);
                    }
                    cx.notify();
                }),
            )
            .when(side == Side::Remote, |this| {
                this.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                    this.drag_from = None;
                    this.upload_paths(paths, window, cx)
                }))
            })
            .into_any_element()
    }

    /// The remote side before a host is picked: saved hosts and their
    /// groups, like Termius's Select Host.
    fn render_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let query = self.search.read(cx).value().trim().to_lowercase();
        let group = self.picker_group.clone();
        let can_go_back = group.is_some() || (self.picking && self.host.is_some());
        let row = |id: SharedString,
                   icon: IconName,
                   tile: Hsla,
                   os: &str,
                   name: String,
                   detail: String,
                   cx: &App| {
            h_flex()
                .id(id)
                .gap_3()
                .px_3()
                .py_2()
                .rounded(theme.radius_lg)
                .cursor_pointer()
                .hover(|s| s.bg(theme.secondary_hover))
                .child(if os.is_empty() {
                    div()
                        .size(rems(2.5))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme.radius_lg)
                        .bg(tile)
                        .text_color(theme.primary_foreground)
                        .child(Icon::new(icon))
                } else {
                    hexa_theme::os::host_tile(os, rems(2.5), cx)
                })
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(detail),
                        ),
                )
        };
        let mut groups: Vec<(String, usize)> = Vec::new();
        if group.is_none() && query.is_empty() {
            for host in &self.hosts {
                if let Some(name) = &host.group {
                    match groups.iter_mut().find(|(g, _)| g == name) {
                        Some((_, n)) => *n += 1,
                        None => groups.push((name.clone(), 1)),
                    }
                }
            }
            groups.sort_by_key(|(name, _)| name.to_lowercase());
        }
        let hosts: Vec<PickerHost> = self
            .hosts
            .iter()
            .filter(|h| {
                if !query.is_empty() {
                    h.label.to_lowercase().contains(&query)
                        || h.detail.to_lowercase().contains(&query)
                } else {
                    group.is_none() || h.group == group
                }
            })
            .cloned()
            .collect();
        let section = |title: &'static str| {
            div()
                .px_3()
                .pt_4()
                .pb_2()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                v_flex()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_2()
                            .px_3()
                            .pt_3()
                            .pb_2()
                            .items_center()
                            .when(can_go_back, |this| {
                                this.child(
                                    Button::new("picker-back")
                                        .ghost()
                                        .small()
                                        .icon(IconName::ArrowLeft)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.picker_group.take().is_none() {
                                                this.picking = false;
                                            }
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                v_flex()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(hexa_i18n::t("Select Host", "Pilih Host")),
                                    )
                                    .child(
                                        div().text_xs().text_color(theme.muted_foreground).child(
                                            group.clone().unwrap_or_else(|| "Vaults".into()),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        div().px_3().pb_2().child(
                            Input::new(&self.search)
                                .small()
                                .prefix(Icon::new(IconName::Search).xsmall()),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .id("picker-list")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pb_3()
                    .overflow_y_scroll()
                    .when(!groups.is_empty(), |this| {
                        this.child(section(hexa_i18n::t("Groups", "Grup")))
                            .children(groups.into_iter().map(|(name, count)| {
                                let open = name.clone();
                                row(
                                    SharedString::from(format!("picker-group-{name}")),
                                    IconName::LayoutGrid,
                                    theme.info,
                                    "",
                                    name,
                                    if count == 1 {
                                        "1 Host".into()
                                    } else {
                                        format!("{count} Hosts")
                                    },
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.picker_group = Some(open.clone());
                                        cx.notify();
                                    },
                                ))
                            }))
                    })
                    .child(section(hexa_i18n::t("Hosts", "Host")))
                    .when(hosts.is_empty(), |this| {
                        this.child(
                            div()
                                .px_3()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(hexa_i18n::t("No hosts here.", "Tidak ada host di sini.")),
                        )
                    })
                    .children(hosts.into_iter().map(|host| {
                        let id = host.id;
                        row(
                            SharedString::from(format!("picker-host-{id}")),
                            IconName::Server,
                            theme.primary,
                            &host.os,
                            host.label,
                            host.detail,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ConnectHost(id))))
                    })),
            )
            .into_any_element()
    }

    fn render_queue(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let items = self.queue.as_ref()?.items();
        if items.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let rows = items.into_iter().map(|item| {
            let id = item.id;
            let (status, color) = match &item.state {
                TransferState::Queued => (
                    hexa_i18n::t("Waiting", "Menunggu").to_string(),
                    theme.muted_foreground,
                ),
                TransferState::Running => (
                    format!("{} / {}", format_size(item.done), format_size(item.total)),
                    theme.muted_foreground,
                ),
                TransferState::Paused => {
                    (hexa_i18n::t("Paused", "Dijeda").to_string(), theme.warning)
                }
                TransferState::Done => (hexa_i18n::t("Done", "Selesai").to_string(), theme.success),
                TransferState::Failed(e) => {
                    (hexa_i18n::tf!("Failed: {e}", "Gagal: {e}"), theme.danger)
                }
                TransferState::Cancelled => (
                    hexa_i18n::t("Cancelled", "Dibatalkan").to_string(),
                    theme.muted_foreground,
                ),
            };
            let can_pause = matches!(item.state, TransferState::Queued | TransferState::Running);
            let can_resume = matches!(
                item.state,
                TransferState::Paused | TransferState::Failed(_) | TransferState::Cancelled
            );
            h_flex()
                .gap_3()
                .px_3()
                .py_1()
                .child(
                    Icon::new(match item.direction {
                        Direction::Upload => IconName::ArrowUp,
                        Direction::Download => IconName::ArrowDown,
                    })
                    .small()
                    .text_color(theme.muted_foreground),
                )
                .child(div().w_48().text_sm().truncate().child(item.name.clone()))
                .child(
                    div().flex_1().child(
                        Progress::new(("progress", id as usize))
                            .value(item.fraction() * 100.0)
                            .accessibility_label(format!("Transfer {}", item.name)),
                    ),
                )
                .child(
                    div()
                        .w_48()
                        .text_xs()
                        .text_color(color)
                        .truncate()
                        .child(status),
                )
                .when(can_pause, |this| {
                    this.child(
                        Button::new(("pause", id as usize))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Pause)
                            .tooltip(hexa_i18n::t("Pause", "Jeda"))
                            .accessibility_label(hexa_i18n::t("Pause", "Jeda"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(q) = &this.queue {
                                    q.pause(id);
                                }
                                cx.notify();
                            })),
                    )
                })
                .when(can_resume, |this| {
                    this.child(
                        Button::new(("resume", id as usize))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Play)
                            .tooltip(hexa_i18n::t("Resume", "Lanjutkan"))
                            .accessibility_label(hexa_i18n::t("Resume", "Lanjutkan"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(q) = &this.queue {
                                    q.resume(id);
                                }
                                this.poll(window, cx);
                            })),
                    )
                })
                .when(!item.state.is_finished(), |this| {
                    this.child(
                        Button::new(("cancel", id as usize))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip(hexa_i18n::t("Cancel", "Batalkan"))
                            .accessibility_label(hexa_i18n::t("Cancel", "Batalkan"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(q) = &this.queue {
                                    q.cancel(id);
                                }
                                this.poll(window, cx);
                            })),
                    )
                })
        });
        Some(
            v_flex()
                .id("transfers")
                .max_h(rems(12.))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .px_3()
                        .py_1()
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted_foreground)
                                .child("Transfer"),
                        )
                        .child(
                            Button::new("clear-finished")
                                .xsmall()
                                .ghost()
                                .label(hexa_i18n::t("Clear finished", "Bersihkan yang selesai"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(q) = &mut this.queue {
                                        q.clear_finished();
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}

impl EventEmitter<PanelEvent> for SftpPanel {}
impl EventEmitter<PickHost> for SftpPanel {}
impl EventEmitter<ConnectHost> for SftpPanel {}
impl EventEmitter<ExtraPicked> for SftpPanel {}

impl Focusable for SftpPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for SftpPanel {
    fn panel_name(&self) -> &'static str {
        "SftpPanel"
    }
}

impl Panel for SftpPanel {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.label.clone())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.label.clone()
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for SftpPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        // Two panes side by side; Name gets what the fixed columns leave.
        let half = f32::from(window.viewport_size().width) / 2.;
        let fixed = FileTable::DATE_WIDTH + FileTable::SIZE_WIDTH + FileTable::KIND_WIDTH + 16.;
        let name_width = (half - fixed).max(200.).floor();
        for table in [self.local.table.clone(), self.remote_pane.table.clone()] {
            if (table.read(cx).delegate().name_width - name_width).abs() >= 1. {
                table.update(cx, |t, cx| {
                    t.delegate_mut().name_width = name_width;
                    t.refresh(cx);
                });
            }
        }
        v_flex()
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus_handle.contains_focused(window, cx) {
                        this.focus_handle.focus(window, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag_from.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .size_full()
            .bg(theme.background)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_pane(Side::Local, cx))
                    .child(div().w_px().h_full().bg(theme.border))
                    .child(match (&self.connecting, &self.host) {
                        (Some(page), _) => div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(page.clone())
                            .into_any_element(),
                        (None, Some(_)) if !self.picking => self.render_pane(Side::Remote, cx),
                        _ => self.render_picker(cx),
                    }),
            )
            .children(self.render_queue(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{format_mode, format_size};

    #[test]
    fn formats_sizes_and_modes() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_mode(0o755), "rwxr-xr-x");
        assert_eq!(format_mode(0o640), "rw-r-----");
    }
}
