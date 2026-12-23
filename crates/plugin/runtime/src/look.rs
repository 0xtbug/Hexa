//! How a plugin restyles Hexa with `appearance.set-look` and `set-icons`:
//! colors, fonts and icons, checked so the window stays readable.

use std::path::{Path, PathBuf};

/// The least contrast between text and what it is on; the WCAG floor for
/// large text and controls.
pub const MIN_CONTRAST: f32 = 3.0;
pub const FONT_SIZE_RANGE: std::ops::RangeInclusive<f32> = 10.0..=24.0;
pub const TERMINAL_FONT_SIZE_RANGE: std::ops::RangeInclusive<f32> = 9.0..=28.0;
pub const RADIUS_MAX: f32 = 24.0;
/// Icons one plugin may replace.
pub const ICONS_MAX: usize = 200;
/// The largest icon file.
pub const ICON_MAX: u64 = 64 * 1024;

/// Colors as `0xrrggbb`; `None` keeps Hexa's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiColors {
    pub background: Option<u32>,
    pub text: Option<u32>,
    pub muted_text: Option<u32>,
    pub sidebar: Option<u32>,
    pub title_bar: Option<u32>,
    pub surface: Option<u32>,
    pub menu: Option<u32>,
    pub border: Option<u32>,
    pub accent: Option<u32>,
    pub accent_text: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub dark: Option<UiColors>,
    pub light: Option<UiColors>,
    pub font: Option<String>,
    pub font_size: Option<f32>,
    pub radius: Option<f32>,
    pub terminal_font: Option<String>,
    pub terminal_font_size: Option<f32>,
    pub terminal_scheme: Option<String>,
}

