use hexa_plugin_sdk::programs::{self, Command};
use hexa_plugin_sdk::remote::Output;
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// "git" is in `programs` in plugin.toml. There is no shell in between, so
/// arguments need no quoting.
fn git_status(folder: &str) -> Result<(), String> {
    let command = Command {
        program: "git".into(),
        args: vec!["status".into(), "--short".into()],
        cwd: Some(folder.into()),
        env: Vec::new(),
    };
    programs::run(&command, b"", 10_000).map(drop)
}

impl Plugin for MyPlugin {
    fn on_program_done(_id: u32, result: Result<Output, String>) {
        match result {
            Ok(out) => host::log(Level::Info, &String::from_utf8_lossy(&out.stdout)),
            Err(why) => host::notify(Level::Error, &why),
        }
    }
}
