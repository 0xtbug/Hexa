//! The catalog on the Plugins page: fetching and caching the signed index,
//! and downloading packages and pages that must match it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use hexa_plugin_runtime::{
    CATALOG_KEY, CATALOG_URL, CatalogEntry, CatalogPage, INDEX_MAX, Index, PACKAGE_MAX,
    PAGE_CHANGELOG, PAGE_MAX, PAGE_README, PAGE_SCREENSHOTS, PAGE_TEXT_MAX, SCREENSHOTS_MAX,
    sha256_hex, valid_page_file, verify_index,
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

/// What a plugin's page shows, unpacked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageFiles {
    /// Markdown; empty when the page has none.
    pub readme: String,
    pub changelog: String,
    /// Picture files, in the order to show them.
    pub screenshots: Vec<PathBuf>,
}

/// A page being fetched, or how that ended.
#[derive(Clone, Debug, PartialEq)]
pub enum PageState {
    Loading,
    Ready(Arc<PageFiles>),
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
    /// A page is there to show, or couldn't be fetched.
    Page,
}

enum Finished {
    Index(Result<(Vec<u8>, String), String>),
    Package(String, Result<PathBuf, String>),
    /// By the page file's hash.
    Page(String, Result<PageFiles, String>),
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
    /// Pages asked for in this run, by their file's hash.
    pages: BTreeMap<String, PageState>,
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
            pages: BTreeMap::new(),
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

    /// The page of `id`, once [`Self::load_page`] was called for it.
    pub fn page(&self, id: &str) -> Option<&PageState> {
        let page = self.index.as_ref()?.entry(id)?.page.as_ref()?;
        self.pages.get(&page.sha256)
    }

    /// Reads the page of `id` from the cache, or fetches it. A page that
    /// failed is tried again.
    pub fn load_page(&mut self, id: &str) {
        let Some(page) = self
            .index
            .as_ref()
            .and_then(|i| i.entry(id))
            .and_then(|e| e.page.clone())
        else {
            return;
        };
        if matches!(
            self.pages.get(&page.sha256),
            Some(PageState::Loading | PageState::Ready(_))
        ) {
            return;
        }
        self.pages.insert(page.sha256.clone(), PageState::Loading);
        let (folder, download, done) = (
            self.dir.join("pages"),
            self.downloader.clone(),
            self.done.0.clone(),
        );
        std::thread::spawn(move || {
            let result = fetch_page(&page, &folder, &download);
            let _ = done.send(Finished::Page(page.sha256, result));
        });
    }

    fn updates_dir(&self) -> PathBuf {
        self.dir.join("updates")
    }

    fn update_file(&self, id: &str) -> PathBuf {
        self.updates_dir().join(format!("{id}.hexa-plugin"))
    }

    /// Keeps a downloaded package of `id` to install when Hexa next starts.
    pub fn keep_update(&self, id: &str, package: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(self.updates_dir())?;
        std::fs::rename(package, self.update_file(id))
    }

    /// The package kept for `id`, if it is still the one the index lists.
    pub fn kept_update(&self, id: &str) -> Option<PathBuf> {
        let entry = self.index.as_ref()?.entry(id)?;
        let path = self.update_file(id);
        // The size first: it saves reading most outdated files.
        if std::fs::metadata(&path).ok()?.len() != entry.size {
            return None;
        }
        (sha256_hex(&std::fs::read(&path).ok()?) == entry.sha256).then_some(path)
    }

    pub fn drop_update(&self, id: &str) {
        let _ = std::fs::remove_file(self.update_file(id));
    }

    /// Forgets every kept update.
    pub fn drop_updates(&self) {
        let _ = std::fs::remove_dir_all(self.updates_dir());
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
                Finished::Page(hash, result) => {
                    self.pages.insert(
                        hash,
                        match result {
                            Ok(files) => PageState::Ready(Arc::new(files)),
                            Err(error) => PageState::Failed(error),
                        },
                    );
                    out.push(CatalogDone::Page);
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
        self.drop_old_pages();
        Ok(())
    }

    /// Deletes cached pages the index no longer lists.
    fn drop_old_pages(&self) {
        let listed: BTreeSet<&str> = self
            .index
            .iter()
            .flat_map(|i| &i.plugins)
            .filter_map(|e| Some(e.page.as_ref()?.sha256.as_str()))
            .collect();
        let folders = std::fs::read_dir(self.dir.join("pages"));
        for folder in folders.into_iter().flatten().flatten() {
            let name = folder.file_name().to_string_lossy().into_owned();
            if name.len() == 64 && !listed.contains(name.as_str()) {
                let _ = std::fs::remove_dir_all(folder.path());
            }
        }
    }
}

/// Reads `page` from its folder in `pages`, downloading it first if it
/// isn't there.
fn fetch_page(
    page: &CatalogPage,
    pages: &Path,
    download: &Downloader,
) -> Result<PageFiles, String> {
    let folder = pages.join(&page.sha256);
    if !folder.is_dir() {
        let bytes = download(&page.url, PAGE_MAX)?;
        if bytes.len() as u64 != page.size || sha256_hex(&bytes) != page.sha256 {
            return Err("the page doesn't match the catalog".into());
        }
        // Renamed when complete, so a folder with the hash's name is whole.
        let partial = pages.join(format!(".{}", page.sha256));
        let _ = std::fs::remove_dir_all(&partial);
        unpack_page(&bytes, &partial).map_err(|e| format!("reading the page: {e}"))?;
        std::fs::rename(&partial, &folder).map_err(|e| e.to_string())?;
    }
    let text = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_default();
    let pictures = std::fs::read_dir(folder.join(PAGE_SCREENSHOTS));
    let mut screenshots: Vec<PathBuf> = pictures
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    screenshots.sort();
    Ok(PageFiles {
        readme: text(PAGE_README),
        changelog: text(PAGE_CHANGELOG),
        screenshots,
    })
}

/// Unpacks the files a page may hold into `folder`; anything else in the
/// zip is an error.
fn unpack_page(bytes: &[u8], folder: &Path) -> anyhow::Result<()> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    anyhow::ensure!(zip.len() <= SCREENSHOTS_MAX + 2, "it holds too many files");
    std::fs::create_dir_all(folder.join(PAGE_SCREENSHOTS))?;
    let mut left = PAGE_MAX as u64;
    for ix in 0..zip.len() {
        let mut entry = zip.by_index(ix)?;
        let name = entry.name().to_string();
        anyhow::ensure!(valid_page_file(&name), "it holds {name:?}");
        let most = if name.starts_with(PAGE_SCREENSHOTS) {
            left
        } else {
            left.min(PAGE_TEXT_MAX as u64)
        };
        let mut content = Vec::new();
        entry.by_ref().take(most + 1).read_to_end(&mut content)?;
        anyhow::ensure!(content.len() as u64 <= most, "{name} is too big");
        left -= content.len() as u64;
        std::fs::write(folder.join(&name), content)?;
    }
    Ok(())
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
