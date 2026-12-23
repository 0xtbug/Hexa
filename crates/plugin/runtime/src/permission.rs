//! What a plugin may do, as declared in its manifest and approved by the
//! user.

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Commands,
    Storage,
    Decorations,
    Ui,
    Sessions,
    LocalStats,
    RemoteExec,
    TerminalRead,
    TerminalPassword,
    HostsWrite,
    Appearance,
    HostsRead,
    TerminalWrite,
    Network,
    Files,
    SecretsRequest,
    SftpRead,
    SftpWrite,
    Forwards,
    SnippetsRead,
    SnippetsWrite,
}

/// How much a permission lets a plugin do, for the install dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Normal,
    /// Shown in red: the plugin can act on the user's servers or see what
    /// their terminals show.
    High,
}

impl Permission {
    pub const ALL: [Self; 21] = [
        Self::Commands,
        Self::Storage,
        Self::Decorations,
        Self::Ui,
        Self::Sessions,
        Self::LocalStats,
        Self::RemoteExec,
        Self::TerminalRead,
        Self::TerminalPassword,
        Self::HostsWrite,
        Self::Appearance,
        Self::HostsRead,
        Self::TerminalWrite,
        Self::Network,
        Self::Files,
        Self::SecretsRequest,
        Self::SftpRead,
        Self::SftpWrite,
        Self::Forwards,
        Self::SnippetsRead,
        Self::SnippetsWrite,
    ];

