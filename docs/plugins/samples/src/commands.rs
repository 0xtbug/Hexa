use hexa_plugin_sdk::commands::{self, Command};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        commands::register(&Command {
            id: "greet".into(),
            title: "Say hello".into(),
            keywords: vec!["hi".into()],
            shortcut: Some("ctrl-alt-h".into()),
        })
    }

    // An error returned here is shown to the user.
    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "greet" => host::notify(Level::Info, "Hello!"),
            _ => return Err(format!("unknown command {id}")),
        }
        Ok(())
    }
}
