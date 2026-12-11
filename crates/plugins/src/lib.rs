//! The plugin host: WebAssembly components that extend Hexa through the
//! `hexa:plugin` WIT interfaces, each limited to the permissions the user
//! approved. See `docs/plugins.md`.

mod manifest;
mod permission;

pub use manifest::{API_VERSION, Manifest};
pub use permission::{Permission, new_permissions};
