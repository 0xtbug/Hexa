//! Holds what the user types while a plugin looks at the line, for
//! `terminal.intercept`.
//!
//! Input goes through a queue. Ordinary keys pass at once; Enter waits
//! until the typed text has shown up, then for the plugin's answer. The
//! view owns the timers; this holds what they decide about.

use std::collections::VecDeque;
use std::time::Duration;

/// Output this long ago means the typed text has been drawn.
pub(crate) const SETTLE: Duration = Duration::from_millis(30);
/// The longest Enter waits for the typed text to show.
pub(crate) const ECHO_WAIT: Duration = Duration::from_millis(200);
/// The longest it waits for an answer.
pub(crate) const ANSWER_WAIT: Duration = Duration::from_millis(250);
/// The longest after [`LineAction::Hold`]; then the line is dropped.
pub(crate) const HOLD_WAIT: Duration = Duration::from_secs(120);

/// What happens to a line the user entered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineAction {
    /// Enter goes through.
    Send,
    /// The typed line is cleared and this is entered instead.
    Replace(String),
    /// Enter isn't sent, nor what was typed after it.
    Drop,
    /// Another answer follows.
    Hold,
}

/// The line under the cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineText {
    /// The whole line, wrapped rows joined.
    pub text: String,
    /// What was typed of it, when that can be told.
    pub input: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    Keys(Vec<u8>),
    Enter,
    /// Ctrl+C.
    Interrupt,
}

/// What Enter waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    Echo,
    Answer(u32),
    Held(u32),
}

#[derive(Default)]
pub(crate) struct Guard {
    pub queue: VecDeque<Piece>,
    pub wait: Option<Wait>,
    /// The line up to the cursor when the user began to type; `None` until
    /// a key is pressed after the last Enter.
    pub prompt: Option<String>,
    /// Nothing was drawn for the last key yet, or it is still being drawn.
    pub drawing: bool,
    /// The line last reported.
    pub seen: LineText,
    /// A completion shown after the cursor.
    pub suggestion: Option<String>,
    last_id: u32,
}

impl Guard {
    /// Queues input. Ctrl+C ends a wait and drops what is queued.
    pub fn push(&mut self, bytes: &[u8]) {
        for piece in split(bytes) {
            if piece == Piece::Interrupt {
                self.queue.clear();
                self.wait = None;
            }
            self.queue.push_back(piece);
        }
    }

    pub fn next_id(&mut self) -> u32 {
        self.last_id = self.last_id.wrapping_add(1);
        self.last_id
    }

    /// The question `id` is still open.
    pub fn is_waiting_for(&self, id: u32) -> bool {
        matches!(self.wait, Some(Wait::Answer(i) | Wait::Held(i)) if i == id)
    }

    /// The line was entered or given up: the next key starts another.
    pub fn new_line(&mut self) {
        self.prompt = None;
        self.seen = LineText::default();
        self.suggestion = None;
    }

    /// `text` as a line, with what was typed after the remembered prompt.
    pub fn line(&self, text: &str) -> LineText {
        let input = self
            .prompt
            .as_ref()
            .and_then(|prompt| text.strip_prefix(prompt.as_str()))
            .map(|input| input.trim_end().to_string());
        LineText {
            text: text.trim_end().to_string(),
            input,
        }
    }
}

/// Splits input at Enter and Ctrl+C. A bracketed paste stays whole, since
/// the shell shows it without running it, and so does a key's escape
/// sequence.
fn split(bytes: &[u8]) -> Vec<Piece> {
    if bytes.starts_with(b"\x1b") {
        return vec![Piece::Keys(bytes.to_vec())];
    }
    let mut pieces = Vec::new();
    let mut keys = Vec::new();
    for &byte in bytes {
        let end = match byte {
            b'\r' => Piece::Enter,
            0x03 => Piece::Interrupt,
            _ => {
                keys.push(byte);
                continue;
            }
        };
        if !keys.is_empty() {
            pieces.push(Piece::Keys(std::mem::take(&mut keys)));
        }
        pieces.push(end);
    }
    if !keys.is_empty() {
        pieces.push(Piece::Keys(keys));
    }
    pieces
}

/// A completion as it is shown: one line without control characters, which
/// could press keys when it is taken.
pub(crate) fn clean_suggestion(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_is_split_at_enter() {
        let keys = |t: &str| Piece::Keys(t.as_bytes().to_vec());
        assert_eq!(split(b"ls\r"), [keys("ls"), Piece::Enter]);
        assert_eq!(
            split(b"a\rb\x03"),
            [keys("a"), Piece::Enter, keys("b"), Piece::Interrupt]
        );
        assert_eq!(split(b"\x1b\r"), [keys("\x1b\r")]);
        let paste = "\x1b[200~a\rb\x1b[201~";
        assert_eq!(split(paste.as_bytes()), [keys(paste)]);
    }

    #[test]
    fn typed_text_is_what_follows_the_prompt() {
        let mut guard = Guard::default();
        assert_eq!(guard.line("$ ls ").input, None);
        guard.prompt = Some("$ ".into());
        let line = guard.line("$ ls -l   ");
        assert_eq!(line.text, "$ ls -l");
        assert_eq!(line.input.as_deref(), Some("ls -l"));
        assert_eq!(guard.line("cleared").input, None);
    }

    #[test]
    fn ctrl_c_ends_a_wait() {
        let mut guard = Guard {
            wait: Some(Wait::Held(1)),
            ..Default::default()
        };
        guard.push(b"more\r");
        guard.push(b"\x03");
        assert_eq!(guard.wait, None);
        assert_eq!(guard.queue, [Piece::Interrupt]);
    }

    #[test]
    fn suggestions_hold_no_keys() {
        assert_eq!(clean_suggestion(Some("a\r".into())), None);
        assert_eq!(clean_suggestion(Some(String::new())), None);
        assert_eq!(clean_suggestion(Some("ls".into())), Some("ls".into()));
    }
}
