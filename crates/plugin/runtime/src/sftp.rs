//! What plugins ask of a server's files (`sftp`), and what they get back.

/// Most entries one `sftp.list` returns.
pub const SFTP_LIST_MAX: usize = 5000;
/// Requests one plugin may have waiting for an answer.
pub const SFTP_IN_FLIGHT: usize = 32;
/// Longest path a plugin may name.
const PATH_MAX: usize = 4096;

/// One `sftp` call, checked by [`SftpOp::check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SftpOp {
    List { path: String },
    Stat { path: String },
    Read { path: String },
    Write { path: String, data: Vec<u8> },
    CreateFolder { path: String },
    Rename { from: String, to: String },
    Remove { path: String },
    SetPermissions { path: String, mode: u32 },
}

/// Which event answers an [`SftpOp`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SftpKind {
    List,
    Stat,
    Read,
    Change,
}

impl SftpOp {
    pub fn kind(&self) -> SftpKind {
        match self {
            Self::List { .. } => SftpKind::List,
            Self::Stat { .. } => SftpKind::Stat,
            Self::Read { .. } => SftpKind::Read,
            _ => SftpKind::Change,
        }
    }

    /// Whether it needs `sftp.write` rather than `sftp.read`.
    pub fn writes(&self) -> bool {
        self.kind() == SftpKind::Change
    }

    /// Refuses paths no server takes, files over 8 MB and unknown mode bits.
    pub fn check(&self) -> Result<(), String> {
        match self {
            Self::List { path } if path.is_empty() => Ok(()),
            Self::List { path }
            | Self::Stat { path }
            | Self::Read { path }
            | Self::CreateFolder { path }
            | Self::Remove { path } => check_path(path),
            Self::Write { path, data } => {
                check_path(path)?;
                if data.len() > crate::REMOTE_FILE_MAX {
                    return Err("a file may hold at most 8 MB".into());
                }
                Ok(())
            }
            Self::Rename { from, to } => {
                check_path(from)?;
                check_path(to)
            }
            Self::SetPermissions { path, mode } => {
                check_path(path)?;
                if *mode > 0o7777 {
                    return Err("the mode is Unix permission bits, 0 to 0o7777".into());
                }
                Ok(())
            }
        }
    }

    /// One line for the plugin's log and the inspector, without file data.
    pub fn describe(&self) -> String {
        match self {
            Self::List { path } => format!("list {path}"),
            Self::Stat { path } => format!("stat {path}"),
            Self::Read { path } => format!("read {path}"),
            Self::Write { path, data } => format!("write {path} ({} bytes)", data.len()),
            Self::CreateFolder { path } => format!("create-folder {path}"),
            Self::Rename { from, to } => format!("rename {from} to {to}"),
            Self::Remove { path } => format!("remove {path}"),
            Self::SetPermissions { path, mode } => format!("set-permissions {path} {mode:o}"),
        }
    }
}

fn check_path(path: &str) -> Result<(), String> {
    if path.trim().is_empty() {
        Err("the path is empty".into())
    } else if path.len() > PATH_MAX {
        Err("the path is too long".into())
    } else if path.contains(['\0', '\n', '\r']) {
        Err("the path has a line break or NUL".into())
    } else {
        Ok(())
    }
}

/// A file or folder on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpEntry {
    pub name: String,
    pub is_folder: bool,
    pub is_link: bool,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: Option<i64>,
    pub permissions: Option<u32>,
}

/// What an [`SftpOp`] that worked gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SftpReply {
    Entries(Vec<SftpEntry>),
    Entry(SftpEntry),
    Data(Vec<u8>),
    Done,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_list_may_leave_the_path_out() {
        let empty = String::new();
        assert!(
            SftpOp::List {
                path: empty.clone()
            }
            .check()
            .is_ok()
        );
        for op in [
            SftpOp::Read {
                path: empty.clone(),
            },
            SftpOp::Remove { path: " ".into() },
            SftpOp::Rename {
                from: "/a".into(),
                to: empty,
            },
            SftpOp::Stat {
                path: "/a\nb".into(),
            },
        ] {
            assert!(op.check().is_err(), "{op:?}");
        }
    }

    #[test]
    fn big_files_and_odd_modes_are_refused() {
        let write = |len| SftpOp::Write {
            path: "/a".into(),
            data: vec![0; len],
        };
        assert!(write(crate::REMOTE_FILE_MAX).check().is_ok());
        assert!(write(crate::REMOTE_FILE_MAX + 1).check().is_err());
        let mode = |mode| SftpOp::SetPermissions {
            path: "/a".into(),
            mode,
        };
        assert!(mode(0o7777).check().is_ok());
        assert!(mode(0o10000).check().is_err());
    }

    #[test]
    fn reading_and_writing_are_told_apart() {
        assert!(!SftpOp::Read { path: "/a".into() }.writes());
        assert!(SftpOp::Remove { path: "/a".into() }.writes());
    }
}
