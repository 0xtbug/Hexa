use hexa_plugin_sdk::snippets::{self, Snippet};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// Hexa asks for `{{service}}` when the user runs it.
fn add() -> Result<(), String> {
    let body = "sudo systemctl restart {{service}}";
    snippets::save(None, "Restart a service", body, &["systemd".into()]).map(drop)
}

impl Plugin for MyPlugin {
    fn on_snippets_listed(_request: u32, result: Result<Vec<Snippet>, String>) {
        for snippet in result.unwrap_or_default().iter().filter(|s| s.mine) {
            host::log(Level::Info, &snippet.name);
        }
    }
}
