//! Runs a plugin's `sftp` call on a session's connection.

use std::time::Duration;

use hexa_plugin_runtime::{REMOTE_FILE_MAX, SFTP_LIST_MAX, SftpEntry, SftpOp, SftpReply};
use hexa_session::WeakConnection;
use hexa_sftp::{Entry, Remote};

/// How long one call may take, so a stuck server can't hold a slot forever.
const TIMEOUT: Duration = Duration::from_secs(120);

fn entry(e: Entry) -> SftpEntry {
    SftpEntry {
        name: e.name,
        is_folder: e.is_dir,
        is_link: e.is_link,
        size: e.size,
        modified: e.modified,
        permissions: e.permissions,
    }
}

/// Runs `op` on the session runtime, over a channel of its own.
pub async fn run(connection: Option<WeakConnection>, op: SftpOp) -> Result<SftpReply, String> {
    let connection = connection
        .and_then(|weak| weak.upgrade())
        .ok_or_else(|| "the session is closed".to_string())?;
    let work = async move {
        let remote = Remote::open(connection).await?;
        perform(&remote, op).await
    };
    match tokio::time::timeout(TIMEOUT, work).await {
        Ok(result) => result.map_err(|err| format!("{err:#}")),
        Err(_) => Err(format!("no answer within {} s", TIMEOUT.as_secs())),
    }
}

async fn perform(remote: &Remote, op: SftpOp) -> anyhow::Result<SftpReply> {
    match op {
        SftpOp::List { path } => {
            let path = if path.is_empty() { "." } else { &path };
            let entries = remote.list(path).await?;
            if entries.len() > SFTP_LIST_MAX {
                anyhow::bail!("the folder holds over {SFTP_LIST_MAX} entries");
            }
            return Ok(SftpReply::Entries(entries.into_iter().map(entry).collect()));
        }
        SftpOp::Stat { path } => return Ok(SftpReply::Entry(entry(remote.stat(&path).await?))),
        SftpOp::Read { path } => {
            return Ok(SftpReply::Data(
                remote.read_file(&path, REMOTE_FILE_MAX).await?,
            ));
        }
        SftpOp::Write { path, data } => remote.write_file(&path, &data).await?,
        SftpOp::CreateFolder { path } => remote.mkdir(&path).await?,
        SftpOp::Rename { from, to } => remote.rename(&from, &to).await?,
        SftpOp::Remove { path } => remote.remove_one(&path).await?,
        SftpOp::SetPermissions { path, mode } => remote.chmod(&path, mode).await?,
    }
    Ok(SftpReply::Done)
}
