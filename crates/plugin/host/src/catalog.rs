//! The catalog on the Plugins page: fetching and caching the signed index,
//! and downloading a package that must match it.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use hexa_plugin_runtime::{
    CATALOG_KEY, CATALOG_URL, CatalogEntry, INDEX_MAX, Index, PACKAGE_MAX, sha256_hex, verify_index,
};

/// Fetches a URL, at most the given number of bytes; [`curl_download`] in
/// Hexa, a fake in tests.
pub type Downloader = Arc<dyn Fn(&str, usize) -> Result<Vec<u8>, String> + Send + Sync>;

/// How old the index may get before the Plugins page fetches it again.
pub const CATALOG_MAX_AGE: Duration = Duration::from_secs(60 * 60);

/// Where the catalog is in fetching its index.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogStatus {
    Idle,
    Loading,
    /// The last fetch failed; a cached index may still be shown.
    Failed(String),
}

/// What a download or fetch ended with, for the host to pass on.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogDone {
    /// A fresh index was checked and cached.
    Refreshed,
    /// The package for `id` matched the index and is at `path`.
    Ready { id: String, path: PathBuf },
    /// The package for `id` couldn't be downloaded or didn't match.
    Failed { id: String, error: String },
}

enum Finished {
    Index(Result<(Vec<u8>, String), String>),
    Package(String, Result<PathBuf, String>),
}

/// The catalog's state: the last good index, what is being fetched, and
/// the cache in `<data>/catalog`.
pub struct Catalog {
    dir: PathBuf,
    url: String,
    key: String,
    index: Option<Index>,
    status: CatalogStatus,
    checked: Option<Instant>,
    downloading: BTreeSet<String>,
    downloader: Downloader,
    done: (mpsc::Sender<Finished>, mpsc::Receiver<Finished>),
}

impl Catalog {
    /// Loads the cached index from `dir`, if it is there and still signed.
    pub fn new(dir: PathBuf) -> Catalog {
        // Packages left from an earlier run were installed or abandoned.
        let _ = std::fs::remove_dir_all(dir.join("downloads"));
        let mut catalog = Catalog {
            dir,
            url: CATALOG_URL.to_string(),
            key: CATALOG_KEY.to_string(),
            index: None,
            status: CatalogStatus::Idle,
            checked: None,
            downloading: BTreeSet::new(),
            downloader: Arc::new(curl_download),
            done: mpsc::channel(),
        };
        catalog.load_cache();
        catalog
    }

    /// Uses another index URL and key, for tests; the cache is read again.
    pub fn set_source(&mut self, url: &str, key: &str) {
        self.url = url.to_string();
        self.key = key.to_string();
        self.index = None;
        self.load_cache();
    }

    pub fn set_downloader(&mut self, downloader: Downloader) {
        self.downloader = downloader;
    }

    fn load_cache(&mut self) {
        let json = std::fs::read(self.dir.join("index.json"));
        let sig = std::fs::read_to_string(self.dir.join("index.json.sig"));
        if let (Ok(json), Ok(sig)) = (json, sig) {
            self.index = verify_index(&json, &sig, &self.key).ok();
        }
    }

    /// The last index that checked out, fresh or cached.
    pub fn index(&self) -> Option<&Index> {
        self.index.as_ref()
    }

    pub fn status(&self) -> &CatalogStatus {
        &self.status
    }

    pub fn is_downloading(&self, id: &str) -> bool {
        self.downloading.contains(id)
    }

    /// Fetches the index unless one is on its way.
    pub fn refresh(&mut self) {
        if self.status == CatalogStatus::Loading {
            return;
        }
        self.status = CatalogStatus::Loading;
        let (url, download, done) = (
            self.url.clone(),
            self.downloader.clone(),
            self.done.0.clone(),
        );
        std::thread::spawn(move || {
            let result = download(&url, INDEX_MAX).and_then(|json| {
                let sig = download(&format!("{url}.sig"), 1024)?;
                Ok((json, String::from_utf8_lossy(&sig).into_owned()))
            });
            let _ = done.send(Finished::Index(result));
        });
    }

    /// Fetches the index if it was never fetched in this run or is older
    /// than [`CATALOG_MAX_AGE`].
    pub fn refresh_if_stale(&mut self) {
        if self
            .checked
            .is_none_or(|at| at.elapsed() >= CATALOG_MAX_AGE)
        {
            self.refresh();
        }
    }

    /// Downloads the package the index lists for `id`.
    pub fn download(&mut self, id: &str) -> Result<(), String> {
        let entry = self
            .index
            .as_ref()
            .and_then(|i| i.entry(id))
            .cloned()
            .ok_or_else(|| format!("{id} isn't in the catalog"))?;
        if !self.downloading.insert(id.to_string()) {
            return Ok(());
        }
        let (folder, download, done) = (
            self.dir.join("downloads"),
            self.downloader.clone(),
            self.done.0.clone(),
        );
        std::thread::spawn(move || {
            let result = fetch_package(&entry, &folder, &download);
            let _ = done.send(Finished::Package(entry.id.clone(), result));
        });
        Ok(())
    }

    /// Takes what finished since the last call.
    pub fn poll(&mut self) -> Vec<CatalogDone> {
        let finished: Vec<Finished> = self.done.1.try_iter().collect();
        let mut out = Vec::new();
        for item in finished {
            match item {
                Finished::Index(result) => {
                    self.checked = Some(Instant::now());
                    match result.and_then(|(json, sig)| self.accept(&json, &sig)) {
                        Ok(()) => {
                            self.status = CatalogStatus::Idle;
                            out.push(CatalogDone::Refreshed);
                        }
                        Err(error) => self.status = CatalogStatus::Failed(error),
                    }
                }
                Finished::Package(id, result) => {
                    self.downloading.remove(&id);
                    out.push(match result {
                        Ok(path) => CatalogDone::Ready { id, path },
                        Err(error) => CatalogDone::Failed { id, error },
                    });
                }
            }
        }
        out
    }

    /// Checks a fetched index and keeps it, in memory and on disk.
    fn accept(&mut self, json: &[u8], sig: &str) -> Result<(), String> {
        let index = verify_index(json, sig, &self.key).map_err(|e| format!("{e:#}"))?;
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(self.dir.join("index.json"), json);
        let _ = std::fs::write(self.dir.join("index.json.sig"), sig);
        self.index = Some(index);
        Ok(())
    }
}

/// Downloads `entry`'s package into `folder` and checks its size and hash.
fn fetch_package(
    entry: &CatalogEntry,
    folder: &Path,
    download: &Downloader,
) -> Result<PathBuf, String> {
    let bytes = download(&entry.url, PACKAGE_MAX)?;
    if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha256 {
        return Err("the download doesn't match the catalog".into());
    }
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let path = folder.join(format!("{}-{}.hexa-plugin", entry.id, entry.version));
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Downloads `url` with the system curl, following redirects on https
/// only. More than `max` bytes fails.
pub fn curl_download(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let mut command = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    command
        .args([
            "-q",
            "-sSfL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "120",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // Keeps a console from flashing up for the download.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("curl is needed to download plugins: {e}"))?;
    let mut bytes = Vec::new();
    if let Some(out) = child.stdout.take() {
        out.take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
    }
    if bytes.len() > max {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the download is too big".into());
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr);
        let why = why.trim().trim_start_matches("curl: ");
        return Err(if why.is_empty() {
            "the download failed".to_string()
        } else {
            why.to_string()
        });
    }
    Ok(bytes)
}
