//! Terminals a plugin opens, and the lines the user enters that a plugin
//! looks at first.

use crate::ProgramCommand;

/// Terminals one plugin may have open at once.
pub const TERMINALS_MAX: usize = 8;
/// Most bytes of output one `terminals.write` takes.
pub const TERMINAL_WRITE_MAX: usize = 1024 * 1024;
const TITLE_MAX: usize = 80;
/// Characters of a suggested completion or a replaced line.
const LINE_MAX: usize = 1000;

/// What a plugin's terminal is connected to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalSource {
    /// The plugin itself.
    Plugin,
    /// A program on this PC.
    Program(ProgramCommand),
    /// A command on an SSH session's server.
    Remote { session: u64, command: String },
}

/// The line under a session's cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub session: u64,
    pub text: String,
    /// What the user typed of it, when that can be told.
    pub input: Option<String>,
}

/// What a plugin wants done with a line the user entered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineAnswer {
    Send,
    Replace(String),
    Drop,
    Hold,
}

pub fn check_terminal_title(title: &str) -> Result<(), String> {
    let ok = !title.trim().is_empty()
        && title.chars().count() <= TITLE_MAX
        && !title.chars().any(char::is_control);
    ok.then_some(())
        .ok_or_else(|| format!("titles are one line of 1 to {TITLE_MAX} characters"))
}

/// Checks text that ends up on the user's command line: one line, and no
/// control characters, which could press keys.
pub fn check_line(text: &str) -> Result<(), String> {
    let ok = text.chars().count() <= LINE_MAX && !text.chars().any(char::is_control);
    ok.then_some(()).ok_or_else(|| {
        format!("one line of at most {LINE_MAX} characters, without control characters")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_cannot_press_keys() {
        assert!(check_line("rm -i file").is_ok());
        assert!(check_line("").is_ok());
        for bad in ["a\r", "a\nb", "\u{1b}[A", "\u{3}"] {
            assert!(check_line(bad).is_err(), "{bad:?}");
        }
        assert!(check_line(&"x".repeat(1001)).is_err());
    }

    #[test]
    fn titles_are_one_line() {
        assert!(check_terminal_title("web: sh").is_ok());
        assert!(check_terminal_title(" ").is_err());
        assert!(check_terminal_title("a\nb").is_err());
    }
}
