//! Hello Command: adds "Say hello" to the command palette. Each run shows
//! a notification and counts the runs in the plugin's storage, which Hexa
//! keeps encrypted with the vault.

use hexa_plugin_sdk::commands::{self, Command};
use hexa_plugin_sdk::{Level, Plugin, export_plugin, host, kv};

struct Hello;

impl Plugin for Hello {
    fn init() -> Result<(), String> {
        commands::register(&Command {
            id: "say-hello".into(),
            title: "Say hello".into(),
            keywords: vec!["greet".into(), "halo".into()],
        })
    }

    fn run_command(id: String) -> Result<(), String> {
        if id != "say-hello" {
            return Err(format!("unknown command {id}"));
        }
        let count = kv::get_str("count")
            .and_then(|c| c.parse::<u32>().ok())
            .unwrap_or(0)
            + 1;
        kv::set_str("count", &count.to_string())?;
        host::notify(Level::Info, &format!("Hello! This ran {count} times."));
        Ok(())
    }
}

export_plugin!(Hello);
