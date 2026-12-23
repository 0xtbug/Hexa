//! Terminal color schemes and text size the user picks for sessions.
//!
//! The schemes are well-known open-licensed palettes kept as data in
//! `themes/terminal.json`; more can be dropped into the user's themes
//! folder, and enabled plugins can add their own. "Hexa" (no scheme)
//! follows the app theme instead.

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};

use gpui_kit::{App, Global, Hsla, Pixels, Rgba, SharedString, px};

/// One terminal palette: background, text, cursor and the 16 ANSI colors.
pub struct Scheme {
    pub name: &'static str,
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub ansi: [u32; 16],
}

impl Scheme {
    /// A scheme built at run time, such as one a plugin ships. The name is
    /// leaked to keep `&'static`, like every other scheme's.
    pub fn new(name: &str, background: u32, foreground: u32, cursor: u32, ansi: [u32; 16]) -> Self {
        Self {
            name: Box::leak(name.to_string().into_boxed_str()),
            background,
            foreground,
            cursor,
            ansi,
        }
    }

    pub fn background(&self) -> Hsla {
        hsla(self.background)
    }

    pub fn foreground(&self) -> Hsla {
        hsla(self.foreground)
    }

    pub fn cursor(&self) -> Hsla {
        hsla(self.cursor)
    }

    pub fn ansi(&self, index: u8) -> Hsla {
        hsla(self.ansi[index as usize & 15])
    }
}

pub(crate) fn hsla(rgb: u32) -> Hsla {
    Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.,
        g: ((rgb >> 8) & 0xff) as f32 / 255.,
        b: (rgb & 0xff) as f32 / 255.,
        a: 1.,
    }
    .into()
}

/// The schemes Hexa ships, from `themes/terminal.json`.
const BUILT_IN: &str = include_str!("../../../themes/terminal.json");

/// The built-in schemes, then any `*.json` in the user's `themes` folder
/// (`%APPDATA%\Hexa\themes`), where a scheme with a built-in name
/// replaces it.
static BASE: LazyLock<Vec<Scheme>> = LazyLock::new(|| {
    let mut schemes = parse(BUILT_IN).unwrap_or_else(|err| {
        eprintln!("hexa: themes/terminal.json: {err:#}");
        Vec::new()
    });
    for path in user_files() {
        let loaded = std::fs::read_to_string(&path)
            .map_err(anyhow::Error::from)
            .and_then(|text| parse(&text));
        match loaded {
            Ok(found) => {
                for scheme in found {
                    match schemes.iter().position(|s| s.name == scheme.name) {
                        Some(ix) => schemes[ix] = scheme,
                        None => schemes.push(scheme),
                    }
                }
            }
            Err(err) => eprintln!("hexa: skipping theme {}: {err:#}", path.display()),
        }
    }
    schemes
});

/// Schemes added by enabled plugins, with the plugin's id. Leaked so a
/// session can hold `&'static` to one after its plugin is disabled.
static PLUGIN_SCHEMES: Mutex<Vec<(String, &'static Scheme)>> = Mutex::new(Vec::new());

fn plugin_schemes() -> std::sync::MutexGuard<'static, Vec<(String, &'static Scheme)>> {
    PLUGIN_SCHEMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Every scheme: built-in and user ones, then those from plugins.
pub fn schemes() -> Vec<&'static Scheme> {
    BASE.iter()
        .chain(plugin_schemes().iter().map(|(_, s)| *s))
        .collect()
}

/// The scheme with this name, if there is one.
pub fn scheme(name: &str) -> Option<&'static Scheme> {
    BASE.iter().find(|s| s.name == name).or_else(|| {
        plugin_schemes()
            .iter()
            .map(|(_, s)| *s)
            .find(|s| s.name == name)
    })
}

