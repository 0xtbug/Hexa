//! The plugin host: WebAssembly components that extend Hexa through the
//! `hexa:plugin` WIT interfaces, each limited to the permissions the user
//! approved. See `docs/plugins.md`.

mod catalog;
mod cert;
mod decor;
mod decor_view;
mod dev;
mod exec;
mod host;
mod http;
mod inspector;
mod registry;
mod sftp;
mod terminal;
mod ui_state;
mod view;
mod worker;

pub use catalog::{
    CATALOG_MAX_AGE, Catalog, CatalogDone, CatalogStatus, Downloader, curl_download,
};
pub use cert::{Probe, probe_from_certs};
pub use decor::{DecorState, MAX_PARTICLES, MAX_SPRITES, SpriteView};
pub use decor_view::DecorLayer;
pub use dev::{DEV_FOLDERS_KEY, DevWatcher, dev_wasm};
pub use exec::{
    Answered, Approval, Capability, GateDecision, GrantKey, HostGate, HostOp, MAX_RUNNING,
    Pending as ExecPending, run as run_exec,
};
pub use host::{CommandBook, ForwardReport, PluginCommand, PluginHost, PluginHostEvent};
pub use http::{Fetcher, Prober, curl_args, curl_fetch, curl_probe, parse_response};
pub use registry::{Installed, Pending, Registry};
pub use sftp::run as run_sftp;
pub use terminal::{OutputBuffer, OutputTap, Watchers, strip_escapes};
pub use ui_state::UiState;
pub use view::PluginsView;
pub use worker::{Request, Stats, Status, Worker};

// The sandbox lives in its own crate so the authors' test harness can run
// it without GPUI; it is re-exported so the app keeps one import path.
pub use hexa_plugin_runtime::*;