    /// The name used in `plugin.toml` and in the store.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Commands => "commands",
            Self::Storage => "storage",
            Self::Decorations => "decorations",
            Self::Ui => "ui",
            Self::Sessions => "sessions",
            Self::LocalStats => "local.stats",
            Self::RemoteExec => "remote.exec",
            Self::TerminalRead => "terminal.read",
            Self::TerminalPassword => "terminal.password",
            Self::HostsWrite => "hosts.write",
            Self::Appearance => "appearance",
            Self::HostsRead => "hosts.read",
            Self::TerminalWrite => "terminal.write",
            Self::Network => "network",
            Self::Files => "files",
            Self::SecretsRequest => "secrets.request",
            Self::SftpRead => "sftp.read",
            Self::SftpWrite => "sftp.write",
            Self::Forwards => "forwards",
            Self::SnippetsRead => "snippets.read",
            Self::SnippetsWrite => "snippets.write",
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
            Self::Ui => hexa_i18n::t(
                "Show items in the status bar, a panel, and dialogs",
                "Menampilkan item di status bar, panel, dan dialog",
            ),
            Self::Sessions => hexa_i18n::t(
                "See which sessions are open and which tab is active",
                "Melihat sesi yang terbuka dan tab yang aktif",
            ),
            Self::LocalStats => hexa_i18n::t(
                "See this PC's CPU, memory, disk and network use",
                "Melihat pemakaian CPU, memori, disk, dan jaringan PC ini",
            ),
            Self::RemoteExec => hexa_i18n::t(
                "Run any command on servers you approve",
                "Menjalankan perintah apa pun di server yang kamu izinkan",
            ),
            Self::TerminalRead => hexa_i18n::t(
                "Read what your terminals show, on servers you approve",
                "Membaca isi terminal kamu, di server yang kamu izinkan",
            ),
            Self::TerminalPassword => hexa_i18n::t(
                "Type your saved login password into a password prompt",
                "Mengetikkan password login tersimpan ke prompt password",
            ),
            Self::HostsWrite => hexa_i18n::t(
                "Add and update its own groups of hosts",
                "Menambah dan memperbarui grup host miliknya sendiri",
            ),
            Self::Appearance => hexa_i18n::t(
                "Change the window background and add color themes",
                "Mengubah latar jendela dan menambah tema warna",
            ),
            Self::HostsRead => hexa_i18n::t(
                "See your saved hosts: names, addresses, users and tags, never passwords or keys",
                "Melihat host tersimpan: nama, alamat, user, dan tag, tanpa password atau kunci",
            ),
            Self::TerminalWrite => hexa_i18n::t(
                "Type anything into your terminals, on servers you approve",
                "Mengetik apa pun ke terminal kamu, di server yang kamu izinkan",
            ),
            Self::Network => hexa_i18n::t(
                "Send data over the internet to the sites it lists",
                "Mengirim data lewat internet ke situs yang dicantumkannya",
            ),
            Self::Files => hexa_i18n::t(
                "Keep files in its own folder, and open or save files you pick",
                "Menyimpan file di foldernya sendiri, dan membuka atau menyimpan file yang kamu pilih",
            ),
            Self::SecretsRequest => hexa_i18n::t(
                "Ask for a saved password; you approve each request",
                "Meminta password tersimpan; kamu menyetujui setiap permintaan",
            ),
            Self::SftpRead => hexa_i18n::t(
                "List and read files on servers you approve",
                "Melihat dan membaca file di server yang kamu izinkan",
            ),
            Self::SftpWrite => hexa_i18n::t(
                "Change, rename and delete files on servers you approve",
                "Mengubah, mengganti nama, dan menghapus file di server yang kamu izinkan",
            ),
            Self::Forwards => hexa_i18n::t(
                "See your port forwarding rules, start and stop them, and suggest new ones",
                "Melihat aturan port forwarding, menyalakan dan mematikannya, serta mengusulkan yang baru",
            ),
            Self::SnippetsRead => {
                hexa_i18n::t("Read your saved snippets", "Membaca snippet tersimpan")
            }
            Self::SnippetsWrite => hexa_i18n::t(
                "Add snippets, and change or delete the ones it added",
                "Menambah snippet, dan mengubah atau menghapus yang ditambahkannya",
            ),
        }
    }

    /// For a high-risk permission, what it could do in the wrong hands,
    /// shown in red when installing.
    pub fn warning(self) -> Option<&'static str> {
        Some(match self {
            Self::RemoteExec => hexa_i18n::t(
                "it can run any command on servers you approve",
                "plugin bisa menjalankan perintah apa pun di server yang kamu izinkan",
            ),
            Self::TerminalRead => hexa_i18n::t(
                "it sees everything those terminals show, secrets included",
                "plugin melihat semua yang tampil di terminal itu, termasuk rahasia",
            ),
            Self::TerminalPassword => hexa_i18n::t(
                "a fake prompt could get your password typed somewhere else",
                "prompt palsu bisa membuat password kamu diketik di tempat lain",
            ),
            Self::TerminalWrite => hexa_i18n::t(
                "it can type any command into terminals you approve",
                "plugin bisa mengetik perintah apa pun ke terminal yang kamu izinkan",
            ),
            Self::Network => hexa_i18n::t(
                "it can send what it knows to the sites it lists",
                "plugin bisa mengirim apa yang diketahuinya ke situs yang didaftarkannya",
            ),
            Self::SecretsRequest => hexa_i18n::t(
                "a password you hand over is the plugin's to keep",
                "password yang kamu berikan bisa disimpan oleh plugin",
            ),
            Self::SftpRead => hexa_i18n::t(
                "it can read any file your login can on those servers, keys included",
                "plugin bisa membaca file apa pun yang bisa dibuka login kamu di sana, termasuk kunci",
            ),
            Self::SftpWrite => hexa_i18n::t(
                "it can replace or delete any file your login can on those servers",
                "plugin bisa mengganti atau menghapus file apa pun yang bisa diubah login kamu di sana",
            ),
            Self::Forwards => hexa_i18n::t(
                "a forward opens a way into a network behind your servers",
                "forward membuka jalan ke jaringan di balik server kamu",
            ),
            _ => return None,
        })
    }

    pub fn risk(self) -> Risk {
        match self {
            Self::RemoteExec
            | Self::TerminalRead
            | Self::TerminalPassword
            | Self::TerminalWrite
            | Self::Network
            | Self::SecretsRequest
            | Self::SftpRead
            | Self::SftpWrite
            | Self::Forwards => Risk::High,
            _ => Risk::Normal,
        }
    }

    /// Low-risk permissions every plugin gets without asking.
    pub fn granted_by_default(self) -> bool {
        matches!(
            self,
            Self::Commands | Self::Storage | Self::Ui | Self::Sessions
        )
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
        for p in Permission::ALL {
            assert_eq!(Permission::parse(p.as_str()), Some(p));
        }
        assert_eq!(Permission::parse("telepathy"), None);
        assert!(Permission::Commands.granted_by_default());
        assert!(Permission::Storage.granted_by_default());
        assert!(!Permission::Decorations.granted_by_default());
    }

    #[test]
    fn high_risk_permissions_say_why() {
        for p in Permission::ALL {
            assert_eq!(p.warning().is_some(), p.risk() == Risk::High, "{p:?}");
        }
        let network = Permission::Network.warning().unwrap_or_default();
        assert!(network.contains("send"), "{network}");
        let exec = Permission::RemoteExec.warning().unwrap_or_default();
        assert!(exec.contains("any command"), "{exec}");
    }
}