/// Makes `plugin`'s schemes exactly `schemes`. A name another scheme
/// already uses (built-in, the user's, or another plugin's) is skipped and
/// returned, so a plugin can't restyle a scheme the user picked.
pub fn register_plugin_schemes(plugin: &str, schemes: Vec<Scheme>) -> Vec<String> {
    let mut all = plugin_schemes();
    all.retain(|(owner, _)| owner != plugin);
    let mut skipped = Vec::new();
    for scheme in schemes {
        let taken = BASE.iter().any(|s| s.name == scheme.name)
            || all.iter().any(|(_, s)| s.name == scheme.name);
        if taken {
            skipped.push(scheme.name.to_string());
        } else {
            all.push((plugin.to_string(), Box::leak(Box::new(scheme))));
        }
    }
    skipped
}

/// Drops `plugin`'s schemes, when it is disabled or removed.
pub fn unregister_plugin_schemes(plugin: &str) {
    plugin_schemes().retain(|(owner, _)| owner != plugin);
}

/// The folder custom schemes are read from.
pub fn user_themes_dir() -> Option<PathBuf> {
    let base = match std::env::var_os("HEXA_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => dirs::data_dir()?.join("Hexa"),
    };
    Some(base.join("themes"))
}

fn user_files() -> Vec<PathBuf> {
    let Some(dir) = user_themes_dir() else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort();
    files
}

#[derive(serde::Deserialize)]
struct File {
    schemes: Vec<Entry>,
}

#[derive(serde::Deserialize)]
struct Entry {
    name: String,
    background: String,
    foreground: String,
    cursor: Option<String>,
    ansi: Vec<String>,
}

/// `{"schemes": [{"name", "background", "foreground", "cursor", "ansi": [16 colors]}]}`,
/// colors as `#rrggbb`.
fn parse(text: &str) -> anyhow::Result<Vec<Scheme>> {
    let file: File = serde_json::from_str(text)?;
    file.schemes
        .into_iter()
        .map(|entry| {
            let ansi: Vec<u32> = entry
                .ansi
                .iter()
                .map(|c| color(c))
                .collect::<anyhow::Result<_>>()?;
            let ansi: [u32; 16] = ansi
                .try_into()
                .map_err(|_| anyhow::anyhow!("{}: \"ansi\" needs 16 colors", entry.name))?;
            let foreground = color(&entry.foreground)?;
            Ok(Scheme {
                // Schemes live as long as the app; leaking keeps `&'static`.
                name: Box::leak(entry.name.into_boxed_str()),
                background: color(&entry.background)?,
                foreground,
                cursor: entry
                    .cursor
                    .as_deref()
                    .map(color)
                    .transpose()?
                    .unwrap_or(foreground),
                ansi,
            })
        })
        .collect()
}

fn color(text: &str) -> anyhow::Result<u32> {
    let hex = text.trim().trim_start_matches('#');
    anyhow::ensure!(hex.len() == 6, "{text:?} is not a #rrggbb color");
    Ok(u32::from_str_radix(hex, 16)?)
}

/// Smallest and largest terminal text size, in points.
pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 9.0..=28.0;

/// What every terminal draws with, set app-wide.
#[derive(Default, Clone)]
pub struct TerminalStyle {
    /// `None` follows the app theme.
    pub scheme: Option<&'static Scheme>,
    /// `None` uses the theme's monospace size.
    pub font_size: Option<f32>,
    /// `None` uses the theme's monospace font.
    pub font_family: Option<SharedString>,
    /// Selecting text with the mouse copies it right away.
    pub copy_on_select: bool,
}

impl Global for TerminalStyle {}

/// What a plugin's look changes for every terminal, over the user's
/// [`TerminalStyle`]. Kept apart from it so it is never saved.
#[derive(Default, Clone, PartialEq)]
pub struct PluginStyle {
    pub scheme: Option<String>,
    pub font_size: Option<f32>,
    pub font_family: Option<SharedString>,
}

impl Global for PluginStyle {}

