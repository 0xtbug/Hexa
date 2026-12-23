//! The About tab: the logo, the version, where Hexa keeps its data, and
//! links to the source.

use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::updater::{self, Package, Status};

/// The app logo, served by [`crate::icons::AppAssets`].
pub const LOGO: &str = "brand/hexa.png";
pub const LOGO_PNG: &[u8] = include_bytes!("../../../packaging/hexa.png");

const REPOSITORY: &str = "https://github.com/0xtbug/Hexa";
const ISSUES: &str = "https://github.com/0xtbug/Hexa/issues";

pub fn render(cx: &mut App) -> AnyElement {
    let theme = cx.theme().clone();
    let data_dir = hexa_store::data_dir().ok();

    let row = |icon: IconName, label: &'static str, value: SharedString| {
        h_flex()
            .gap_3()
            .px_4()
            .py_3()
            .items_center()
            .child(Icon::new(icon).small().text_color(theme.muted_foreground))
            .child(
                div()
                    .w(rems(8.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(div().flex_1().min_w_0().text_sm().truncate().child(value))
    };
    let divider = || div().h_px().bg(theme.border);

    let platform: SharedString = format!("{} · {}", os_name(), std::env::consts::ARCH).into();
    let folder: SharedString = data_dir
        .as_ref()
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| hexa_i18n::t("Not available", "Tidak tersedia").to_string())
        .into();

    let details = v_flex()
        .w(rems(32.))
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .child(row(
            IconName::Info,
            hexa_i18n::t("Version", "Versi"),
            env!("CARGO_PKG_VERSION").into(),
        ))
        .child(divider())
        .child(row(
            IconName::Cpu,
            hexa_i18n::t("Platform", "Platform"),
            platform,
        ))
        .child(divider())
        .child(row(
            IconName::Scale,
            hexa_i18n::t("License", "Lisensi"),
            "Apache-2.0".into(),
        ))
        .child(divider())
        .child(row(
            IconName::FolderOpen,
            hexa_i18n::t("Data folder", "Folder data"),
            folder,
        ))
        .child(divider())
        .child(update_row(cx));

    let links = h_flex()
        .gap_2()
        .child(
            Button::new("about-source")
                .outline()
                .icon(IconName::Github)
                .label(hexa_i18n::t("Source code", "Kode sumber"))
                .on_click(|_, _, cx| cx.open_url(REPOSITORY)),
        )
        .child(
            Button::new("about-issues")
                .outline()
                .icon(IconName::Bug)
                .label(hexa_i18n::t("Report an issue", "Laporkan masalah"))
                .on_click(|_, _, cx| cx.open_url(ISSUES)),
        )
        .when_some(data_dir, |this, dir| {
            this.child(
                Button::new("about-data")
                    .outline()
                    .icon(IconName::FolderOpen)
                    .label(hexa_i18n::t("Open data folder", "Buka folder data"))
                    .on_click(move |_, _, cx| cx.open_with_system(&dir)),
            )
        });

    v_flex()
        .id("about-page")
        .size_full()
        .overflow_y_scroll()
        .items_center()
        .justify_center()
        .gap_6()
        .p_8()
        .bg(theme.background)
        .child(img(LOGO).size(rems(6.)))
        .child(
            v_flex()
                .items_center()
                .gap_1()
                .child(div().text_3xl().font_weight(FontWeight::BOLD).child("Hexa"))
                .child(div().text_color(theme.muted_foreground).child(hexa_i18n::t(
                    "SSH, SFTP, and port forwarding for Windows, macOS, and Linux.",
                    "SSH, SFTP, dan port forwarding untuk Windows, macOS, dan Linux.",
                ))),
        )
        .child(details)
        .child(links)
        .into_any_element()
}

/// The update status, and the one thing to do next.
fn update_row(cx: &mut App) -> impl IntoElement {
    let theme = cx.theme().clone();
    let status = updater::status(cx);
    let (text, failed): (SharedString, bool) = match &status {
        Status::Idle => (hexa_i18n::t("Not checked yet", "Belum dicek").into(), false),
        Status::Checking => (hexa_i18n::t("Checking…", "Mengecek…").into(), false),
        Status::UpToDate => (
            hexa_i18n::t("Up to date", "Sudah versi terbaru").into(),
            false,
        ),
        Status::Available(release) => (
            hexa_i18n::tf!(
                "Version {} is available",
                "Versi {} sudah tersedia",
                release.version
            )
            .into(),
            false,
        ),
        Status::Downloading {
            release,
            done,
            total,
        } => {
            let percent = (*done * 100).checked_div(*total).unwrap_or(0).min(100);
            (
                hexa_i18n::tf!(
                    "Downloading {}… {percent}%",
                    "Mengunduh {}… {percent}%",
                    release.version
                )
                .into(),
                false,
            )
        }
        Status::Ready(release) if updater::package(cx) == Package::WindowsSetup => (
            hexa_i18n::tf!(
                "Version {} is ready to install",
                "Versi {} siap dipasang",
                release.version
            )
            .into(),
            false,
        ),
        Status::Ready(release) => (
            hexa_i18n::tf!(
                "Version {} is installed",
                "Versi {} sudah terpasang",
                release.version
            )
            .into(),
            false,
        ),
        Status::Downloaded(release, _) => (
            hexa_i18n::tf!(
                "Version {} is downloaded",
                "Versi {} sudah diunduh",
                release.version
            )
            .into(),
            false,
        ),
        Status::Failed(err) => (err.clone().into(), true),
    };

    let button = match &status {
        Status::Available(release)
            if release.asset.is_none() || updater::package(cx) == Package::Unknown =>
        {
            let page = release.page.clone();
            Button::new("about-update")
                .small()
                .primary()
                .icon(IconName::ExternalLink)
                .label(hexa_i18n::t("Download page", "Halaman unduhan"))
                .on_click(move |_, _, cx| cx.open_url(&page))
        }
        Status::Available(_) => Button::new("about-update")
            .small()
            .primary()
            .icon(IconName::Download)
            .label(hexa_i18n::t("Download and install", "Unduh dan pasang"))
            .on_click(|_, _, cx| updater::install(cx)),
        Status::Ready(_) => Button::new("about-update")
            .small()
            .primary()
            .icon(IconName::RefreshCw)
            .label(hexa_i18n::t("Restart now", "Buka ulang sekarang"))
            .on_click(|_, _, cx| updater::restart(cx)),
        Status::Downloaded(..) => Button::new("about-update")
            .small()
            .primary()
            .icon(IconName::FolderOpen)
            .label(hexa_i18n::t("Open installer", "Buka installer"))
            .on_click(|_, _, cx| updater::open_download(cx)),
        Status::Checking | Status::Downloading { .. } => Button::new("about-update")
            .small()
            .outline()
            .icon(IconName::RefreshCw)
            .label(hexa_i18n::t("Check for updates", "Cek pembaruan"))
            .disabled(true),
        Status::Idle | Status::UpToDate | Status::Failed(_) => Button::new("about-update")
            .small()
            .outline()
            .icon(IconName::RefreshCw)
            .label(hexa_i18n::t("Check for updates", "Cek pembaruan"))
            .on_click(|_, _, cx| updater::check_now(cx)),
    };

    h_flex()
        .gap_3()
        .px_4()
        .py_3()
        .items_center()
        .child(
            Icon::new(IconName::CircleArrowUp)
                .small()
                .text_color(theme.muted_foreground),
        )
        .child(
            div()
                .w(rems(8.))
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(hexa_i18n::t("Updates", "Pembaruan")),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .truncate()
                .when(failed, |this| this.text_color(theme.danger))
                .child(text),
        )
        .child(button)
}

fn os_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        "freebsd" => "FreeBSD",
        other => other,
    }
}
