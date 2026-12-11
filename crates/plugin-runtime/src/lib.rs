//! The plugin sandbox with no UI: the manifest, permissions, and the
//! wasmtime runtime that runs a plugin within its time and memory limits.
//! Hexa's host and the authors' test harness both run this code.

mod log;
mod manifest;
mod permission;

#[cfg(feature = "engine")]
mod cache;
#[cfg(feature = "engine")]
mod runtime;

#[cfg(feature = "engine")]
pub use cache::sha256_hex;
pub use log::append_line;
pub use manifest::{API_VERSION, Manifest};
pub use permission::{Permission, new_permissions};
#[cfg(feature = "engine")]
pub use runtime::{
    COMMAND_BUDGET, CallError, CommandSpec, DecorChange, Effect, Engine, HostCtx, INIT_BUDGET,
    Instance, KV_LIMIT, Level, MEMORY_LIMIT, Particles, Sprite, TICK_BUDGET, WorldState,
    load_component,
};
