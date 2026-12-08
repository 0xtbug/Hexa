//! The interface language (PRD G-3). Every user-facing string is written in
//! both languages where it is used: [`t`] for plain text, [`tf!`] for text
//! with values. The choice is process-wide, so code without a GPUI context
//! (connection errors, for example) speaks the same language.

use std::sync::atomic::{AtomicBool, Ordering};

static INDONESIAN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Indonesian,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::Indonesian];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Indonesian => "id",
        }
    }

    /// Unknown values fall back to English.
    pub fn parse(s: &str) -> Self {
        match s {
            "id" => Self::Indonesian,
            _ => Self::English,
        }
    }

    /// The language's own name, so it can be found whatever is active.
    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Indonesian => "Bahasa Indonesia",
        }
    }
}

pub fn set(language: Language) {
    INDONESIAN.store(language == Language::Indonesian, Ordering::Relaxed);
}

pub fn current() -> Language {
    if is_indonesian() {
        Language::Indonesian
    } else {
        Language::English
    }
}

pub fn is_indonesian() -> bool {
    INDONESIAN.load(Ordering::Relaxed)
}

/// `en` or `id`, whichever language is active.
pub fn t(en: &'static str, id: &'static str) -> &'static str {
    if is_indonesian() { id } else { en }
}

/// `format!` in the active language: `tf!("Delete {name}?", "Hapus {name}?")`.
#[macro_export]
macro_rules! tf {
    ($en:literal, $id:literal $(, $args:expr)* $(,)?) => {
        if $crate::is_indonesian() {
            format!($id $(, $args)*)
        } else {
            format!($en $(, $args)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_language() {
        set(Language::Indonesian);
        assert_eq!(t("Save", "Simpan"), "Simpan");
        let n = 3;
        assert_eq!(tf!("{n} hosts", "{n} host"), "3 host");
        set(Language::English);
        assert_eq!(t("Save", "Simpan"), "Save");
        assert_eq!(tf!("{} hosts", "{} host", n), "3 hosts");
        assert_eq!(Language::parse("id"), Language::Indonesian);
        assert_eq!(Language::parse("xx"), Language::English);
    }
}
