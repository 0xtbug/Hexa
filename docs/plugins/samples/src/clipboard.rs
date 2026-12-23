use hexa_plugin_sdk::{Level, Plugin, clipboard, host};

struct MyPlugin;

/// Needs `clipboard.write`.
fn copy_address(address: &str) -> Result<(), String> {
    clipboard::write(address)
}

/// Needs `clipboard.read`.
fn look() -> Result<(), String> {
    clipboard::read().map(drop)
}

impl Plugin for MyPlugin {
    fn on_clipboard_read(_request: u32, result: Result<String, String>) {
        if let Ok(text) = result {
            host::log(Level::Info, &format!("{} characters", text.chars().count()));
        }
    }
}
