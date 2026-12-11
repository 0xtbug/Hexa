//! The transfer queue (PRD S-2): uploads and downloads of files or whole
//! folders, two at a time, with pause, cancel and resume.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};
use russh_sftp::protocol::OpenFlags;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _};
use tokio::sync::Semaphore;

use crate::fs::{Remote, remote_join};

const CHUNK: usize = 64 * 1024;
const PARALLEL: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferState {
    Queued,
    Running,
    Paused,
    Done,
    Failed(String),
    Cancelled,
}

impl TransferState {
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Done | Self::Failed(_) | Self::Cancelled)
    }
}

#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    paused: AtomicBool,
    cancelled: AtomicBool,
    state: Mutex<Option<TransferState>>,
}

impl Progress {
    fn set(&self, state: TransferState) {
        if let Ok(mut s) = self.state.lock() {
            *s = Some(state);
        }
    }

    fn state(&self) -> TransferState {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.clone())
            .unwrap_or(TransferState::Queued)
    }

    /// Waits while paused; `Err` once cancelled.
    async fn checkpoint(&self) -> Result<()> {
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(anyhow!(Cancelled));
            }
            if !self.paused.load(Ordering::Relaxed) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("dibatalkan")
    }
}

impl std::error::Error for Cancelled {}

struct Transfer {
    id: u64,
    direction: Direction,
    local: PathBuf,
    remote: String,
    is_dir: bool,
    progress: Arc<Progress>,
}

/// What the UI shows for one transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferInfo {
    pub id: u64,
    pub name: String,
    pub direction: Direction,
    pub done: u64,
    pub total: u64,
    pub state: TransferState,
}

impl TransferInfo {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            if self.state == TransferState::Done {
                1.0
            } else {
                0.0
            }
        } else {
            (self.done as f64 / self.total as f64).min(1.0) as f32
        }
    }
}

pub struct TransferQueue {
    remote: Remote,
    transfers: Vec<Transfer>,
    slots: Arc<Semaphore>,
    next_id: u64,
}

impl TransferQueue {
    pub fn new(remote: Remote) -> Self {
        Self {
            remote,
            transfers: Vec::new(),
            slots: Arc::new(Semaphore::new(PARALLEL)),
            next_id: 0,
        }
    }

    /// Uploads `local` (file or folder) into the remote folder `remote_dir`.
    pub fn upload(&mut self, local: PathBuf, remote_dir: &str) -> u64 {
        let name = local
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let is_dir = local.is_dir();
        self.push(
            Direction::Upload,
            local,
            remote_join(remote_dir, &name),
            is_dir,
        )
    }

    /// Downloads `remote` (file or folder) into the local folder `local_dir`.
    pub fn download(&mut self, remote: String, is_dir: bool, local_dir: &Path) -> u64 {
        let name = crate::fs::file_name(&remote).to_string();
        self.push(Direction::Download, local_dir.join(name), remote, is_dir)
    }

    fn push(&mut self, direction: Direction, local: PathBuf, remote: String, is_dir: bool) -> u64 {
        self.next_id += 1;
        let transfer = Transfer {
            id: self.next_id,
            direction,
            local,
            remote,
            is_dir,
            progress: Arc::default(),
        };
        self.spawn(&transfer, false);
        self.transfers.push(transfer);
        self.next_id
    }

    fn spawn(&self, transfer: &Transfer, resume: bool) {
        let job = Job {
            remote: self.remote.clone(),
            direction: transfer.direction,
            local: transfer.local.clone(),
            remote_path: transfer.remote.clone(),
            is_dir: transfer.is_dir,
            resume,
            progress: transfer.progress.clone(),
        };
        let slots = self.slots.clone();
        transfer.progress.set(TransferState::Queued);
        hexa_session::runtime().spawn(async move {
            let Ok(_slot) = slots.acquire().await else {
                return;
            };
            let progress = job.progress.clone();
            if progress.cancelled.load(Ordering::Relaxed) {
                progress.set(TransferState::Cancelled);
                return;
            }
            progress.set(if progress.paused.load(Ordering::Relaxed) {
                TransferState::Paused
            } else {
                TransferState::Running
            });
            match job.run().await {
                Ok(()) => progress.set(TransferState::Done),
                Err(e) if e.is::<Cancelled>() => progress.set(TransferState::Cancelled),
                Err(e) => progress.set(TransferState::Failed(format!("{e:#}"))),
            }
        });
    }

