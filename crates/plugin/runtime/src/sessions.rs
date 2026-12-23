//! What plugins see of open sessions, and what a command run on one gives
//! back: the Rust side of the WIT `sessions` and `remote` records.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Ssh,
    Telnet,
    Serial,
    Local,
    /// A terminal a plugin opened.
    Plugin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// Stable for as long as the session is open.
    pub id: u64,
    pub kind: SessionKind,
    /// The saved host; `None` for a quick connection or a local shell.
    pub host_id: Option<i64>,
    pub label: String,
    pub connected: bool,
}

/// What a command run with `remote.exec` produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteOutput {
    /// `None` when the server didn't say (for example, killed by a signal).
    pub exit_code: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
