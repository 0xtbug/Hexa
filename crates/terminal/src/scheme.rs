//! Terminal color schemes and text size the user picks for sessions.
//!
//! The schemes are well-known open-licensed palettes kept as data in
//! `themes/terminal.json`; more can be dropped into the user's themes
//! folder. "Hexa" (no scheme) follows the app theme instead.

use std::path::PathBuf;
use std::sync::LazyLock;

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

/// Every scheme: the built-in ones, then any `*.json` in the user's
/// `themes` folder (`%APPDATA%\Hexa\themes`), where a scheme with a
/// built-in name replaces it.
pub static SCHEMES: LazyLock<Vec<Scheme>> = LazyLock::new(|| {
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

/// The scheme with this name, if there is one.
pub fn scheme(name: &str) -> Option<&'static Scheme> {
    SCHEMES.iter().find(|s| s.name == name)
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

impl TerminalStyle {
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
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

    #[test]
    fn bad_schemes_are_refused() {
        assert!(parse(r##"{"schemes":[{"name":"x","background":"#000000","foreground":"#ffffff","ansi":["#000000"]}]}"##).is_err());
        assert!(parse(r##"{"schemes":[{"name":"x","background":"red","foreground":"#ffffff","ansi":[]}]}"##).is_err());
    }
}
