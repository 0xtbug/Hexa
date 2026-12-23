use hexa_plugin_sdk::{Level, host};

fn saved(name: &str) {
    // For the author, in the plugin's log file.
    host::log(Level::Info, &format!("saved {name}"));
    // For the user, in Hexa's window.
    host::notify(Level::Success, "Saved.");
}