/// How light `color` (`0xrrggbb`) looks, from 0 to 1, as WCAG defines it.
fn luminance(color: u32) -> f32 {
    let part = |shift: u32| {
        let c = ((color >> shift) & 0xff) as f32 / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
}

/// The WCAG contrast ratio of two `0xrrggbb` colors, 1 to 21.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Hexa's own background and text, for what a plugin leaves out.
fn own_colors(dark: bool) -> (u32, u32) {
    if dark {
        (0x15_17_23, 0xf2_f4_f8)
    } else {
        (0xff_ff_ff, 0x1b_1e_2e)
    }
}

fn check_colors(colors: &UiColors, dark: bool) -> Result<(), String> {
    let theme = if dark { "dark" } else { "light" };
    let all = [
        colors.background,
        colors.text,
        colors.muted_text,
        colors.sidebar,
        colors.title_bar,
        colors.surface,
        colors.menu,
        colors.border,
        colors.accent,
        colors.accent_text,
    ];
    if all.into_iter().flatten().any(|c| c > 0xff_ff_ff) {
        return Err(format!("{theme}: colors are 0xRRGGBB"));
    }
    let own = own_colors(dark);
    let background = colors.background.unwrap_or(own.0);
    let text = colors.text.unwrap_or(own.1);
    let mut pairs = vec![
        ("text", text, "background", background),
        (
            "text",
            text,
            "sidebar",
            colors.sidebar.unwrap_or(background),
        ),
        (
            "text",
            text,
            "title-bar",
            colors.title_bar.unwrap_or(background),
        ),
        (
            "text",
            text,
            "surface",
            colors.surface.unwrap_or(background),
        ),
        ("text", text, "menu", colors.menu.unwrap_or(background)),
    ];
    if let Some(muted) = colors.muted_text {
        pairs.push(("muted-text", muted, "background", background));
    }
    if let Some(accent) = colors.accent {
        pairs.push(("accent", accent, "background", background));
        if let Some(on) = colors.accent_text {
            pairs.push(("accent-text", on, "accent", accent));
        }
    } else if colors.accent_text.is_some() {
        return Err(format!("{theme}: accent-text needs an accent"));
    }
    for (name, color, under_name, under) in pairs {
        let ratio = contrast(color, under);
        if ratio < MIN_CONTRAST {
            return Err(format!(
                "{theme}: {name} on {under_name} is too hard to read (contrast {ratio:.1}, at least {MIN_CONTRAST:.0})"
            ));
        }
    }
    Ok(())
}

/// Checks that a look keeps text readable and its sizes in range.
pub fn check_look(look: &Look) -> Result<(), String> {
    if let Some(colors) = &look.dark {
        check_colors(colors, true)?;
    }
    if let Some(colors) = &look.light {
        check_colors(colors, false)?;
    }
    if look
        .font_size
        .is_some_and(|s| !FONT_SIZE_RANGE.contains(&s))
    {
        return Err("font-size is 10 to 24".into());
    }
    if look
        .terminal_font_size
        .is_some_and(|s| !TERMINAL_FONT_SIZE_RANGE.contains(&s))
    {
        return Err("terminal-font-size is 9 to 28".into());
    }
    if look
        .radius
        .is_some_and(|r| !(0.0..=RADIUS_MAX).contains(&r))
    {
        return Err("radius is 0 to 24".into());
    }
    for name in [&look.font, &look.terminal_font, &look.terminal_scheme]
        .into_iter()
        .flatten()
    {
        if name.trim().is_empty() || name.chars().count() > 100 {
            return Err("font and scheme names are 1 to 100 characters".into());
        }
    }
    Ok(())
}

/// Whether `name` can be a Lucide icon's: lowercase letters, digits and
/// dashes.
pub fn valid_icon_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Checks icon replacements against the plugin's folder and gives each
/// file's full path.
pub fn check_icons(
    root: &Path,
    icons: Vec<(String, String)>,
) -> Result<Vec<(String, PathBuf)>, String> {
    if icons.len() > ICONS_MAX {
        return Err(format!("at most {ICONS_MAX} icons"));
    }
    icons
        .into_iter()
        .map(|(name, path)| {
            if !valid_icon_name(&name) {
                return Err(format!("{name:?} is not a Lucide icon name"));
            }
            if !crate::ui::inside_assets(&path) || !path.to_ascii_lowercase().ends_with(".svg") {
                return Err(format!("{path}: icons are SVG files in assets/"));
            }
            let file = root.join(&path);
            let meta = std::fs::metadata(&file)
                .ok()
                .filter(|m| m.is_file())
                .ok_or_else(|| format!("{path}: no file there"))?;
            if meta.len() > ICON_MAX {
                return Err(format!("{path}: icons are at most 64 KB"));
            }
            Ok((name, file))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark(background: u32, text: u32) -> Look {
        Look {
            dark: Some(UiColors {
                background: Some(background),
                text: Some(text),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn contrast_matches_wcag() {
        assert!((contrast(0xffffff, 0x000000) - 21.0).abs() < 0.01);
        assert!((contrast(0x777777, 0xffffff) - 4.48).abs() < 0.01);
        assert_eq!(contrast(0x123456, 0x123456), 1.0);
    }

    #[test]
    fn unreadable_looks_are_refused() {
        assert!(check_look(&dark(0x101010, 0xeeeeee)).is_ok());
        let err = check_look(&dark(0x101010, 0x202020)).unwrap_err();
        assert!(err.contains("text on background"), "{err}");
        // Only the background is set, and Hexa's own text is on it.
        let mut look = dark(0xf0f0f0, 0);
        if let Some(colors) = &mut look.dark {
            colors.text = None;
        }
        assert!(check_look(&look).is_err());
        assert!(check_look(&dark(0x1_000_000, 0)).is_err());
    }

    #[test]
    fn sizes_have_a_range() {
        let with = |look: Look| check_look(&look).is_ok();
        assert!(with(Look {
            font_size: Some(14.0),
            ..Default::default()
        }));
        assert!(!with(Look {
            font_size: Some(4.0),
            ..Default::default()
        }));
        assert!(!with(Look {
            font_size: Some(f32::NAN),
            ..Default::default()
        }));
        assert!(!with(Look {
            radius: Some(-1.0),
            ..Default::default()
        }));
        assert!(!with(Look {
            terminal_font_size: Some(99.0),
            ..Default::default()
        }));
        assert!(!with(Look {
            font: Some(" ".into()),
            ..Default::default()
        }));
    }

    #[test]
    fn icons_come_from_assets() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("assets/a.svg"), "<svg/>").unwrap();
        let check = |name: &str, path: &str| {
            check_icons(dir.path(), vec![(name.to_string(), path.to_string())])
        };
        assert!(check("server", "assets/a.svg").is_ok());
        assert!(check("Server!", "assets/a.svg").is_err());
        assert!(check("server", "assets/../a.svg").is_err());
        assert!(check("server", "assets/b.svg").is_err());
        assert!(check("server", "assets/a.png").is_err());
    }
}
