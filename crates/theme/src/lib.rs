//! The Hexa design system: `themes/hexa.json` registered with GPUI Kit.

pub mod os;
pub mod ui;

use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeRegistry};
use gpui_kit::{App, SharedString, Window};

const HEXA_THEMES: &str = include_str!("../../../themes/hexa.json");
const DARK: &str = "Hexa Dark";
const LIGHT: &str = "Hexa Light";

/// Monospace families tried after the one the theme names. The Nerd Font
/// builds come first because shell prompts draw their icons from them.
const MONO_FALLBACKS: &[&str] = &[
    "JetBrainsMono NFM",
    "JetBrainsMono Nerd Font Mono",
    "JetBrainsMono NF",
    "Cascadia Mono NF",
    "Cascadia Mono",
    "Consolas",
];

/// GPUI Kit uses a family named in a theme as-is, and a missing one falls
/// back to a proportional UI font, which breaks the terminal grid. Swap it
/// for the first installed monospace family, or drop it so GPUI Kit picks
/// its own platform default.
fn with_installed_mono(config: Rc<ThemeConfig>, installed: &[String]) -> Rc<ThemeConfig> {
    let wanted = config.mono_font_family.clone();
    let family = wanted
        .iter()
        .map(|f| f.as_ref())
        .chain(MONO_FALLBACKS.iter().copied())
        .find(|candidate| installed.iter().any(|name| name == candidate))
        .map(|f| SharedString::from(f.to_string()));
    if family == wanted {
        return config;
    }
    let mut config = (*config).clone();
    config.mono_font_family = family;
    Rc::new(config)
}

/// Registers the Hexa design system and follows the OS light/dark setting.
pub fn init(cx: &mut App) {
    if let Err(err) = ThemeRegistry::global_mut(cx).load_themes_from_str(HEXA_THEMES) {
        eprintln!("hexa: failed to load themes/hexa.json: {err:#}");
        return;
    }

    let registry = ThemeRegistry::global(cx);
    let dark = registry.themes().get(DARK).cloned();
    let light = registry.themes().get(LIGHT).cloned();
    let installed = cx.text_system().all_font_names();
    let dark = dark.map(|c| with_installed_mono(c, &installed));
    let light = light.map(|c| with_installed_mono(c, &installed));
    Theme::update(cx, |theme| {
        if let Some(dark) = dark {
            theme.dark_theme = dark;
        }
        if let Some(light) = light {
            theme.light_theme = light;
        }
    });
    Theme::sync_system_appearance(None, cx);
}

/// Switches between the Hexa light and dark themes.
pub fn toggle(cx: &mut App) {
    let mode = if Theme::global(cx).is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
}

/// Which theme the user wants (PRD G-3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    /// Light or dark as the OS is set.
    System,
    #[default]
    Dark,
    Light,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Dark, Self::Light];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "system" => Self::System,
            "light" => Self::Light,
            _ => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => hexa_i18n::t("Match system", "Ikuti sistem"),
            Self::Dark => hexa_i18n::t("Dark", "Gelap"),
            Self::Light => hexa_i18n::t("Light", "Terang"),
        }
    }
}

/// Switches to the theme `appearance` asks for.
pub fn apply(appearance: Appearance, window: Option<&mut Window>, cx: &mut App) {
    match appearance {
        Appearance::System => Theme::sync_system_appearance(window, cx),
        Appearance::Dark => Theme::change(ThemeMode::Dark, window, cx),
        Appearance::Light => Theme::change(ThemeMode::Light, window, cx),
    }
}
