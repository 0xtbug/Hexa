use hexa_plugin_sdk::hosts::{self, Entry, HostChange, SavedHost};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// Needs `hosts.write`: the group "My cloud" holds exactly these after it.
fn sync() -> Result<(), String> {
    let web = Entry {
        key: "vm-1".into(),
        label: "web-1".into(),
        address: "10.0.0.5".into(),
        port: 22,
        username: Some("deploy".into()),
        tags: vec!["cloud".into()],
    };
    hosts::sync("My cloud", None, &[web]).map(drop)
}

/// Needs `hosts.edit`: the user sees the change and says yes or no.
fn move_to_group(id: u64, group: &str) -> Result<(), String> {
    let change = HostChange {
        group: Some(group.into()),
        label: None,
        address: None,
        port: None,
        username: None,
        tags: None,
    };
    hosts::update(id, &change).map(drop)
}

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        // Needs `hosts.read`.
        hosts::list().map(drop)
    }

    fn on_hosts_listed(_request: u32, result: Result<Vec<SavedHost>, String>) {
        match result {
            Ok(list) => host::log(Level::Info, &format!("{} hosts", list.len())),
            Err(why) => host::log(Level::Warning, &why),
        }
    }
}
