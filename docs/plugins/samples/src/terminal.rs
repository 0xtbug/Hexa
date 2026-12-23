use hexa_plugin_sdk::terminal::{self, Highlight, HighlightColor, Line, LineAnswer};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// Needs `terminal.read`: the output comes to on_terminal_output.
fn watch(session: u64) -> Result<(), String> {
    terminal::watch(session).map(drop)
}

/// Needs `terminal.write`: "\r" is Enter.
fn run_uptime(session: u64) -> Result<(), String> {
    terminal::send_input(session, "uptime\r").map(drop)
}

/// Needs `terminal.highlight`.
fn mark_errors() -> Result<(), String> {
    terminal::set_highlights(&[Highlight {
        pattern: r"(?i)\berror\b".into(),
        color: HighlightColor::Red,
        bold: true,
        underline: false,
    }])
}

/// Needs `terminal.intercept`: typed lines come to on_line_entered.
fn check_lines(session: u64) -> Result<(), String> {
    terminal::intercept(session).map(drop)
}

impl Plugin for MyPlugin {
    fn on_terminal_output(session: u64, text: String) {
        if text.contains("build finished") {
            host::notify(Level::Success, &format!("Session {session} is done."));
        }
    }

    fn on_line_entered(_id: u32, line: Line) -> LineAnswer {
        match line.input.as_deref() {
            Some("reboot") => {
                host::notify(Level::Warning, "Use the maintenance script.");
                LineAnswer::Drop
            }
            Some("ll") => LineAnswer::Replace("ls -la".into()),
            _ => LineAnswer::Send,
        }
    }
}
