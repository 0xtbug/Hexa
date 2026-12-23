//! Words plugins mark in every terminal. The matching happens here, while
//! drawing, so no plugin sees the text it marks.

use std::sync::{Arc, Mutex, MutexGuard};

use alacritty_terminal::vte::ansi::NamedColor;
use regex::Regex;

/// Text to mark, and how. The color is one of the scheme's.
#[derive(Clone, Debug)]
pub struct Highlight {
    pub regex: Regex,
    pub color: HighlightColor,
    pub bold: bool,
    pub underline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightColor {
    Red,
    Yellow,
    Green,
    Blue,
    Magenta,
    Cyan,
}

impl HighlightColor {
    pub(crate) fn named(self) -> NamedColor {
        match self {
            Self::Red => NamedColor::Red,
            Self::Yellow => NamedColor::Yellow,
            Self::Green => NamedColor::Green,
            Self::Blue => NamedColor::Blue,
            Self::Magenta => NamedColor::Magenta,
            Self::Cyan => NamedColor::Cyan,
        }
    }
}

/// How one cell is marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub color: HighlightColor,
    pub bold: bool,
    pub underline: bool,
}

type Rules = Vec<(String, Arc<Vec<Highlight>>)>;

static RULES: Mutex<Rules> = Mutex::new(Vec::new());

fn rules() -> MutexGuard<'static, Rules> {
    RULES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Makes `plugin`'s highlights exactly `highlights`. The caller redraws the
/// windows.
pub fn set_plugin_highlights(plugin: &str, highlights: Vec<Highlight>) {
    let mut all = rules();
    all.retain(|(owner, _)| owner != plugin);
    if !highlights.is_empty() {
        all.push((plugin.to_string(), Arc::new(highlights)));
    }
}

/// Every plugin's highlights, in the order they were set.
pub(crate) fn highlights() -> Vec<Arc<Vec<Highlight>>> {
    rules().iter().map(|(_, rules)| rules.clone()).collect()
}

/// One drawn row as text, with the column each character is in.
#[derive(Default)]
pub(crate) struct RowText {
    text: String,
    /// The byte where each character starts, and its column.
    starts: Vec<(usize, usize)>,
}

impl RowText {
    pub fn push(&mut self, c: char, column: usize) {
        self.starts.push((self.text.len(), column));
        self.text.push(c);
    }

    /// The marked columns. Where rules overlap, the first one wins.
    pub fn marks(&self, highlights: &[Arc<Vec<Highlight>>], columns: usize) -> Vec<Option<Mark>> {
        let mut marks = vec![None; columns];
        let text = self.text.trim_end();
        for rule in highlights.iter().flat_map(|h| h.iter()) {
            for found in rule.regex.find_iter(text) {
                let first = self.starts.partition_point(|(at, _)| *at < found.start());
                for (_, column) in self.starts[first..]
                    .iter()
                    .take_while(|(at, _)| *at < found.end())
                {
                    if let Some(mark @ None) = marks.get_mut(*column) {
                        *mark = Some(Mark {
                            color: rule.color,
                            bold: rule.bold,
                            underline: rule.underline,
                        });
                    }
                }
            }
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(pattern: &str, color: HighlightColor) -> Highlight {
        Highlight {
            regex: Regex::new(pattern).unwrap(),
            color,
            bold: false,
            underline: false,
        }
    }

    fn colors(text: &[(char, usize)], rules: Vec<Highlight>) -> Vec<Option<HighlightColor>> {
        let mut row = RowText::default();
        for (c, column) in text {
            row.push(*c, *column);
        }
        row.marks(&[Arc::new(rules)], 8)
            .into_iter()
            .map(|m| m.map(|m| m.color))
            .collect()
    }

    #[test]
    fn marks_columns_past_wide_characters() {
        // A wide character takes two columns and several bytes.
        let text = [('漢', 0), ('o', 2), ('k', 3), (' ', 4), ('o', 5), ('k', 6)];
        let green = Some(HighlightColor::Green);
        assert_eq!(
            colors(&text, vec![rule("ok$|ok ", HighlightColor::Green)]),
            [None, None, green, green, green, green, green, None]
        );
    }

    #[test]
    fn the_first_rule_wins_and_empty_matches_mark_nothing() {
        let text = [('a', 0), ('b', 1), ('c', 2)];
        let rules = vec![
            rule("x*", HighlightColor::Cyan),
            rule("ab", HighlightColor::Red),
            rule("bc", HighlightColor::Blue),
        ];
        let found = colors(&text, rules);
        assert_eq!(found[1], Some(HighlightColor::Red));
        assert_eq!(found[2], Some(HighlightColor::Blue));
        assert_eq!(found[3], None);
    }

    #[test]
    fn setting_replaces_a_plugins_rules() {
        let owner = "test.highlight";
        let mine = || rules().iter().filter(|(o, _)| o == owner).count();
        set_plugin_highlights(owner, vec![rule("a", HighlightColor::Red)]);
        set_plugin_highlights(owner, vec![rule("b", HighlightColor::Red)]);
        assert_eq!(mine(), 1);
        set_plugin_highlights(owner, Vec::new());
        assert_eq!(mine(), 0);
    }
}
