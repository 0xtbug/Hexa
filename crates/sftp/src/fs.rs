//! Directory listings on both sides, in one shape.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use anyhow::{Context as _, Result, bail};
use hexa_session::Connection;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileType, OpenFlags};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: Option<i64>,
    /// Unix mode bits; on Windows, made up from the read-only flag.
    pub permissions: Option<u32>,
    /// A symbolic link; `is_dir` says what it points at.
    pub is_link: bool,
}

/// Directories first, then by name, case-insensitively.
pub fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// The drives of this computer (`C:\\`, `D:\\`, ...); `/` elsewhere.
pub fn local_drives() -> Vec<String> {
    if cfg!(windows) {
        ('A'..='Z')
            .map(|letter| format!("{letter}:\\"))
            .filter(|drive| Path::new(drive).exists())
            .collect()
    } else {
        vec!["/".to_string()]
    }
}

/// An empty path is "This PC": the drives, one row each.
pub fn list_local(dir: &Path) -> Result<Vec<Entry>> {
    if dir.as_os_str().is_empty() {
        return Ok(local_drives()
            .into_iter()
            .map(|name| Entry {
                name,
                is_dir: true,
                size: 0,
                modified: None,
                permissions: None,
                is_link: false,
            })
            .collect());
    }
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir)
        .with_context(|| hexa_i18n::tf!("reading {}", "membaca {}", dir.display()))?
    {
        let entry = entry?;
        let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
        // Follows a link, so a linked folder opens like a folder.
        let Ok(meta) = std::fs::metadata(entry.path()).or_else(|_| entry.metadata()) else {
            continue;
        };
        entries.push(Entry {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64),
            permissions: Some(local_mode(&meta)),
            is_link,
        });
    }
    sort_entries(&mut entries);
    Ok(entries)
}

/// Unix mode bits for a local file: the real ones on Unix; on Windows
/// rwxr-xr-x for folders and rw-r--r-- (r--r--r-- when read-only) for files.
fn local_mode(meta: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        meta.permissions().mode() & 0o7777
    }
    #[cfg(not(unix))]
    {
        if meta.is_dir() {
            0o755
        } else if meta.permissions().readonly() {
            0o444
        } else {
            0o644
        }
    }
}

/// The parent of a local folder. Above a Windows drive root is "This PC"
/// (an empty path); above that, nothing.
pub fn local_parent(dir: &Path) -> Option<PathBuf> {
    dir.parent()
        .map(Path::to_path_buf)
        .or_else(|| (cfg!(windows) && !dir.as_os_str().is_empty()).then(PathBuf::new))
}

/// Joins remote POSIX paths.
pub fn remote_join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// The parent of a remote path, or `None` at `/`.
pub fn remote_parent(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        Some(0) => Some("/".into()),
        Some(i) => Some(trimmed[..i].to_string()),
        None => None,
    }
}

/// The last component of a local or remote path.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

/// An SFTP subsystem on a connection. Clones share it.
#[derive(Clone)]
pub struct Remote {
    sftp: Arc<SftpSession>,
    // Keeps the SSH connection up while the SFTP tab lives.
    _connection: Connection,
}

impl Remote {
    pub async fn open(connection: Connection) -> Result<Self> {
        let channel = connection.open_session_channel().await?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .context(hexa_i18n::t(
                "opening the SFTP subsystem",
                "membuka subsistem SFTP",
            ))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .context(hexa_i18n::t(
                "the server does not support SFTP",
                "server tidak mendukung SFTP",
            ))?;
        Ok(Self {
            sftp: Arc::new(sftp),
            _connection: connection,
        })
    }

    pub fn session(&self) -> &SftpSession {
        &self.sftp
    }

    /// The login folder, absolute.
    pub async fn home(&self) -> Result<String> {
        Ok(self.sftp.canonicalize(".").await?)
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for entry in self
            .sftp
            .read_dir(dir)
            .await
            .with_context(|| hexa_i18n::tf!("reading {dir}", "membaca {dir}"))?
        {
            let mut meta = entry.metadata();
            let name = entry.file_name();
            let is_link = entry.file_type() == FileType::Symlink;
            if is_link {
                // What the link points at decides folder or file.
                if let Ok(target) = self.sftp.metadata(remote_join(dir, &name)).await {
                    meta = target;
                }
            }
            let is_dir = meta.is_dir();
            entries.push(Entry {
                name,
                is_dir,
                size: if is_dir { 0 } else { meta.size.unwrap_or(0) },
                modified: meta.mtime.map(i64::from),
                permissions: meta.permissions.map(|p| p & 0o7777),
                is_link,
            });
        }
        sort_entries(&mut entries);
        Ok(entries)
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        Ok(self.sftp.create_dir(path).await?)
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        Ok(self.sftp.rename(from, to).await?)
    }

