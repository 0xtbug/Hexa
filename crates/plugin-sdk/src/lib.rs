//! The Rust SDK for Hexa plugins. Implement [`Plugin`] for a type and pass
//! it to [`export_plugin!`]; the host APIs are in [`host`], [`commands`],
//! [`storage`] and [`decorations`]. Build with
//! `cargo build --release --target wasm32-wasip2`.

#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../plugin-runtime/wit/v0.1",
        world: "plugin",
        pub_export_macro: true,
        export_macro_name: "__hexa_export_bindings",
        default_bindings_module: "hexa_plugin_sdk::bindings",
    });
}

pub use bindings::WorldState;
pub use bindings::hexa::plugin::{commands, decorations, host, storage, types};
pub use types::Level;

/// A plugin's entry points. Every method has a default, so a plugin only
/// writes the ones it needs.
pub trait Plugin {
    /// Runs once after Hexa loads the plugin: register commands here.
    fn init() -> Result<(), String> {
        Ok(())
    }

    /// One of this plugin's commands was picked in the palette.
    fn run_command(id: String) -> Result<(), String> {
        Err(format!("unknown command {id}"))
    }

    /// About 10 times a second, only while the plugin has decorations.
    fn tick(state: WorldState) {
        let _ = state;
    }
}

/// Text helpers over [`storage`], which stores bytes.
pub mod kv {
    use crate::storage;

    /// The value as text, or `None` when missing, not UTF-8, or the vault
    /// is locked.
    pub fn get_str(key: &str) -> Option<String> {
        storage::get(key).and_then(|bytes| String::from_utf8(bytes).ok())
    }

    pub fn set_str(key: &str, value: &str) -> Result<(), String> {
        storage::set(key, value.as_bytes())
    }
}

/// Exports `$ty`, which implements [`Plugin`], as the plugin's entry points.
#[macro_export]
macro_rules! export_plugin {
    ($ty:ty) => {
        struct __HexaPluginExport;

        impl $crate::bindings::Guest for __HexaPluginExport {
            fn init() -> Result<(), String> {
                <$ty as $crate::Plugin>::init()
            }

            fn run_command(id: String) -> Result<(), String> {
                <$ty as $crate::Plugin>::run_command(id)
            }

            fn tick(state: $crate::WorldState) {
                <$ty as $crate::Plugin>::tick(state)
            }
        }

        $crate::bindings::__hexa_export_bindings!(__HexaPluginExport with_types_in $crate::bindings);
    };
}
