//! Hexa hosts: the host list grouped by folder, search, the host and group
//! editors, and import from `~/.ssh/config`, PuTTY and CSV.

mod form;
pub mod import;
pub mod ssh_config;
mod view;

pub use view::{ExtraItem, HostsEvent, HostsView, ImportSource};

/// Palette roles a host can be tagged with. Stored by name, drawn from the theme.
pub const HOST_COLORS: &[(&str, &str, &str)] = &[
    ("", "No color", "Tanpa warna"),
    ("red", "Red", "Merah"),
    ("yellow", "Yellow", "Kuning"),
    ("green", "Green", "Hijau"),
    ("cyan", "Cyan", "Sian"),
    ("blue", "Blue", "Biru"),
    ("magenta", "Magenta", "Magenta"),
];

/// The theme color for a stored role name.
pub fn host_color(role: &str, theme: &gpui_kit::component::Theme) -> Option<gpui_kit::Hsla> {
    Some(match role {
        "red" => theme.red,
        "yellow" => theme.yellow,
        "green" => theme.green,
        "cyan" => theme.cyan,
        "blue" => theme.blue,
        "magenta" => theme.magenta,
        _ => return None,
    })
}

/// Case-insensitive subsequence match: "pda" finds "prod-api".
pub fn fuzzy_match(query: &str, text: &str) -> bool {
    let mut chars = text.chars().flat_map(char::to_lowercase);
    query
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
        .all(|q| chars.any(|c| c == q))
}

/// A login typed into the search bar: `user@host`, `user@host:port`, or
/// an `ssh` command line (`ssh -p 2222 user@host`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickConnect {
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
}

impl QuickConnect {
    /// `None` unless the text clearly asks to connect (an `ssh` prefix or a
    /// `user@` part), so ordinary searches never look like logins.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (command, rest) = match text.strip_prefix("ssh ") {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let mut port = None;
        let mut target = None;
        let mut words = rest.split_whitespace();
        while let Some(word) = words.next() {
            match word {
                "-p" => port = Some(words.next()?.parse().ok()?),
                w if w.starts_with('-') => return None,
                w if target.is_none() => target = Some(w),
                _ => return None,
            }
        }
        let target = target?;
        let (username, host) = match target.split_once('@') {
            Some((user, host)) if !user.is_empty() => (Some(user.to_string()), host),
            Some(_) => return None,
            None if command => (None, target),
            None => return None,
        };
        let (address, port) = match (host.rsplit_once(':'), port) {
            (Some((address, p)), None) if !address.contains(':') => {
                (address, Some(p.parse().ok()?))
            }
            _ => (host, port),
        };
        if address.is_empty() {
            return None;
        }
        Some(Self {
            address: address.to_string(),
            port: port.filter(|p| *p > 0).unwrap_or(22),
            username,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{QuickConnect, fuzzy_match};

    #[test]
    fn parses_quick_connect_logins() {
        let q = |s| QuickConnect::parse(s);
        assert_eq!(
            q("root@10.0.0.5"),
            Some(QuickConnect {
                address: "10.0.0.5".into(),
                port: 22,
                username: Some("root".into())
            })
        );
        assert_eq!(q("deploy@web:2222").map(|c| c.port), Some(2222));
        assert_eq!(
            q("ssh -p 2200 db.local"),
            Some(QuickConnect {
                address: "db.local".into(),
                port: 2200,
                username: None
            })
        );
        assert_eq!(q("prod api"), None);
        assert_eq!(q("web"), None);
        assert_eq!(q("@host"), None);
        assert_eq!(q("ssh -L 8080:x:80 host"), None);
    }

    #[test]
    fn fuzzy_matches_subsequences() {
        assert!(fuzzy_match("pda", "prod-api"));
        assert!(fuzzy_match("PROD", "prod-api"));
        assert!(fuzzy_match("", "anything"));
        assert!(!fuzzy_match("apd", "prod-api"));
    }
}
