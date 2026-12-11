//! What a plugin may do, as declared in its manifest and approved by the
//! user.

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Commands,
    Storage,
    Decorations,
}

impl Permission {
    pub const ALL: [Self; 3] = [Self::Commands, Self::Storage, Self::Decorations];

    /// The name used in `plugin.toml` and in the store.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Commands => "commands",
            Self::Storage => "storage",
            Self::Decorations => "decorations",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == name)
    }

    /// What the permission allows, for the approval dialog.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Commands => hexa_i18n::t(
                "Add commands to the command palette",
                "Menambah perintah ke palet perintah",
            ),
            Self::Storage => hexa_i18n::t(
                "Keep its own settings and data, encrypted with your vault",
                "Menyimpan pengaturan dan datanya sendiri, dienkripsi dengan vault kamu",
            ),
            Self::Decorations => hexa_i18n::t(
                "Draw animations such as snow or sprites over the window",
                "Menggambar animasi seperti salju atau sprite di atas jendela",
            ),
        }
    }

    /// Low-risk permissions every plugin gets without asking.
    pub fn granted_by_default(self) -> bool {
        matches!(self, Self::Commands | Self::Storage)
    }
}

/// The permissions in `wanted` the user has not approved yet.
pub fn new_permissions(
    wanted: &BTreeSet<Permission>,
    granted: &BTreeSet<Permission>,
) -> BTreeSet<Permission> {
    wanted.difference(granted).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_permissions_lists_only_ungranted() {
        let wanted = BTreeSet::from([Permission::Commands, Permission::Decorations]);
        let granted = BTreeSet::from([Permission::Commands, Permission::Storage]);
        assert_eq!(
            new_permissions(&wanted, &granted),
            BTreeSet::from([Permission::Decorations])
        );
    }

    #[test]
    fn names_round_trip() {
        for p in [
            Permission::Commands,
            Permission::Storage,
            Permission::Decorations,
        ] {
            assert_eq!(Permission::parse(p.as_str()), Some(p));
        }
        assert_eq!(Permission::parse("network"), None);
        assert!(Permission::Commands.granted_by_default());
        assert!(Permission::Storage.granted_by_default());
        assert!(!Permission::Decorations.granted_by_default());
    }
}
