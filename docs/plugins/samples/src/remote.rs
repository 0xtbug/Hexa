use hexa_plugin_sdk::remote::{self, Output};
use hexa_plugin_sdk::{Level, Plugin, host, sessions};

struct MyPlugin;

/// Hexa asks the user the first time on each server.
fn ask_disk() -> Result<(), String> {
    let session = sessions::active().ok_or("Open a server first.")?;
    remote::exec(session.id, "df -h /", 5_000).map(drop)
}

impl Plugin for MyPlugin {
    fn on_exec_done(_request: u32, result: Result<Output, String>) {
        match result {
            Ok(out) if out.exit_code == Some(0) => {
                host::log(Level::Info, &String::from_utf8_lossy(&out.stdout));
            }
            Ok(out) => host::log(Level::Error, &String::from_utf8_lossy(&out.stderr)),
            // Such as "denied by the user" or a closed session.
            Err(why) => host::log(Level::Error, &why),
        }
    }
}
