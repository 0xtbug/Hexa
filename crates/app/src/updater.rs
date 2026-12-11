//! App updates from the GitHub Releases of 0xtbug/Hexa: a check at startup
//! and every few hours, a manual check, and a download that installs the
//! build matching how Hexa was installed.
//!
//! HTTP goes through the system `curl` (part of Windows 10 and later, macOS
//! and every desktop Linux), so Hexa carries no TLS stack of its own.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::*;
use hexa_store::Store;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST_URL: &str = "https://api.github.com/repos/0xtbug/Hexa/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/0xtbug/Hexa/releases/latest";
const FIRST_CHECK: Duration = Duration::from_secs(10);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const PROGRESS_EVERY: Duration = Duration::from_millis(300);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// The file for this platform and package kind, when the release has one.
    pub asset: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// How this copy of Hexa was installed, which decides the file to fetch
/// and how to put it in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    /// Installed by the Inno Setup installer.
    WindowsSetup,
    /// The portable exe.
    WindowsPortable,
    AppImage,
    /// The binary from the .tar.gz.
    Tarball,
    Deb,
    /// Hexa.app from the .dmg or .zip.
    MacApp,
    /// A development build, or a layout Hexa does not recognise: it can
    /// check, and points to the release page.
    Unknown,
}

impl Package {
    fn detect() -> Self {
        let Ok(exe) = std::env::current_exe() else {
            return Self::Unknown;
        };
        let dir = exe.parent().unwrap_or(Path::new(""));
        if cfg!(windows) {
            let stem = exe
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if stem.contains("portable") || dir.join("data").is_dir() {
                Self::WindowsPortable
            } else if dir.join("unins000.exe").is_file() {
                Self::WindowsSetup
            } else {
                Self::Unknown
            }
        } else if cfg!(target_os = "linux") {
            if std::env::var_os("APPIMAGE").is_some() {
                Self::AppImage
            } else if exe.starts_with("/usr") {
                Self::Deb
            } else if dir.join("hexa.desktop").is_file() {
                Self::Tarball
            } else {
                Self::Unknown
            }
        } else if cfg!(target_os = "macos")
            && exe.to_string_lossy().contains(".app/Contents/MacOS/")
        {
            Self::MacApp
        } else {
            Self::Unknown
        }
    }

    /// The end of the release asset's name, e.g. `-windows-x64-setup.exe`.
    fn asset_suffix(self) -> Option<String> {
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            "x86" => "x86",
            _ => return None,
        };
        Some(match self {
            Self::WindowsSetup => format!("-windows-{arch}-setup.exe"),
            Self::WindowsPortable => format!("-windows-{arch}-portable.exe"),
            Self::AppImage => format!("-linux-{arch}.AppImage"),
            Self::Tarball => format!("-linux-{arch}.tar.gz"),
            Self::Deb => format!("-linux-{arch}.deb"),
            Self::MacApp => "-macos-universal.dmg".into(),
            Self::Unknown => return None,
        })
    }

    /// Hexa puts the new version in place itself; otherwise the download
    /// is opened for the user to install.
    pub fn installs_itself(self) -> bool {
        matches!(
            self,
            Self::WindowsSetup | Self::WindowsPortable | Self::AppImage | Self::Tarball
        )
    }
}

#[derive(Clone, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        done: u64,
        total: u64,
    },
    /// In place (or, on Windows, the installer waits): restart to use it.
    Ready(Release),
    /// A .deb or .dmg the user installs.
    Downloaded(Release, PathBuf),
    Failed(String),
}

struct Updater {
    store: Rc<Store>,
    package: Package,
    status: Status,
    /// The Windows installer to run once Hexa closes.
    pending_setup: Option<PathBuf>,
    /// The version the automatic check last announced, so it says it once.
    announced: Option<String>,
}

impl Global for Updater {}

/// One notification at a time: a newer one replaces it.
struct UpdateNotice;

