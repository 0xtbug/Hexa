//! The Hexa design system: `themes/hexa.json` registered with GPUI Kit.

mod look;
pub mod os;
pub mod ui;

use std::rc::Rc;

pub use look::{LookColors, UiLook, mix, paint_accent, paint_surfaces, text_on};

use gpui_kit::component::{
    ActiveTheme as _, Theme, ThemeColor, ThemeConfig, ThemeMode, ThemeRegistry,
};
use gpui_kit::{App, Global, Hsla, SharedString, Window, WindowBackgroundAppearance};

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
    finish_theme(cx);
}

/// Switches between the Hexa light and dark themes.
pub fn toggle(cx: &mut App) {
    let mode = if Theme::global(cx).is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    finish_theme(cx);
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
    finish_theme(cx);
}

/// The OS material behind every Hexa window (Settings → Appearance →
/// Window background).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Opaque,
    Transparent,
    Blurred,
    /// Windows 11 only.
    Mica,
    /// Windows 11 only.
    MicaAlt,
}

impl Backdrop {
    pub const ALL: [Self; 5] = [
        Self::Opaque,
        Self::Transparent,
        Self::Blurred,
        Self::Mica,
        Self::MicaAlt,
    ];

    /// The choices this system can show: Mica exists only on Windows.
    pub fn available() -> &'static [Self] {
        if cfg!(windows) {
            &Self::ALL
        } else {
            &Self::ALL[..3]
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::Transparent => "transparent",
            Self::Blurred => "blurred",
            Self::Mica => "mica",
            Self::MicaAlt => "mica-alt",
        }
    }

    pub fn parse(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|b| b.as_str() == s)
            .unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Opaque => hexa_i18n::t("Opaque", "Solid"),
            Self::Transparent => hexa_i18n::t("Transparent", "Transparan"),
            Self::Blurred => hexa_i18n::t("Blurred", "Buram"),
            Self::Mica => "Mica",
            Self::MicaAlt => "Mica Alt",
        }
    }

    /// The GPUI material; Mica falls back to blur where it doesn't exist.
    fn window_appearance(self) -> WindowBackgroundAppearance {
        match self {
            Self::Opaque => WindowBackgroundAppearance::Opaque,
            Self::Transparent => WindowBackgroundAppearance::Transparent,
            Self::Blurred => WindowBackgroundAppearance::Blurred,
            Self::Mica if cfg!(windows) => WindowBackgroundAppearance::MicaBackdrop,
            Self::MicaAlt if cfg!(windows) => WindowBackgroundAppearance::MicaAltBackdrop,
            Self::Mica | Self::MicaAlt => WindowBackgroundAppearance::Blurred,
        }
    }
}

/// The window background the user (or a plugin) chose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLook {
    pub backdrop: Backdrop,
    /// How solid the window's own surfaces stay, 0.5 to 1.0.
    pub opacity: f32,
}

impl Default for WindowLook {
    fn default() -> Self {
        Self {
            backdrop: Backdrop::Opaque,
            opacity: 1.0,
        }
    }
}

impl Global for WindowLook {}

impl WindowLook {
    /// Lowest opacity offered, so text over the desktop stays readable.
    pub const MIN_OPACITY: f32 = 0.5;

    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// The alpha surfaces are drawn with: 1.0 when opaque.
    pub fn surface_alpha(self) -> f32 {
        match self.backdrop {
            Backdrop::Opaque => 1.0,
            _ => self.opacity.clamp(Self::MIN_OPACITY, 1.0),
        }
    }

    /// Makes this the look of every window, now and for windows opened
    /// later (see [`Self::apply_to`]).
    pub fn set(self, cx: &mut App) {
        cx.set_global(self);
        let mode = Theme::global(cx).mode;
        Theme::change(mode, None, cx);
        finish_theme(cx);
        for handle in cx.windows() {
            let _ = handle.update(cx, |_, window, _| self.apply_to(window));
        }
        cx.refresh_windows();
    }

    /// Sets the OS material of one window, such as one just opened.
    pub fn apply_to(self, window: &mut Window) {
        window.set_background_appearance(self.backdrop.window_appearance());
    }
}

/// Makes the window's own surfaces (background, title bar, tab bar,
/// sidebar, list rows) see-through at `alpha`. Popovers, dialogs and
/// buttons stay solid so their text stays readable.
pub fn fade(colors: &mut ThemeColor, alpha: f32) {
    for color in [
        &mut colors.background,
        &mut colors.title_bar,
        &mut colors.tab_bar,
        &mut colors.sidebar,
        &mut colors.list,
        &mut colors.list_even,
    ] {
        color.a *= alpha;
    }
}

/// The window background color without the see-through [`fade`] gives it.
/// GPUI Kit's dialogs use the faded color; the ones that ask for a decision
/// set this instead, so nothing behind them mixes with their text.
pub fn solid_background(cx: &App) -> Hsla {
    cx.theme().background.alpha(1.0)
}

/// Puts the plugins' look and the window's see-through surfaces over the
/// theme; called after anything that reloads it.
pub fn finish_theme(cx: &mut App) {
    UiLook::paint(cx);
    fade_theme(cx);
}

/// Applies the current [`WindowLook`] to the global theme's colors.
pub fn fade_theme(cx: &mut App) {
    let alpha = WindowLook::get(cx).surface_alpha();
    if alpha < 1.0 {
        Theme::update(cx, |theme| fade(&mut theme.colors, alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::hsla;

    #[test]
    fn fade_leaves_raised_surfaces_solid() {
        let mut colors = ThemeColor::default();
        colors.background = hsla(0.5, 0.5, 0.2, 1.0);
        colors.tab_bar = hsla(0.5, 0.5, 0.2, 1.0);
        colors.popover = hsla(0.5, 0.5, 0.3, 1.0);
        colors.button = hsla(0.5, 0.5, 0.3, 1.0);
        fade(&mut colors, 0.6);
        assert_eq!(colors.background.a, 0.6);
        assert_eq!(colors.tab_bar.a, 0.6);
        assert_eq!(colors.popover.a, 1.0);
        assert_eq!(colors.button.a, 1.0);
    }

    #[test]
    fn opaque_ignores_opacity_and_others_are_floored() {
        let look = |backdrop, opacity| WindowLook { backdrop, opacity }.surface_alpha();
        assert_eq!(look(Backdrop::Opaque, 0.6), 1.0);
        assert_eq!(look(Backdrop::Mica, 0.6), 0.6);
        assert_eq!(look(Backdrop::Transparent, 0.1), 0.5);
    }

    #[test]
    fn backdrop_names_round_trip() {
        for b in Backdrop::ALL {
            assert_eq!(Backdrop::parse(b.as_str()), b);
        }
        assert_eq!(Backdrop::parse("glass"), Backdrop::Opaque);
    }
}
