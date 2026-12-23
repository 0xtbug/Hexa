//! A plugin's catalog page: its category, and the `.hexa-page` file with its
//! README, changelog and screenshots, which Hexa shows before installing.

use hexa_i18n::t;

/// The README inside a page file.
pub const PAGE_README: &str = "README.md";
/// The changelog inside a page file.
pub const PAGE_CHANGELOG: &str = "CHANGELOG.md";
/// The folder of screenshots inside a page file, shown in name order.
pub const PAGE_SCREENSHOTS: &str = "screenshots/";
/// The most a page file may weigh, packed or unpacked.
pub const PAGE_MAX: usize = 8 * 1024 * 1024;
/// The most screenshots on a page.
pub const SCREENSHOTS_MAX: usize = 6;
/// The longest README or changelog, in bytes.
pub const PAGE_TEXT_MAX: usize = 128 * 1024;

/// What a plugin is for, as `category` in its manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Monitoring,
    Terminal,
    Files,
    Hosts,
    Appearance,
    Fun,
    Other,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Self::Monitoring,
        Self::Terminal,
        Self::Files,
        Self::Hosts,
        Self::Appearance,
        Self::Fun,
        Self::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Monitoring => "monitoring",
            Self::Terminal => "terminal",
            Self::Files => "files",
            Self::Hosts => "hosts",
            Self::Appearance => "appearance",
            Self::Fun => "fun",
            Self::Other => "other",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == text)
    }

    /// Its name for the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::Monitoring => t("Monitoring", "Pemantauan"),
            Self::Terminal => t("Terminal", "Terminal"),
            Self::Files => t("Files", "File"),
            Self::Hosts => t("Hosts", "Host"),
            Self::Appearance => t("Appearance", "Tampilan"),
            Self::Fun => t("Fun", "Hiburan"),
            Self::Other => t("Other", "Lainnya"),
        }
    }
}

/// Whether `name` is a file a page may hold: the README, the changelog, or
/// a picture right under `screenshots/`. Nothing else is ever unpacked.
pub fn valid_page_file(name: &str) -> bool {
    if name == PAGE_README || name == PAGE_CHANGELOG {
        return true;
    }
    let Some(file) = name.strip_prefix(PAGE_SCREENSHOTS) else {
        return false;
    };
    let Some((stem, kind)) = file.rsplit_once('.') else {
        return false;
    };
    (1..=64).contains(&stem.len())
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && matches!(kind, "png" | "jpg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_round_trip() {
        for c in Category::ALL {
            assert_eq!(Category::parse(c.as_str()), Some(c));
        }
        assert_eq!(Category::parse("games"), None);
    }

    #[test]
    fn a_page_holds_only_text_and_pictures() {
        for ok in [
            "README.md",
            "CHANGELOG.md",
            "screenshots/1-panel.png",
            "screenshots/b_2.jpg",
        ] {
            assert!(valid_page_file(ok), "{ok}");
        }
        for bad in [
            "plugin.wasm",
            "screenshots/../a.png",
            "screenshots/a/b.png",
            "screenshots/a.b.png",
            "screenshots/.png",
            "screenshots/a.svg",
            "/README.md",
            "screenshots\\a.png",
        ] {
            assert!(!valid_page_file(bad), "{bad}");
        }
    }
}