pub fn init(store: Rc<Store>, cx: &mut App) {
    clean_up_leftovers();
    cx.set_global(Updater {
        store,
        package: Package::detect(),
        status: Status::Idle,
        pending_setup: None,
        announced: None,
    });
    cx.on_app_quit(|cx| {
        if let Some(setup) = cx.global_mut::<Updater>().pending_setup.take() {
            _ = run_setup(&setup, false);
        }
        async {}
    })
    .detach();
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(FIRST_CHECK).await;
        loop {
            if cx.update(|cx| hexa_settings::auto_check_updates(&cx.global::<Updater>().store)) {
                check(false, cx).await;
            }
            cx.background_executor().timer(CHECK_EVERY).await;
        }
    })
    .detach();
}

pub fn status(cx: &App) -> Status {
    cx.try_global::<Updater>()
        .map(|u| u.status.clone())
        .unwrap_or_default()
}

pub fn package(cx: &App) -> Package {
    cx.try_global::<Updater>()
        .map_or(Package::Unknown, |u| u.package)
}

/// "Check for updates": says what it found, even "up to date".
pub fn check_now(cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| check(true, cx).await)
        .detach();
}

/// Downloads and installs the version found by the last check.
pub fn install(cx: &mut App) {
    let Status::Available(release) = status(cx) else {
        return;
    };
    if release.asset.is_none() {
        cx.open_url(&release.page);
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| download(release, true, cx).await)
        .detach();
}

/// Opens the downloaded .deb or .dmg.
pub fn open_download(cx: &mut App) {
    if let Status::Downloaded(_, path) = status(cx) {
        cx.open_with_system(&path);
    }
}

/// Restarts into the installed version.
pub fn restart(cx: &mut App) {
    let package = package(cx);
    if package == Package::WindowsSetup {
        let Some(setup) = cx.global_mut::<Updater>().pending_setup.take() else {
            return;
        };
        match run_setup(&setup, true) {
            Ok(()) => cx.quit(),
            Err(err) => {
                cx.global_mut::<Updater>().pending_setup = Some(setup);
                notify(Notification::error(format!("{err:#}")), cx);
            }
        }
        return;
    }
    let path = match package {
        Package::AppImage => std::env::var_os("APPIMAGE").map(PathBuf::from),
        _ => std::env::current_exe().ok(),
    };
    if let Some(path) = path {
        cx.set_restart_path(path);
    }
    cx.restart();
}

fn set_status(status: Status, cx: &mut App) {
    cx.global_mut::<Updater>().status = status;
    cx.refresh_windows();
}

fn notify(notification: Notification, cx: &mut App) {
    let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
        return;
    };
    let notification = notification.id::<UpdateNotice>();
    _ = window.update(cx, |_, window, cx| {
        window.push_notification(notification, cx)
    });
}

