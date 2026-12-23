use hexa_plugin_sdk::sessions::{self, Kind, Session};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

impl Plugin for MyPlugin {
    // The tab in front changed. In init, ask sessions::active().
    fn on_session_activated(session: Option<Session>) {
        if let Some(s) = session.filter(|s| s.kind == Kind::Ssh && s.connected) {
            host::log(Level::Info, &format!("now on {}", s.label));
        }
    }

    fn on_session_open_done(_request: u32, result: Result<u64, String>) {
        if let Err(why) = result {
            host::notify(Level::Error, &why);
        }
    }
}

/// `host` is an id from `hosts::list` or a menu pick.
fn connect(host: u64) -> Result<(), String> {
    sessions::open(host).map(drop)
}