impl PluginStyle {
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// Sets it for every terminal; the default goes back to the user's.
    pub fn set(style: Self, cx: &mut App) {
        cx.set_global(style);
        cx.refresh_windows();
    }
}

impl TerminalStyle {
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// The style terminals draw with: the user's, under a plugin's look.
    pub fn shown(cx: &App) -> Self {
        let plugin = PluginStyle::get(cx);
        let mut style = Self::get(cx);
        style.scheme = plugin.scheme.as_deref().and_then(scheme).or(style.scheme);
        style.font_size = plugin.font_size.or(style.font_size);
        style.font_family = plugin.font_family.or(style.font_family);
        style
    }

    /// Replaces the style and redraws every window.
    pub fn set(style: Self, cx: &mut App) {
        cx.set_global(style);
        cx.refresh_windows();
    }

    pub fn font_size(&self, fallback: Pixels) -> Pixels {
        self.font_size.map(px).unwrap_or(fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_schemes_parse() {
        let schemes = parse(BUILT_IN).unwrap();
        assert_eq!(schemes.len(), 8);
        let dracula = schemes.iter().find(|s| s.name == "Dracula").unwrap();
        assert_eq!(dracula.background, 0x282a36);
        assert_eq!(dracula.ansi[1], 0xff5555);
    }

    #[gpui_kit::test]
    fn a_plugin_style_is_over_the_users_and_not_in_it(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            TerminalStyle::set(
                TerminalStyle {
                    font_size: Some(12.),
                    ..Default::default()
                },
                cx,
            );
            PluginStyle::set(
                PluginStyle {
                    scheme: Some("Dracula".into()),
                    font_size: Some(20.),
                    font_family: None,
                },
                cx,
            );
            let shown = TerminalStyle::shown(cx);
            assert_eq!(shown.font_size, Some(20.));
            assert_eq!(shown.scheme.map(|s| s.name), Some("Dracula"));
            assert_eq!(TerminalStyle::get(cx).font_size, Some(12.));
            PluginStyle::set(PluginStyle::default(), cx);
            assert_eq!(TerminalStyle::shown(cx).font_size, Some(12.));
        });
    }

    fn plain(name: &str) -> Scheme {
        Scheme::new(name, 0x101010, 0xeeeeee, 0xeeeeee, [0; 16])
    }

    #[test]
    fn plugin_schemes_come_and_go() {
        let skipped = register_plugin_schemes("dev.test.a", vec![plain("Test Ocean A")]);
        assert!(skipped.is_empty());
        assert_eq!(scheme("Test Ocean A").map(|s| s.background), Some(0x101010));
        assert!(schemes().iter().any(|s| s.name == "Test Ocean A"));

        // Registering again replaces the plugin's set.
        register_plugin_schemes("dev.test.a", vec![plain("Test Dusk A")]);
        assert!(scheme("Test Ocean A").is_none());
        assert!(scheme("Test Dusk A").is_some());

        unregister_plugin_schemes("dev.test.a");
        assert!(scheme("Test Dusk A").is_none());
    }

    #[test]
    fn plugin_schemes_never_replace_others() {
        let skipped =
            register_plugin_schemes("dev.test.b", vec![plain("Dracula"), plain("Test B")]);
        assert_eq!(skipped, ["Dracula"]);
        assert_eq!(scheme("Dracula").map(|s| s.background), Some(0x282a36));

        let skipped = register_plugin_schemes("dev.test.c", vec![plain("Test B")]);
        assert_eq!(skipped, ["Test B"]);
        unregister_plugin_schemes("dev.test.b");
        unregister_plugin_schemes("dev.test.c");
    }

    #[test]
    fn bad_schemes_are_refused() {
        assert!(parse(r##"{"schemes":[{"name":"x","background":"#000000","foreground":"#ffffff","ansi":["#000000"]}]}"##).is_err());
        assert!(parse(r##"{"schemes":[{"name":"x","background":"red","foreground":"#ffffff","ansi":[]}]}"##).is_err());
    }
}