    fn find(&self, id: u64) -> Option<&Transfer> {
        self.transfers.iter().find(|t| t.id == id)
    }

    pub fn pause(&self, id: u64) {
        if let Some(t) = self.find(id)
            && !t.progress.state().is_finished()
        {
            t.progress.paused.store(true, Ordering::Relaxed);
            t.progress.set(TransferState::Paused);
        }
    }

    /// Continues a paused transfer, or retries a failed or cancelled one
    /// from where it stopped.
    pub fn resume(&self, id: u64) {
        let Some(t) = self.find(id) else { return };
        match t.progress.state() {
            TransferState::Paused => {
                t.progress.paused.store(false, Ordering::Relaxed);
                t.progress.set(TransferState::Running);
            }
            TransferState::Failed(_) | TransferState::Cancelled => {
                t.progress.paused.store(false, Ordering::Relaxed);
                t.progress.cancelled.store(false, Ordering::Relaxed);
                self.spawn(t, true);
            }
            _ => {}
        }
    }

    pub fn cancel(&self, id: u64) {
        if let Some(t) = self.find(id) {
            t.progress.cancelled.store(true, Ordering::Relaxed);
            if t.progress.state() == TransferState::Paused {
                t.progress.set(TransferState::Cancelled);
            }
        }
    }

    pub fn clear_finished(&mut self) {
        self.transfers.retain(|t| !t.progress.state().is_finished());
    }

    pub fn is_busy(&self) -> bool {
        self.transfers.iter().any(|t| {
            matches!(
                t.progress.state(),
                TransferState::Queued | TransferState::Running
            )
        })
    }

    pub fn items(&self) -> Vec<TransferInfo> {
        self.transfers
            .iter()
            .map(|t| TransferInfo {
                id: t.id,
                name: crate::fs::file_name(&t.remote).to_string(),
                direction: t.direction,
                done: t.progress.done.load(Ordering::Relaxed),
                total: t.progress.total.load(Ordering::Relaxed),
                state: t.progress.state(),
            })
            .collect()
    }
}

struct Job {
    remote: Remote,
    direction: Direction,
    local: PathBuf,
    remote_path: String,
    is_dir: bool,
    resume: bool,
    progress: Arc<Progress>,
}

/// One file to copy: local path, remote path, size of the source.
struct FileJob {
    local: PathBuf,
    remote: String,
    size: u64,
}

impl Job {
    async fn run(self) -> Result<()> {
        let (dirs, files) = self.plan().await?;
        let total = files.iter().map(|f| f.size).sum();
        self.progress.total.store(total, Ordering::Relaxed);
        self.progress.done.store(0, Ordering::Relaxed);

        for (local, remote) in dirs {
            match self.direction {
                Direction::Upload => {
                    if !self
                        .remote
                        .session()
                        .try_exists(&remote)
                        .await
                        .unwrap_or(false)
                    {
                        self.remote.mkdir(&remote).await?;
                    }
                }
                Direction::Download => tokio::fs::create_dir_all(&local).await?,
            }
        }
        for file in &files {
            self.progress.checkpoint().await?;
            match self.direction {
                Direction::Upload => self.upload_file(file).await?,
                Direction::Download => self.download_file(file).await?,
            }
        }
        Ok(())
    }

