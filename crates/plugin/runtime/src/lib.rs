//! The plugin sandbox with no UI: the manifest, permissions, and the
//! wasmtime runtime that runs a plugin within its time and memory limits.
//! Hexa's host and the authors' test harness both run this code.

mod appearance;
mod author;
mod catalog;
#[cfg(feature = "engine")]
mod files;
mod forwards;
#[cfg(feature = "engine")]
mod highlight;
mod host_edit;
mod log;
mod look;
mod manifest;
mod net;
mod page;
mod pages;
mod permission;
mod programs;
mod prompt;
mod sessions;
mod sftp;
mod shortcut;
mod snippets;
mod terminals;
mod theme;
#[cfg(feature = "engine")]
mod timers;
mod trace;
mod ui;

#[cfg(feature = "engine")]
mod cache;
#[cfg(feature = "engine")]
mod local;
#[cfg(feature = "engine")]
mod runtime;

pub use appearance::{Backdrop, MIN_OPACITY, plugin_opacity};
pub use author::{SIGNATURE_FILE, folder_files, key_fingerprint, sign_package, verify_package};
pub use catalog::{
    CATALOG_KEY, CATALOG_URL, CatalogEntry, CatalogPage, INDEX_ENTRIES_MAX, INDEX_MAX, Index,
    PACKAGE_MAX, newer, public_key, sha256_hex, sign_index, verify_index,
};
#[cfg(feature = "engine")]
pub use files::{FILE_MAX, FOLDER_MAX};
pub use forwards::{ForwardInfo, ForwardKind, ForwardState, NewForward};
#[cfg(feature = "engine")]
pub use highlight::{HIGHLIGHTS_MAX, Highlight, HighlightColor, PATTERN_MAX, highlight_regex};
pub use host_edit::{HostChange, HostEdit};
#[cfg(feature = "engine")]
pub use local::{Disk, LocalSource, LocalStats, SystemSource};
pub use log::append_line;
pub use look::{
    ICON_MAX, ICONS_MAX, Look, MIN_CONTRAST, UiColors, check_icons, check_look, contrast,
    valid_icon_name,
};
pub use manifest::{ApiVersion, Manifest, SUPPORTED_APIS};
pub use net::{
    HTTP_BODY_MAX, HTTP_IN_FLIGHT, HTTP_METHODS, HTTP_TIMEOUT_SECS, NetworkRules, SOCKET_DATA_MAX,
    SOCKETS_MAX, SocketKind, SocketTarget, Target, allowed_socket, allowed_url,
};
pub use page::{
    Category, PAGE_CHANGELOG, PAGE_MAX, PAGE_README, PAGE_SCREENSHOTS, PAGE_TEXT_MAX,
    SCREENSHOTS_MAX, valid_page_file,
};
pub use pages::{NEW_PAGES_MAX, NewPage, Page, PageChange, PageChanges, check_pages};
pub use permission::{Permission, Risk, new_permissions};
pub use programs::{
    PROGRAM_INPUT_MAX, PROGRAM_OUTPUT_MAX, PROGRAM_TIMEOUT_MAX_MS, PROGRAMS_MAX, ProgramCommand,
    check_program, find_program, valid_program_name,
};
pub use prompt::password_prompt;
#[cfg(feature = "engine")]
pub use runtime::{
    CLIPBOARD_MAX, MESSAGE_MAX, MenuPick, SocketData, host_edited_event, menu_picked_event,
    message_event, session_close_done_event, session_open_done_event, socket_closed_event,
    socket_data_event, socket_opened_event,
};
#[cfg(feature = "engine")]
pub use runtime::{
    COMMAND_BUDGET, CallError, CommandSpec, DecorChange, Effect, Engine, Event, HostCtx, HostEntry,
    INIT_BUDGET, Instance, KV_LIMIT, Level, MAX_SYNC_ENTRIES, MEMORY_LIMIT, Particles, Sprite,
    SyncSummary, TICK_BUDGET, WorldState, exec_done_event, load_component, password_sent_event,
    session_activated_event, session_opened_event, synced_event, terminal_output_event,
    watch_done_event,
};
#[cfg(feature = "engine")]
pub use runtime::{
    Fetch, FetchResponse, SavedHostInfo, ThemeColors, credential_event, file_picked_event,
    file_saved_event, forward_created_event, forward_done_event, forwards_listed_event,
    hosts_listed_event, http_done_event, input_sent_event, session_failed_event, sftp_event,
    snippet_removed_event, snippet_saved_event, snippets_listed_event, theme_changed_event,
};
#[cfg(feature = "engine")]
pub use runtime::{
    OutputStream, clipboard_read_event, intercept_done_event, line_changed_event,
    line_entered_event, program_done_event, program_exited_event, program_output_event,
    terminal_input_event, terminal_opened_event,
};
pub use sessions::{RemoteOutput, SessionInfo, SessionKind};
pub use sftp::{SFTP_IN_FLIGHT, SFTP_LIST_MAX, SftpEntry, SftpKind, SftpOp, SftpReply};
pub use shortcut::plugin_shortcut;
pub use snippets::{SNIPPET_BODY_MAX, SNIPPETS_MAX, SnippetDraft, SnippetInfo};
pub use terminals::{
    Line, LineAnswer, TERMINAL_WRITE_MAX, TERMINALS_MAX, TerminalSource, check_line,
    check_terminal_title,
};
pub use theme::{SCHEMES_PER_FILE, ThemeScheme, parse_schemes};
#[cfg(feature = "engine")]
pub use timers::{MIN_INTERVAL, Timers};
pub use trace::{TRACE_LEN, Trace, TraceEntry, TraceKind, short};
pub use ui::{
    ButtonStyle, CHART_POINTS_MAX, CHOICES_MAX, Choice, FilePick, GROUP_DEPTH_MAX, Group,
    IMAGE_MAX, IMAGE_SIDE_MAX, IMAGE_TYPES, Image, Layout, MARKDOWN_MAX, MENU_ITEMS_MAX,
    MENU_LABEL_MAX, MenuItem, MenuPlace, PANEL_UPDATES_PER_SEC, PANEL_WIDGETS_MAX, PANELS_MAX,
    Panel, ROWS_MAX, Row, STATUS_SLOTS, STATUS_TEXT_MAX, StatusItem, TABLE_COLUMNS_MAX,
    TABLE_ROWS_MAX, TABS_MAX, TOOLBAR_ITEMS_MAX, TableRow, TextSize, Widget, WidgetColor,
    WidgetPart, check_image, check_menu, clip_panel, clip_status, nest, valid_panel_id, walk,
};

/// The largest file `sftp` reads or writes, the same as a private one.
pub const REMOTE_FILE_MAX: usize = 8 * 1024 * 1024;

/// The most a `.hexa-plugin` file may unpack to, so a small file can't
/// fill the disk.
pub const PLUGIN_SIZE_LIMIT: u64 = 64 * 1024 * 1024;
