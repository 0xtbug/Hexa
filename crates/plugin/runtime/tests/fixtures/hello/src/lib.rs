//! Test fixture: one palette command that notifies and counts its runs.
//! `hello.fill-<key>` stores 600 000 bytes under `<key>`, to hit the cap.

use hexa_plugin_sdk::commands::{self, Command};
use hexa_plugin_sdk::{Level, Plugin, export_plugin, host, kv, storage};

struct Hello;

impl Plugin for Hello {
    fn init() -> Result<(), String> {
        commands::register(&Command {
            id: "hello.greet".into(),
            title: "Say hello".into(),
            keywords: vec!["greet".into()],
            shortcut: None,
        })
    }

    fn run_command(id: String) -> Result<(), String> {
        if let Some(key) = id.strip_prefix("hello.fill-") {
            return storage::set(key, &vec![7u8; 600_000]);
        }
        if id != "hello.greet" {
            return Err(format!("unknown command {id}"));
        }
        host::notify(Level::Info, "hello");
        let count = kv::get_str("count")
            .and_then(|c| c.parse::<u32>().ok())
            .unwrap_or(0);
        kv::set_str("count", &(count + 1).to_string())
    }
}

export_plugin!(Hello);