    /// Folders to create (parents first) and files to copy.
    async fn plan(&self) -> Result<(Vec<(PathBuf, String)>, Vec<FileJob>)> {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        if !self.is_dir {
            let size = match self.direction {
                Direction::Upload => tokio::fs::metadata(&self.local).await?.len(),
                Direction::Download => self.remote.size_of(&self.remote_path).await.unwrap_or(0),
            };
            files.push(FileJob {
                local: self.local.clone(),
                remote: self.remote_path.clone(),
                size,
            });
            return Ok((dirs, files));
        }

        let mut stack = vec![(self.local.clone(), self.remote_path.clone())];
        while let Some((local, remote)) = stack.pop() {
            dirs.push((local.clone(), remote.clone()));
            match self.direction {
                Direction::Upload => {
                    let mut read = tokio::fs::read_dir(&local).await?;
                    while let Some(entry) = read.next_entry().await? {
                        let meta = entry.metadata().await?;
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let pair = (entry.path(), remote_join(&remote, &name));
                        if meta.is_dir() {
                            stack.push(pair);
                        } else {
                            files.push(FileJob {
                                local: pair.0,
                                remote: pair.1,
                                size: meta.len(),
                            });
                        }
                    }
                }
                Direction::Download => {
                    for entry in self.remote.list(&remote).await? {
                        let pair = (local.join(&entry.name), remote_join(&remote, &entry.name));
                        if entry.is_dir {
                            stack.push(pair);
                        } else {
                            files.push(FileJob {
                                local: pair.0,
                                remote: pair.1,
                                size: entry.size,
                            });
                        }
                    }
                }
            }
        }
        Ok((dirs, files))
    }

    /// Where to start: on a retry, after what already arrived.
    fn start_offset(&self, existing: Option<u64>, size: u64) -> u64 {
        match existing {
            Some(existing) if self.resume && existing <= size => existing,
            _ => 0,
        }
    }

    async fn upload_file(&self, file: &FileJob) -> Result<()> {
        let existing = self.remote.size_of(&file.remote).await;
        let offset = self.start_offset(existing, file.size);
        self.progress.done.fetch_add(offset, Ordering::Relaxed);
        if offset == file.size && existing.is_some() && self.resume {
            return Ok(());
        }

        let mut source = tokio::fs::File::open(&file.local).await?;
        source.seek(std::io::SeekFrom::Start(offset)).await?;
        let mut flags = OpenFlags::WRITE | OpenFlags::CREATE;
        if offset == 0 {
            flags |= OpenFlags::TRUNCATE;
        }
        let mut target = self
            .remote
            .session()
            .open_with_flags(&file.remote, flags)
            .await?;
        target.seek(std::io::SeekFrom::Start(offset)).await?;

        let mut buf = vec![0; CHUNK];
        loop {
            self.progress.checkpoint().await?;
            let read = source.read(&mut buf).await?;
            if read == 0 {
                break;
            }
            target.write_all(&buf[..read]).await?;
            self.progress.done.fetch_add(read as u64, Ordering::Relaxed);
        }
        target.shutdown().await?;
        Ok(())
    }

    async fn download_file(&self, file: &FileJob) -> Result<()> {
        let existing = tokio::fs::metadata(&file.local).await.ok().map(|m| m.len());
        let offset = self.start_offset(existing, file.size);
        self.progress.done.fetch_add(offset, Ordering::Relaxed);
        if offset == file.size && existing.is_some() && self.resume {
            return Ok(());
        }

        let mut source = self.remote.session().open(&file.remote).await?;
        source.seek(std::io::SeekFrom::Start(offset)).await?;
        let mut target = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(offset == 0)
            .open(&file.local)
            .await?;
        target.seek(std::io::SeekFrom::Start(offset)).await?;

        let mut buf = vec![0; CHUNK];
        loop {
            self.progress.checkpoint().await?;
            let read = source.read(&mut buf).await?;
            if read == 0 {
                break;
            }
            target.write_all(&buf[..read]).await?;
            self.progress.done.fetch_add(read as u64, Ordering::Relaxed);
        }
        target.flush().await?;
        Ok(())
    }
}