async fn check(manual: bool, cx: &mut AsyncApp) {
    let package = cx.update(|cx| {
        let updater = cx.global::<Updater>();
        match &updater.status {
            Status::Checking | Status::Downloading { .. } => None,
            _ => Some(updater.package),
        }
    });
    let Some(package) = package else {
        return;
    };
    // An update already waiting: repeat what to do with it.
    let waiting = cx.update(|cx| match status(cx) {
        Status::Ready(release) => {
            if manual {
                notify_ready(&release, cx);
            }
            true
        }
        Status::Downloaded(release, _) => {
            if manual {
                notify_downloaded(&release, cx);
            }
            true
        }
        _ => false,
    });
    if waiting {
        return;
    }

    cx.update(|cx| set_status(Status::Checking, cx));
    let result = blocking(move || fetch_latest(package)).await;
    match result {
        Err(err) => cx.update(|cx| {
            let text = format!("{err:#}");
            set_status(Status::Failed(text.clone()), cx);
            if manual {
                notify(
                    Notification::error(text).title(hexa_i18n::t(
                        "Could not check for updates",
                        "Gagal mengecek pembaruan",
                    )),
                    cx,
                );
            }
        }),
        Ok(ref release) if !is_newer(&release.version, CURRENT) => cx.update(|cx| {
            set_status(Status::UpToDate, cx);
            if manual {
                notify(
                    Notification::success(hexa_i18n::tf!(
                        "Hexa {CURRENT} is the latest version.",
                        "Hexa {CURRENT} sudah versi terbaru."
                    )),
                    cx,
                );
            }
        }),
        Ok(release) => {
            let auto_install = cx.update(|cx| {
                set_status(Status::Available(release.clone()), cx);
                let updater = cx.global::<Updater>();
                !manual
                    && release.asset.is_some()
                    && updater.package != Package::Unknown
                    && hexa_settings::auto_install_updates(&updater.store)
            });
            if auto_install {
                download(release, false, cx).await;
            } else {
                cx.update(|cx| {
                    let updater = cx.global_mut::<Updater>();
                    if manual || updater.announced.as_deref() != Some(release.version.as_str()) {
                        updater.announced = Some(release.version.clone());
                        notify_available(&release, cx);
                    }
                });
            }
        }
    }
}

async fn download(release: Release, manual: bool, cx: &mut AsyncApp) {
    let Some(asset) = release.asset.clone() else {
        return;
    };
    let package = cx.update(|cx| {
        if matches!(status(cx), Status::Downloading { .. } | Status::Ready(_)) {
            return None;
        }
        set_status(
            Status::Downloading {
                release: release.clone(),
                done: 0,
                total: asset.size,
            },
            cx,
        );
        Some(package(cx))
    });
    let Some(package) = package else {
        return;
    };
    let dir = update_dir();
    let file = dir.join(&asset.name);

    let (tx, mut rx) = futures::channel::oneshot::channel();
    {
        let (url, file, size) = (asset.url.clone(), file.clone(), asset.size);
        std::thread::spawn(move || {
            let result = std::fs::create_dir_all(&dir)
                .with_context(|| format!("cannot create {}", dir.display()))
                .and_then(|()| curl_download(&url, &file, size));
            _ = tx.send(result);
        });
    }
    let fetched = loop {
        match rx.try_recv() {
            Ok(Some(result)) => break result,
            Ok(None) => {}
            Err(_) => break Err(anyhow!("the download stopped")),
        }
        cx.background_executor().timer(PROGRESS_EVERY).await;
        let done = std::fs::metadata(&file).map_or(0, |m| m.len());
        cx.update(|cx| {
            if let Status::Downloading { done: shown, .. } = &mut cx.global_mut::<Updater>().status
            {
                *shown = done;
            }
            cx.refresh_windows();
        });
    };

    let installed = match fetched {
        Err(err) => Err(err),
        Ok(()) => match package {
            Package::WindowsSetup => Ok(()),
            Package::WindowsPortable | Package::AppImage | Package::Tarball => {
                let file = file.clone();
                blocking(move || install_in_place(package, &file)).await
            }
            _ => Ok(()),
        },
    };
    cx.update(|cx| match installed {
        Err(err) => {
            let text = format!("{err:#}");
            set_status(Status::Failed(text.clone()), cx);
            let page = release.page.clone();
            notify(
                Notification::error(text)
                    .title(hexa_i18n::t(
                        "Could not install the update",
                        "Gagal memasang pembaruan",
                    ))
                    .action(move |_, _, cx| {
                        let page = page.clone();
                        Button::new("update-page")
                            .label(hexa_i18n::t("Download page", "Halaman unduhan"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.open_url(&page);
                                this.dismiss(window, cx);
                            }))
                    }),
                cx,
            );
        }
        Ok(()) if package.installs_itself() => {
            if package == Package::WindowsSetup {
                cx.global_mut::<Updater>().pending_setup = Some(file);
            }
            set_status(Status::Ready(release.clone()), cx);
            notify_ready(&release, cx);
        }
        Ok(()) => {
            set_status(Status::Downloaded(release.clone(), file.clone()), cx);
            if manual {
                cx.open_with_system(&file);
            }
            notify_downloaded(&release, cx);
        }
    });
}

