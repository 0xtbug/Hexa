//! The icons and images the app serves to GPUI, and the icons plugins put
//! in place of Hexa's.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{PoisonError, RwLock};

use gpui_kit::assets::{AllAssets, Assets, IconName};
use gpui_kit::component::Icon;
use gpui_kit::{App, AssetSource, Result, SharedString};

// Lucide icons Hexa uses beyond the 101 GPUI Kit bundles by default.
gpui_kit::assets::icon_assets!(
    HexaIcons,
    [
        Server,
        KeyRound,
        ArrowLeftRight,
        ShieldCheck,
        Code,
        Clock,
        Lock,
        LockOpen,
        Trash,
        Pencil,
        Plug,
        Puzzle,
        Upload,
        Sparkles,
        FolderPlus,
        Download,
        CircleDashed,
        Play,
        Keyboard,
        Command,
        RotateCcw,
        WifiOff,
        Braces,
        Forward,
        Vault,
        Tags,
        ArrowUpDown,
        LayoutGrid,
        List,
        FingerprintPattern,
        ServerCog,
        Palette,
        SquareTerminal,
        CircleCheck,
        Radio,
        UserRound,
        Monitor,
        Link,
        Usb,
        Globe,
        Cable,
        Split,
        Expand,
        FileArchive,
        FileImage,
        FileCode,
        FileMusic,
        FilePlay,
        FileSpreadsheet,
        FileSymlink,
        FileTerminal,
        FileKey,
        ListChecks,
        AppWindow,
        CopyPlus,
        Columns2,
        Rows2,
        Github,
        ExternalLink,
        Bug,
        FolderOpen,
        Scale,
        Info,
        Cpu,
        CircleArrowUp
    ]
);

/// The plugins' icons by asset path. Outside GPUI's globals because
/// [`AssetSource::load`] gets no context.
static REPLACED: RwLock<BTreeMap<String, Vec<u8>>> = RwLock::new(BTreeMap::new());

/// Draws these SVG files in place of the Lucide icons of those names, and
/// Hexa's own for the rest.
pub fn replace(icons: BTreeMap<String, PathBuf>, cx: &mut App) {
    /// GPUI keeps a drawn icon by its path, so every set needs new ones.
    struct Round(u32);
    impl gpui_kit::Global for Round {}
    let round = cx.try_global::<Round>().map_or(1, |r| r.0 + 1);
    cx.set_global(Round(round));

    let mut paths: HashMap<String, SharedString> = HashMap::new();
    let mut files = BTreeMap::new();
    for (name, file) in icons {
        match std::fs::read(&file) {
            Ok(svg) => {
                let path = format!("plugin-icons/{round}/{name}.svg");
                paths.insert(asset_path(&name), path.clone().into());
                files.insert(path, svg);
            }
            Err(err) => eprintln!("hexa: plugin icon {}: {err}", file.display()),
        }
    }
    *REPLACED.write().unwrap_or_else(PoisonError::into_inner) = files;
    gpui_kit::component::set_icon_resolver(cx, move |path, _| paths.get(path).cloned());
    cx.refresh_windows();
}

fn asset_path(name: &str) -> String {
    format!("icons/{name}.svg")
}

/// The Lucide icon a plugin names, or a puzzle piece if there is none.
pub fn by_name(name: &str) -> Icon {
    let path = asset_path(name);
    match AppAssets.load(&path) {
        Ok(Some(_)) => Icon::empty().path(path),
        _ => Icon::new(IconName::Puzzle),
    }
}

/// GPUI Kit's component icons plus the Hexa additions, and every other
/// Lucide icon for plugins to name.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == crate::about::LOGO {
            return Ok(Some(Cow::Borrowed(crate::about::LOGO_PNG)));
        }
        if let Some(bytes) = hexa_theme::os::logo_asset(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = HexaIcons.load(path)? {
            return Ok(Some(bytes));
        }
        if path.starts_with("plugin-icons/") {
            let files = REPLACED.read().unwrap_or_else(PoisonError::into_inner);
            return Ok(files.get(path).cloned().map(Cow::Owned));
        }
        if let Ok(Some(bytes)) = Assets.load(path) {
            return Ok(Some(bytes));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(HexaIcons.list(path)?);
        if crate::about::LOGO.starts_with(path) {
            paths.push(crate::about::LOGO.into());
        }
        paths.extend(
            hexa_theme::os::logo_paths()
                .filter(|p| p.starts_with(path))
                .map(SharedString::from),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn plugin_icons_replace_hexas_and_any_lucide_icon_is_served(cx: &mut TestAppContext) {
        assert!(matches!(
            AppAssets.load("icons/ferris-wheel.svg"),
            Ok(Some(_))
        ));
        assert!(!matches!(AppAssets.load("icons/no-such.svg"), Ok(Some(_))));

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mine.svg");
        std::fs::write(&file, "<svg/>").unwrap();
        cx.update(|cx| {
            let resolve =
                |cx: &App| gpui_kit::component::resolve_icon_path("icons/server.svg".into(), cx);
            replace(BTreeMap::from([("server".into(), file.clone())]), cx);
            let first = resolve(cx);
            let svg = AppAssets.load(&first).unwrap().unwrap();
            assert_eq!(svg.as_ref(), b"<svg/>");
            replace(BTreeMap::from([("server".into(), file)]), cx);
            assert_ne!(resolve(cx), first, "GPUI would draw the old one");
            replace(BTreeMap::new(), cx);
            assert_eq!(resolve(cx).as_ref(), "icons/server.svg");
        });
    }
}
