use hexa_plugin_sdk::{Level, Plugin, host, sftp};

struct MyPlugin;

fn read_config(session: u64) -> Result<(), String> {
    sftp::read(session, ".ssh/config").map(drop)
}

fn write_note(session: u64) -> Result<(), String> {
    sftp::write(session, "note.txt", b"hello\n").map(drop)
}

impl Plugin for MyPlugin {
    fn on_sftp_read(_request: u32, result: Result<Vec<u8>, String>) {
        match result {
            Ok(data) => host::log(Level::Info, &format!("{} bytes", data.len())),
            Err(why) => host::notify(Level::Error, &why),
        }
    }

    // The answer to every call that changes something.
    fn on_sftp_done(_request: u32, result: Result<(), String>) {
        if let Err(why) = result {
            host::notify(Level::Error, &why);
        }
    }
}