    pub async fn chmod(&self, path: &str, mode: u32) -> Result<()> {
        let mut meta = self.sftp.metadata(path).await?;
        let kind = meta.permissions.unwrap_or(0) & !0o7777;
        meta.permissions = Some(kind | (mode & 0o7777));
        // Only the mode changes; leave size and times alone.
        meta.size = None;
        meta.atime = None;
        meta.mtime = None;
        meta.uid = None;
        meta.gid = None;
        Ok(self.sftp.set_metadata(path, meta).await?)
    }

    /// Removes a file, or a folder with everything in it.
    pub async fn remove(&self, path: &str, is_dir: bool) -> Result<()> {
        if !is_dir {
            return Ok(self.sftp.remove_file(path).await?);
        }
        // Depth-first without recursion in an async fn.
        let mut stack = vec![(path.to_string(), false)];
        while let Some((dir, visited)) = stack.pop() {
            if visited {
                self.sftp.remove_dir(&dir).await?;
                continue;
            }
            stack.push((dir.clone(), true));
            for entry in self.list(&dir).await? {
                let child = remote_join(&dir, &entry.name);
                if entry.is_dir {
                    stack.push((child, false));
                } else {
                    self.sftp.remove_file(&child).await?;
                }
            }
        }
        Ok(())
    }

    /// One file or folder; a link gives what it points at, marked as a link.
    pub async fn stat(&self, path: &str) -> Result<Entry> {
        let own = self.sftp.symlink_metadata(path).await?;
        let is_link = own.is_symlink();
        let meta = if is_link {
            // A dangling link still has an entry of its own.
            self.sftp.metadata(path).await.unwrap_or(own)
        } else {
            own
        };
        let is_dir = meta.is_dir();
        Ok(Entry {
            name: file_name(path).to_string(),
            is_dir,
            size: if is_dir { 0 } else { meta.size.unwrap_or(0) },
            modified: meta.mtime.map(i64::from),
            permissions: meta.permissions.map(|p| p & 0o7777),
            is_link,
        })
    }

    /// A whole file, refused when it holds more than `max` bytes.
    pub async fn read_file(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        let file = self.sftp.open(path).await?;
        let mut data = Vec::new();
        // Read past the limit by one: files in /proc say they are empty.
        file.take(max as u64 + 1).read_to_end(&mut data).await?;
        if data.len() > max {
            bail!("the file is over {} MB", max / (1024 * 1024));
        }
        Ok(data)
    }

    /// Creates the file or replaces what it holds.
    pub async fn write_file(&self, path: &str, data: &[u8]) -> Result<()> {
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE;
        let mut file = self.sftp.open_with_flags(path, flags).await?;
        file.write_all(data).await?;
        // Closing waits for the server to take every write.
        file.shutdown().await?;
        Ok(())
    }

    /// Removes one file, link or empty folder; never what a folder holds.
    pub async fn remove_one(&self, path: &str) -> Result<()> {
        if self.sftp.symlink_metadata(path).await?.is_dir() {
            Ok(self.sftp.remove_dir(path).await?)
        } else {
            Ok(self.sftp.remove_file(path).await?)
        }
    }

    pub async fn size_of(&self, path: &str) -> Option<u64> {
        self.sftp.metadata(path).await.ok().and_then(|m| m.size)
    }
}

#[cfg(test)]
mod tests {
    use super::{file_name, remote_join, remote_parent};

    #[test]
    fn remote_paths() {
        assert_eq!(remote_join("/", "etc"), "/etc");
        assert_eq!(remote_join("/home/a", "b"), "/home/a/b");
        assert_eq!(remote_parent("/home/a/"), Some("/home".into()));
        assert_eq!(remote_parent("/home"), Some("/".into()));
        assert_eq!(remote_parent("/"), None);
        assert_eq!(file_name("/var/log/"), "log");
        assert_eq!(file_name(r"C:\Users\me\a.txt"), "a.txt");
    }
}
