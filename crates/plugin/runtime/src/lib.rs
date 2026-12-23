//! The plugin sandbox with no UI: the manifest, permissions, and the
//! wasmtime runtime that runs a plugin within its time and memory limits.
//! Hexa's host and the authors' test harness both run this code.

mod appearance;
mod author;
mod catalog;
#[cfg(feature = "engine")]
mod files;
mod forwards;
mod log;
mod manifest;
mod net;
mod permission;
mod prompt;
mod sessions;
mod sftp;
mod shortcut;
mod snippets;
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
    CATALOG_KEY, CATALOG_URL, CatalogEntry, INDEX_ENTRIES_MAX, INDEX_MAX, Index, PACKAGE_MAX,
    newer, public_key, sha256_hex, sign_index, verify_index,
};
#[cfg(feature = "engine")]
pub use files::{FILE_MAX, FOLDER_MAX};
pub use forwards::{ForwardInfo, ForwardKind, ForwardState, NewForward};
#[cfg(feature = "engine")]
pub use local::{Disk, LocalSource, LocalStats, SystemSource};
pub use log::append_line;
pub use manifest::{ApiVersion, Manifest, SUPPORTED_APIS};
pub use net::{
    HTTP_BODY_MAX, HTTP_IN_FLIGHT, HTTP_METHODS, HTTP_TIMEOUT_SECS, NetworkRules, Target,
    allowed_url,
};
pub use permission::{Permission, Risk, new_permissions};
pub use prompt::password_prompt;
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
pub use sessions::{RemoteOutput, SessionInfo, SessionKind};
pub use sftp::{SFTP_IN_FLIGHT, SFTP_LIST_MAX, SftpEntry, SftpKind, SftpOp, SftpReply};
pub use shortcut::plugin_shortcut;
pub use snippets::{SNIPPET_BODY_MAX, SNIPPETS_MAX, SnippetDraft, SnippetInfo};
pub use theme::{SCHEMES_PER_FILE, ThemeScheme, parse_schemes};
#[cfg(feature = "engine")]
pub use timers::{MIN_INTERVAL, Timers};
pub use trace::{TRACE_LEN, Trace, TraceEntry, TraceKind, short};
pub use ui::{
    CHART_POINTS_MAX, IMAGE_MAX, IMAGE_SIDE_MAX, IMAGE_TYPES, Image, PANEL_UPDATES_PER_SEC,
    PANEL_WIDGETS_MAX, PANELS_MAX, Panel, ROWS_MAX, Row, STATUS_SLOTS, STATUS_TEXT_MAX, StatusItem,
    Widget, check_image, clip_panel, clip_status, valid_panel_id,
};

/// The largest file `sftp` reads or writes, the same as a private one.
pub const REMOTE_FILE_MAX: usize = 8 * 1024 * 1024;

/// The most a `.hexa-plugin` file may unpack to, so a small file can't
/// fill the disk.
pub const PLUGIN_SIZE_LIMIT: u64 = 64 * 1024 * 1024;
