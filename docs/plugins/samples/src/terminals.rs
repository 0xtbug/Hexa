use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::programs::Command;
use hexa_plugin_sdk::terminals::{self, Source};

struct MyPlugin;

/// A program on this PC. Needs `programs` too, with "docker" in the list.
fn container_shell(name: &str) -> Result<(), String> {
    let command = Command {
        program: "docker".into(),
        args: vec!["exec".into(), "-it".into(), name.into(), "sh".into()],
        cwd: None,
        env: Vec::new(),
    };
    terminals::open(name, &Source::Program(command)).map(drop)
}

/// A command on a server. Needs `remote.exec` too.
fn top_on(session: u64) -> Result<(), String> {
    terminals::open("top", &Source::Remote((session, "top".into()))).map(drop)
}

/// The plugin itself is the other end.
fn own() -> Result<(), String> {
    terminals::open("Echo", &Source::Plugin).map(drop)
}

impl Plugin for MyPlugin {
    fn on_terminal_input(session: u64, keys: Vec<u8>) {
        // Nothing shows until the plugin writes it.
        let _ = terminals::write(session, &keys);
    }
}