fn notify_available(release: &Release, cx: &mut App) {
    let version = release.version.clone();
    let can_install = release.asset.is_some() && package(cx) != Package::Unknown;
    let page = release.page.clone();
    notify(
        Notification::info(hexa_i18n::tf!(
            "Hexa {version} is available. You have {CURRENT}.",
            "Hexa {version} sudah tersedia. Versi kamu {CURRENT}."
        ))
        .title(hexa_i18n::t("Update available", "Pembaruan tersedia"))
        .icon(IconName::CircleArrowUp)
        .action(move |_, _, cx| {
            if can_install {
                Button::new("update-install")
                    .primary()
                    .icon(IconName::Download)
                    .label(hexa_i18n::t("Download and install", "Unduh dan pasang"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        install(cx);
                        this.dismiss(window, cx);
                    }))
            } else {
                let page = page.clone();
                Button::new("update-page")
                    .primary()
                    .icon(IconName::ExternalLink)
                    .label(hexa_i18n::t("Download page", "Halaman unduhan"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.open_url(&page);
                        this.dismiss(window, cx);
                    }))
            }
        }),
        cx,
    );
}

fn notify_ready(release: &Release, cx: &mut App) {
    let version = &release.version;
    let message = if package(cx) == Package::WindowsSetup {
        hexa_i18n::tf!(
            "Hexa {version} is ready to install. Restart now, or it installs when you close Hexa.",
            "Hexa {version} siap dipasang. Buka ulang sekarang, atau pembaruan dipasang saat Hexa ditutup."
        )
    } else {
        hexa_i18n::tf!(
            "Hexa {version} is installed. Restart to use it.",
            "Hexa {version} sudah terpasang. Buka ulang untuk memakainya."
        )
    };
    notify(
        Notification::success(message)
            .title(hexa_i18n::t("Update ready", "Pembaruan siap"))
            .action(|_, _, cx| {
                Button::new("update-restart")
                    .primary()
                    .icon(IconName::RefreshCw)
                    .label(hexa_i18n::t("Restart now", "Buka ulang sekarang"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismiss(window, cx);
                        restart(cx);
                    }))
            }),
        cx,
    );
}

fn notify_downloaded(release: &Release, cx: &mut App) {
    let version = &release.version;
    notify(
        Notification::success(hexa_i18n::tf!(
            "Hexa {version} is downloaded. Open it to install, then restart Hexa.",
            "Hexa {version} sudah diunduh. Buka file-nya untuk memasang, lalu buka ulang Hexa."
        ))
        .title(hexa_i18n::t("Update downloaded", "Pembaruan diunduh"))
        .action(|_, _, cx| {
            Button::new("update-open")
                .primary()
                .icon(IconName::FolderOpen)
                .label(hexa_i18n::t("Open installer", "Buka installer"))
                .on_click(cx.listener(|this, _, window, cx| {
                    open_download(cx);
                    this.dismiss(window, cx);
                }))
        }),
        cx,
    );
}

/// Runs `f` on its own thread, so curl and file copies never block the UI.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || _ = tx.send(f()));
    rx.await.map_err(|_| anyhow!("the update check stopped"))?
}

fn update_dir() -> PathBuf {
    std::env::temp_dir().join("hexa-update")
}

/// Files the last update left: its downloads, and on Windows the exe it
/// replaced (a running exe can be renamed but not deleted).
fn clean_up_leftovers() {
    _ = std::fs::remove_dir_all(update_dir());
    if let Ok(exe) = std::env::current_exe() {
        _ = std::fs::remove_file(with_suffix(&exe, ".old"));
    }
}

