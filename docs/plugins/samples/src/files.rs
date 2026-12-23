use hexa_plugin_sdk::files::{self, Picked};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// In the plugin's own folder.
fn remember(report: &str) -> Result<(), String> {
    files::write("reports/last.txt", report.as_bytes())
}

/// Anywhere else, the user picks the file.
fn export(report: &str) -> Result<(), String> {
    files::pick_save("report.txt", report.as_bytes()).map(drop)
}

fn import() -> Result<(), String> {
    files::pick_open("Pick a report").map(drop)
}

impl Plugin for MyPlugin {
    fn on_file_picked(_request: u32, result: Result<Picked, String>) {
        // An error means the user cancelled.
        if let Ok(file) = result {
            host::log(Level::Info, &format!("read {}", file.name));
        }
    }
}
