//! My Plugin: one command in the Hexa command palette.

use hexa_plugin_sdk::commands::{self, Command};
use hexa_plugin_sdk::{Level, Plugin, export_plugin, host};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        commands::register(&Command {
            id: "hello".into(),
            title: "Hello from my plugin".into(),
            keywords: Vec::new(),
        })
    }

    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "hello" => {
                host::notify(Level::Success, "It works.");
                Ok(())
            }
            _ => Err(format!("unknown command {id}")),
        }
    }
}

export_plugin!(MyPlugin);
