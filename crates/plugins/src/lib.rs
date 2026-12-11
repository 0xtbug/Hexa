//! The plugin host: WebAssembly components that extend Hexa through the
//! `hexa:plugin` WIT interfaces, each limited to the permissions the user
//! approved. See `docs/plugins.md`.

mod cache;
mod decor;
mod decor_view;
mod host;
mod log;
mod manifest;
mod permission;
mod registry;
mod runtime;
mod view;
mod worker;

pub use decor::{DecorState, MAX_PARTICLES, MAX_SPRITES, SpriteView};
pub use decor_view::DecorLayer;
pub use host::{CommandBook, PluginCommand, PluginHost, PluginHostEvent};
pub use manifest::{API_VERSION, Manifest};
pub use permission::{Permission, new_permissions};
pub use registry::{Installed, Pending, Registry};
pub use runtime::{
    COMMAND_BUDGET, CallError, CommandSpec, DecorChange, Effect, Engine, HostCtx, INIT_BUDGET,
    Instance, KV_LIMIT, Level, MEMORY_LIMIT, Particles, Sprite, TICK_BUDGET, WorldState,
    load_component,
};
pub use view::PluginsView;
pub use worker::{Request, Stats, Status, Worker};