fn curl() -> Command {
    let mut command = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    command.stdin(Stdio::null());
    no_window(&mut command);
    command
}

/// Keeps Windows from flashing a console for a helper process.
fn no_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn curl_failed(output: &std::process::Output) -> anyhow::Error {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let text = stderr.trim();
    if text.is_empty() {
        anyhow!("curl exited with {}", output.status)
    } else {
        anyhow!("{text}")
    }
}

fn fetch_latest(package: Package) -> Result<Release> {
    let suffix = package.asset_suffix();
    match fetch_json() {
        Ok(json) => parse_release(&json, suffix.as_deref()),
        // The API allows 60 calls an hour per address without a token;
        // the release page redirect has no such limit.
        Err(err)
            if format!("{err:#}").contains("error: 403")
                || format!("{err:#}").contains("error: 429") =>
        {
            let tag = fetch_latest_tag().context(err)?;
            Ok(release_from_tag(&tag, suffix.as_deref()))
        }
        Err(err) => Err(err),
    }
}

fn fetch_json() -> Result<serde_json::Value> {
    let output = curl()
        .args([
            "-fsSL",
            "--max-time",
            "30",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
        ])
        .arg(format!("User-Agent: Hexa/{CURRENT}"))
        .arg(LATEST_URL)
        .output()
        .context(hexa_i18n::t(
            "curl is needed to check for updates",
            "curl dibutuhkan untuk mengecek pembaruan",
        ))?;
    if !output.status.success() {
        return Err(curl_failed(&output));
    }
    serde_json::from_slice(&output.stdout).context("GitHub sent an unreadable answer")
}

/// The latest tag, read from where the release page redirects.
fn fetch_latest_tag() -> Result<String> {
    let output = curl()
        .args([
            "-fsS",
            "--max-time",
            "30",
            "-o",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
            "-w",
            "%{redirect_url}",
        ])
        .arg(RELEASES_PAGE)
        .output()
        .context(hexa_i18n::t(
            "curl is needed to check for updates",
            "curl dibutuhkan untuk mengecek pembaruan",
        ))?;
    if !output.status.success() {
        return Err(curl_failed(&output));
    }
    let target = String::from_utf8_lossy(&output.stdout);
    target
        .trim()
        .rsplit_once("/releases/tag/")
        .map(|(_, tag)| tag.to_owned())
        .filter(|tag| !tag.is_empty())
        .context("GitHub did not say which release is the latest")
}

/// A release known only by its tag: the asset follows the release
/// workflow's naming, and its size is not known.
fn release_from_tag(tag: &str, suffix: Option<&str>) -> Release {
    const REPOSITORY: &str = "https://github.com/0xtbug/Hexa";
    Release {
        version: tag.trim_start_matches('v').to_owned(),
        page: format!("{REPOSITORY}/releases/tag/{tag}"),
        asset: suffix.map(|suffix| {
            let name = format!("hexa-{tag}{suffix}");
            Asset {
                url: format!("{REPOSITORY}/releases/download/{tag}/{name}"),
                name,
                size: 0,
            }
        }),
    }
}

fn parse_release(json: &serde_json::Value, suffix: Option<&str>) -> Result<Release> {
    let tag = json["tag_name"]
        .as_str()
        .context("the release has no tag")?;
    let asset = suffix.and_then(|suffix| {
        json["assets"].as_array()?.iter().find_map(|asset| {
            let name = asset["name"].as_str()?;
            if !(name.starts_with("hexa-") && name.ends_with(suffix)) {
                return None;
            }
            Some(Asset {
                name: name.to_owned(),
                url: asset["browser_download_url"].as_str()?.to_owned(),
                size: asset["size"].as_u64().unwrap_or(0),
            })
        })
    });
    Ok(Release {
        version: tag.trim_start_matches('v').to_owned(),
        page: json["html_url"]
            .as_str()
            .unwrap_or(RELEASES_PAGE)
            .to_owned(),
        asset,
    })
}

