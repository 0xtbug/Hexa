/// A folder of hosts. Hosts inherit its login defaults unless they set their own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    /// 0 until saved.
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub default_username: Option<String>,
    pub default_identity_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Host {
    /// 0 until saved.
    pub id: i64,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
    pub identity_id: Option<i64>,
    pub jump_host_id: Option<i64>,
    pub group_id: Option<i64>,
    pub tags: Vec<String>,
    /// A palette role name from the theme (`blue`, `green`, ...), never a hex value.
    pub color: String,
    /// A snippet typed in once the shell is up.
    pub startup_snippet_id: Option<i64>,
    /// Environment variables asked of the server.
    pub env: Vec<(String, String)>,
    /// What Backspace sends: empty for DEL (the default), `ctrl-h` for ^H.
    pub backspace: String,
    /// A terminal color scheme for this host; empty follows the app.
    pub scheme: String,
    /// `telnet`, or empty for SSH.
    pub protocol: String,
    /// Lets the server use the SSH agent on this computer.
    pub agent_forwarding: bool,
    /// `socks5://host:port` or `http://host:port`; empty connects directly.
    pub proxy: String,
    /// How the server's text is encoded (`Shift_JIS`, `KOI8-R`, ...);
    /// empty for UTF-8.
    pub charset: String,
    /// The operating system found on the server (`ubuntu`, `debian`, ...),
    /// empty until the first connection tells.
    pub os: String,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            id: 0,
            label: String::new(),
            address: String::new(),
            port: 22,
            username: None,
            identity_id: None,
            jump_host_id: None,
            group_id: None,
            tags: Vec::new(),
            color: String::new(),
            startup_snippet_id: None,
            env: Vec::new(),
            backspace: String::new(),
            scheme: String::new(),
            protocol: String::new(),
            agent_forwarding: false,
            proxy: String::new(),
            charset: String::new(),
            os: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityKind {
    Password,
    Key,
}

impl IdentityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Key => "key",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "key" => Self::Key,
            _ => Self::Password,
        }
    }
}

/// An identity as stored: everything but the secret is readable, the secret
/// is sealed by the vault key.
#[derive(Clone, Debug, PartialEq)]
pub struct IdentityRecord {
    pub id: i64,
    pub name: String,
    pub kind: IdentityKind,
    pub username: Option<String>,
    /// OpenSSH public key line, for key identities.
    pub public_key: Option<String>,
    pub sealed: Vec<u8>,
}

/// Salt for key derivation and a sealed known value that proves a password.
#[derive(Clone, Debug, PartialEq)]
pub struct VaultMeta {
    pub salt: Vec<u8>,
    pub check: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KnownHost {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    /// `SHA256:...` as OpenSSH prints it.
    pub fingerprint: String,
    /// Unix seconds.
    pub first_seen: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ForwardKind {
    /// `-L`: a local port reaches a host through the server.
    #[default]
    Local,
    /// `-R`: a port on the server reaches a host through this machine.
    Remote,
    /// `-D`: a local SOCKS5 proxy that goes out through the server.
    Dynamic,
}

impl ForwardKind {
    pub const ALL: [Self; 3] = [Self::Local, Self::Remote, Self::Dynamic];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
            Self::Dynamic => "dynamic",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "remote" => Self::Remote,
            "dynamic" => Self::Dynamic,
            _ => Self::Local,
        }
    }
}

/// A saved port forward on one host (PRD P-1, P-2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForwardRule {
    /// 0 until saved.
    pub id: i64,
    pub host_id: i64,
    pub kind: ForwardKind,
    /// Where the listening side binds: this machine for local and dynamic,
    /// the server for remote.
    pub bind_address: String,
    pub bind_port: u16,
    /// Unused for dynamic.
    pub target_host: String,
    pub target_port: u16,
    /// Start when a session to the host connects.
    pub autostart: bool,
    pub label: String,
}

/// A saved command with `{{name}}` placeholders (PRD T-6).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snippet {
    /// 0 until saved.
    pub id: i64,
    pub name: String,
    pub body: String,
    pub tags: Vec<String>,
    /// The package (folder) it is in; empty for none.
    pub package: String,
}

/// One session or connection attempt, for the Logs page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryEntry {
    pub id: i64,
    /// Unix seconds.
    pub at: i64,
    /// `ssh`, `sftp`, `forward` or `local`.
    pub kind: String,
    pub host_id: Option<i64>,
    pub label: String,
    /// `user@host[:port]`, empty for a local terminal.
    pub target: String,
    /// Why it failed; `None` when it connected.
    pub error: Option<String>,
}

impl HistoryEntry {
    pub fn now(
        kind: &str,
        host_id: Option<i64>,
        label: &str,
        target: &str,
        error: Option<String>,
    ) -> Self {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Self {
            id: 0,
            at,
            kind: kind.into(),
            host_id: host_id.filter(|id| *id > 0),
            label: label.into(),
            target: target.into(),
            error,
        }
    }
}

/// A server the user allowed a plugin to reach (`network-ask`), with the
/// public key it must keep.
#[derive(Clone, Debug, PartialEq)]
pub struct NetGrant {
    pub id: i64,
    /// `host:port`; [`crate::LOCKED`] while the vault is locked.
    pub origin: String,
    /// curl's `sha256//<base64>` pin of the server's public key.
    pub pin: String,
}

/// An installed plugin as Hexa remembers it; its files live in the
/// plugins folder.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginRecord {
    /// The manifest id, also the plugin's folder name.
    pub id: String,
    pub version: String,
    pub enabled: bool,
    /// Permission names the user approved.
    pub granted: Vec<String>,
    /// SHA-256 of `plugin.wasm`, hex.
    pub wasm_hash: String,
    /// The public key (base64) that signed the installed package, once
    /// one did; updates must then be signed with it.
    pub author_key: Option<String>,
}

/// A host a plugin keeps with `hosts.sync`.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncedHost {
    /// Stable within the plugin's group; matches entries between syncs.
    pub key: String,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
    pub tags: Vec<String>,
}

/// What a sync changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncCounts {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
}
