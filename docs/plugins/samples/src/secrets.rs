use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::secrets::{self, Credential};

struct MyPlugin;

fn log_in(host: u64) -> Result<(), String> {
    // The user reads the reason in the dialog.
    secrets::request_password(host, "To sign in to the web console").map(drop)
}

impl Plugin for MyPlugin {
    fn on_credential(_request: u32, result: Result<Credential, String>) {
        if let Ok(login) = result {
            // Use it here. Don't store or log it.
            sign_in(&login.username, &login.password);
        }
    }
}

fn sign_in(_username: &str, _password: &str) {}
