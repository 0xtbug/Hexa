//! The words a plugin marks in terminals: which text, and in which of the
//! terminal scheme's colors.

use regex::{Regex, RegexBuilder};

/// Rules one plugin may have.
pub const HIGHLIGHTS_MAX: usize = 32;
/// Characters in one pattern.
pub const PATTERN_MAX: usize = 200;
/// Compiled size of one pattern, so 32 of them stay small.
const COMPILED_MAX: usize = 256 * 1024;

/// A color of the terminal's own scheme. Plugins can't pick free colors:
/// text in the background's color would let one hide output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightColor {
    Red,
    Yellow,
    Green,
    Blue,
    Magenta,
    Cyan,
}

#[derive(Clone, Debug)]
pub struct Highlight {
    pub regex: Regex,
    pub color: HighlightColor,
    pub bold: bool,
    pub underline: bool,
}

impl PartialEq for Highlight {
    fn eq(&self, other: &Self) -> bool {
        self.regex.as_str() == other.regex.as_str()
            && (self.color, self.bold, self.underline) == (other.color, other.bold, other.underline)
    }
}

/// Compiles a pattern, which runs on every line drawn: the engine takes
/// linear time, and the length and compiled size are limited here.
pub fn highlight_regex(pattern: &str) -> Result<Regex, String> {
    if pattern.is_empty() || pattern.chars().count() > PATTERN_MAX {
        return Err(format!("patterns are 1 to {PATTERN_MAX} characters"));
    }
    RegexBuilder::new(pattern)
        .size_limit(COMPILED_MAX)
        .dfa_size_limit(COMPILED_MAX)
        .build()
        .map_err(|e| format!("pattern {pattern:?}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_are_checked() {
        assert!(highlight_regex(r"\bERROR\b").is_ok());
        assert!(highlight_regex("").is_err());
        assert!(highlight_regex("(").is_err());
        assert!(highlight_regex(&"a".repeat(PATTERN_MAX + 1)).is_err());
        assert!(highlight_regex(r"(\w{500}){500}").is_err(), "too big");
    }
}
