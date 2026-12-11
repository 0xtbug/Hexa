use gpui_kit::assets::IconName;

/// The places the sidebar navigates to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Hosts,
    Vault,
    Snippets,
    Forwarding,
    KnownHosts,
    History,
    Plugins,
    Settings,
}

impl Section {
    // SFTP opens per host (Hosts list or Ctrl+Shift+S in a session), so it
    // has no page of its own.
    pub const NAVIGATION: [Section; 7] = [
        Section::Hosts,
        Section::Vault,
        Section::Forwarding,
        Section::Snippets,
        Section::KnownHosts,
        Section::History,
        Section::Plugins,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Hosts => "Hosts",
            Section::Vault => "Keychain",
            Section::Snippets => "Snippets",
            Section::Forwarding => "Port Forwarding",
            Section::KnownHosts => "Known Hosts",
            Section::History => hexa_i18n::t("Logs", "Log"),
            Section::Plugins => hexa_i18n::t("Plugins", "Plugin"),
            Section::Settings => hexa_i18n::t("Settings", "Pengaturan"),
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Section::Hosts => IconName::Server,
            Section::Vault => IconName::KeyRound,
            Section::Snippets => IconName::Braces,
            Section::Forwarding => IconName::Forward,
            Section::KnownHosts => IconName::FingerprintPattern,
            Section::History => IconName::Clock,
            Section::Plugins => IconName::Puzzle,
            Section::Settings => IconName::Settings,
        }
    }
}