fn curl_download(url: &str, file: &Path, size: u64) -> Result<()> {
    let output = curl()
        .args(["-fsSL", "--retry", "2", "--connect-timeout", "30", "-o"])
        .arg(file)
        .arg(url)
        .output()
        .context(hexa_i18n::t(
            "curl is needed to download updates",
            "curl dibutuhkan untuk mengunduh pembaruan",
        ))?;
    if !output.status.success() {
        _ = std::fs::remove_file(file);
        return Err(curl_failed(&output));
    }
    let got = std::fs::metadata(file)?.len();
    if size != 0 && got != size {
        _ = std::fs::remove_file(file);
        bail!("the download is incomplete ({got} of {size} bytes)");
    }
    Ok(())
}

/// `version` is newer than `current` (both like `1.2.3` or `1.2.3-beta`).
pub fn is_newer(version: &str, current: &str) -> bool {
    fn split(v: &str) -> ([u64; 3], bool) {
        let v = v.trim().trim_start_matches('v');
        let (numbers, pre) = match v.split_once(['-', '+']) {
            Some((n, rest)) => (n, v[n.len()..].starts_with('-') && !rest.is_empty()),
            None => (v, false),
        };
        let mut parts = [0; 3];
        for (slot, part) in parts.iter_mut().zip(numbers.split('.')) {
            *slot = part.parse().unwrap_or(0);
        }
        (parts, pre)
    }
    let (new, new_pre) = split(version);
    let (old, old_pre) = split(current);
    match new.cmp(&old) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => old_pre && !new_pre,
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Swaps the running binary (portable exe, AppImage, tarball) for the new one.
fn install_in_place(package: Package, file: &Path) -> Result<()> {
    let target = match package {
        Package::AppImage => {
            PathBuf::from(std::env::var_os("APPIMAGE").context("APPIMAGE is not set")?)
        }
        _ => std::env::current_exe()?,
    };
    let new_binary = if package == Package::Tarball {
        extract_tarball(file)?
    } else {
        file.to_path_buf()
    };

    let staged = with_suffix(&target, ".new");
    std::fs::copy(&new_binary, &staged).with_context(|| {
        hexa_i18n::tf!(
            "cannot write to {}",
            "tidak bisa menulis ke {}",
            target.parent().unwrap_or(&target).display()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    // Windows keeps a running exe from being replaced but lets it be
    // renamed; the old one is removed at the next start.
    #[cfg(windows)]
    {
        let old = with_suffix(&target, ".old");
        _ = std::fs::remove_file(&old);
        std::fs::rename(&target, &old)?;
        if let Err(err) = std::fs::rename(&staged, &target) {
            _ = std::fs::rename(&old, &target);
            return Err(err.into());
        }
    }
    #[cfg(not(windows))]
    std::fs::rename(&staged, &target)?;
    Ok(())
}

/// Unpacks `hexa-vX-linux-ARCH.tar.gz` and returns its `hexa` binary.
fn extract_tarball(file: &Path) -> Result<PathBuf> {
    let dir = update_dir().join("unpacked");
    _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let mut command = Command::new("tar");
    command
        .arg("-xzf")
        .arg(file)
        .arg("-C")
        .arg(&dir)
        .stdin(Stdio::null());
    let output = command
        .output()
        .context("tar is needed to unpack the update")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    std::fs::read_dir(&dir)?
        .flatten()
        .map(|entry| entry.path().join("hexa"))
        .find(|binary| binary.is_file())
        .context("the archive has no hexa binary")
}

/// Starts the Inno Setup installer once this process has exited, quietly,
/// for the same scope (this user or all users) Hexa was installed for.
fn run_setup(setup: &Path, relaunch: bool) -> Result<()> {
    fn quote(path: &Path) -> String {
        format!("'{}'", path.display().to_string().replace('\'', "''"))
    }
    let exe = std::env::current_exe()?;
    let per_user = std::env::var_os("LOCALAPPDATA").is_some_and(|local| exe.starts_with(local));
    let scope = if per_user {
        "/CURRENTUSER"
    } else {
        "/ALLUSERS"
    };
    let mut script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\r\n\
         Wait-Process -Id {pid} -Timeout 60\r\n\
         Start-Process -FilePath {setup} -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-','{scope}' -Wait\r\n",
        pid = std::process::id(),
        setup = quote(setup),
    );
    if relaunch {
        script.push_str(&format!("Start-Process -FilePath {}\r\n", quote(&exe)));
    }
    let path = update_dir().join("install.ps1");
    std::fs::write(&path, script)?;
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut command);
    command.spawn().context("cannot start the installer")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings GPUI's own `test` attribute in.
    use super::{
        CURRENT, Package, fetch_json, fetch_latest, fetch_latest_tag, is_newer, parse_release,
        release_from_tag,
    };

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.1.1", "0.1.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(is_newer("0.1.0", "0.1.0-beta"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0-beta", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn picks_the_asset_for_the_package() {
        let json = serde_json::json!({
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/0xtbug/Hexa/releases/tag/v0.2.0",
            "assets": [
                { "name": "hexa-v0.2.0-windows-x64-portable.exe", "browser_download_url": "https://x/p.exe", "size": 3 },
                { "name": "hexa-v0.2.0-windows-x64-setup.exe", "browser_download_url": "https://x/s.exe", "size": 2 },
                { "name": "hexa-v0.2.0-linux-arm64.tar.gz", "browser_download_url": "https://x/a.tgz", "size": 1 },
            ],
        });
        let release = parse_release(&json, Some("-windows-x64-setup.exe")).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.asset.unwrap().url, "https://x/s.exe");
        let release = parse_release(&json, Some("-linux-x64.tar.gz")).unwrap();
        assert!(release.asset.is_none());
        assert!(parse_release(&serde_json::json!({}), None).is_err());
    }

    /// Asks GitHub for real: `cargo test -p hexa updater -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn checks_the_real_latest_release() {
        let kinds = [
            Package::WindowsSetup,
            Package::WindowsPortable,
            Package::AppImage,
            Package::Tarball,
            Package::Deb,
            Package::MacApp,
        ];
        // The tag route works whatever the API's hourly limit says.
        let tag = fetch_latest_tag().unwrap();
        let from_tag: Vec<_> = kinds
            .iter()
            .map(|k| release_from_tag(&tag, k.asset_suffix().as_deref()))
            .collect();
        match fetch_json() {
            Ok(json) => {
                for (kind, guessed) in kinds.iter().zip(&from_tag) {
                    let release = parse_release(&json, kind.asset_suffix().as_deref()).unwrap();
                    let asset = release
                        .asset
                        .as_ref()
                        .expect("an asset for every package kind");
                    println!("{kind:?}: {} ({} bytes)", asset.name, asset.size);
                    assert_eq!(release.version, guessed.version);
                    assert_eq!(
                        asset.url,
                        guessed.asset.as_ref().unwrap().url,
                        "the tag route finds the same file"
                    );
                }
            }
            Err(err) => println!("API unavailable ({err:#}); checked the tag route only"),
        }
        let release = fetch_latest(Package::WindowsSetup).unwrap();
        let verdict = if is_newer(&release.version, CURRENT) {
            "update available"
        } else {
            "up to date"
        };
        println!("latest {} vs running {CURRENT}: {verdict}", release.version);
        println!(
            "as 0.0.1: {}",
            if is_newer(&release.version, "0.0.1") {
                "update available"
            } else {
                "up to date"
            }
        );
        assert!(
            is_newer(&release.version, "0.0.1"),
            "an older build sees an update"
        );
    }
}
