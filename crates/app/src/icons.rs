use gpui_kit::assets::Assets;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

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

/// GPUI Kit's component icons plus the Hexa additions.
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
        Assets.load(path)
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
