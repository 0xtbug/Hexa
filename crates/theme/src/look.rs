//! A look put over the Hexa theme, by a plugin: some colors, the font, its
//! size and how round corners are. What it leaves out stays Hexa's.

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeColor};
use gpui_kit::{App, Global, Hsla, Pixels, Rgba, SharedString, black, px, white};

/// `a` with `t` of `b` painted over it.
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    a.blend(b.opacity(t))
}

/// Black or white, whichever reads better on `color`.
pub fn text_on(color: Hsla) -> Hsla {
    let part = |c: f32| {
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let c = Rgba::from(color);
    let light = 0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b);
    if 1.05 / (light + 0.05) >= (light + 0.05) / 0.05 {
        white()
    } else {
        black()
    }
}

/// Paints everything that lies on `background`, stepping raised surfaces
/// from `surface` towards the text.
pub fn paint_surfaces(colors: &mut ThemeColor, background: Hsla, text: Hsla, surface: Hsla) {
    let raise = |t: f32| mix(surface, text, t);
    let (s1, s2, s3) = (surface, raise(0.053), raise(0.128));
    let dark = background.l < 0.5;
    let muted_text = mix(text, background, 0.42);

    colors.background = background;
    colors.foreground = text;
    colors.title_bar = background;
    colors.title_bar_border = s1;
    colors.tab_bar = background;
    colors.tab_bar_segmented = s1;
    colors.tab = s1;
    colors.tab_active = s2;
    colors.tab_foreground = muted_text;
    colors.tab_active_foreground = text;
    colors.window_border = s2;
    colors.border = s2;
    colors.input = s2;

    colors.muted = s1;
    colors.muted_foreground = muted_text;
    colors.secondary = s1;
    colors.secondary_hover = s2;
    colors.secondary_active = s3;
    colors.secondary_foreground = text;
    colors.accent = s2;
    colors.accent_foreground = text;
    colors.popover = if dark {
        mix(background, text, 0.04)
    } else {
        background
    };
    colors.popover_foreground = text;
    colors.overlay = black().opacity(if dark { 0.5 } else { 0.25 });

    colors.sidebar = background;
    colors.sidebar_foreground = text;
    colors.sidebar_border = s1;
    colors.sidebar_accent = s2;
    colors.sidebar_accent_foreground = text;

    colors.list = background;
    colors.list_even = background;
    colors.list_head = s1;
    colors.list_hover = s1;
    colors.list_active = s2;

    colors.button = s1;
    colors.button_hover = s2;
    colors.button_active = s3;
    colors.button_foreground = text;

    colors.scrollbar = background.opacity(0.);
    colors.scrollbar_thumb = s3;
    colors.scrollbar_thumb_hover = raise(0.213);
    colors.switch = s3;
    colors.slider_thumb = text;
    colors.skeleton = s1;
}

/// Paints everything in the accent, on the background `colors` has.
pub fn paint_accent(colors: &mut ThemeColor, accent: Hsla, on_accent: Hsla) {
    let hover = mix(accent, colors.foreground, 0.12);
    let active = mix(accent, colors.background, 0.15);
    colors.ring = accent;
    colors.caret = accent;
    colors.selection = accent.opacity(0.35);
    colors.sidebar_primary = accent;
    colors.sidebar_primary_foreground = on_accent;
    colors.list_active_border = accent;
    colors.primary = accent;
    colors.primary_hover = hover;
    colors.primary_active = active;
    colors.primary_foreground = on_accent;
    colors.button_primary = accent;
    colors.button_primary_hover = hover;
    colors.button_primary_active = active;
    colors.button_primary_foreground = on_accent;
    colors.link = accent;
    colors.link_hover = hover;
    colors.link_active = active;
    colors.progress_bar = accent;
    colors.slider_bar = accent;
    colors.chart_1 = accent;
}

/// The colors a look sets; `None` keeps Hexa's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LookColors {
    pub background: Option<Hsla>,
    pub text: Option<Hsla>,
    pub muted_text: Option<Hsla>,
    pub sidebar: Option<Hsla>,
    pub title_bar: Option<Hsla>,
    pub surface: Option<Hsla>,
    pub menu: Option<Hsla>,
    pub border: Option<Hsla>,
    pub accent: Option<Hsla>,
    pub accent_text: Option<Hsla>,
}

impl LookColors {
    /// Puts these over a theme's colors.
    pub fn paint(&self, colors: &mut ThemeColor) {
        if self.background.is_some() || self.text.is_some() || self.surface.is_some() {
            let background = self.background.unwrap_or(colors.background);
            let text = self.text.unwrap_or(colors.foreground);
            let surface = self.surface.unwrap_or_else(|| mix(background, text, 0.06));
            paint_surfaces(colors, background, text, surface);
            // The lighter of the two, so the knob stands out on the accent.
            colors.switch_thumb = if background.l < text.l {
                text
            } else {
                background
            };
        }
        if let Some(muted) = self.muted_text {
            colors.muted_foreground = muted;
            colors.tab_foreground = muted;
        }
        if let Some(sidebar) = self.sidebar {
            colors.sidebar = sidebar;
        }
        if let Some(bar) = self.title_bar {
            colors.title_bar = bar;
            colors.tab_bar = bar;
        }
        if let Some(menu) = self.menu {
            colors.popover = menu;
        }
        if let Some(border) = self.border {
            colors.border = border;
            colors.window_border = border;
            colors.input = border;
            colors.sidebar_border = border;
            colors.title_bar_border = border;
        }
        if let Some(accent) = self.accent {
            let on_accent = self.accent_text.unwrap_or_else(|| text_on(accent));
            paint_accent(colors, accent, on_accent);
            // The tiles of hosts and folders.
            colors.info = accent;
            colors.info_hover = colors.primary_hover;
            colors.info_active = colors.primary_active;
            colors.info_foreground = on_accent;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiLook {
    /// Used while the theme is dark.
    pub dark: Option<LookColors>,
    pub light: Option<LookColors>,
    /// Skipped while the font isn't installed.
    pub font: Option<SharedString>,
    pub font_size: Option<f32>,
    pub radius: Option<f32>,
}

impl Global for UiLook {}

/// What reloading the Hexa theme doesn't put back, since it doesn't set it.
struct OwnText {
    font: SharedString,
    size: Pixels,
}

impl Global for OwnText {}

impl UiLook {
    /// Puts this look on every window, or Hexa's own back.
    pub fn set(look: Option<Self>, cx: &mut App) {
        cx.set_global(look.unwrap_or_default());
        let mode = Theme::global(cx).mode;
        Theme::change(mode, None, cx);
        crate::finish_theme(cx);
        cx.refresh_windows();
    }

    fn colors(&self, dark: bool) -> Option<LookColors> {
        if dark { self.dark } else { self.light }
    }

    /// Whether a look sets colors for the theme in use.
    pub fn has_colors(cx: &App) -> bool {
        let look = cx.try_global::<Self>();
        look.is_some_and(|look| look.colors(cx.theme().is_dark()).is_some())
    }

    /// Puts the look over the theme, which was just reloaded.
    pub fn paint(cx: &mut App) {
        let Some(look) = cx.try_global::<Self>().cloned() else {
            return;
        };
        if !cx.has_global::<OwnText>() {
            let theme = cx.theme();
            let own = OwnText {
                font: theme.font_family.clone(),
                size: theme.font_size,
            };
            cx.set_global(own);
        }
        let own = cx.global::<OwnText>();
        let (own_font, own_size) = (own.font.clone(), own.size);
        let font = look.font.as_ref().filter(|font| {
            let names = cx.text_system().all_font_names();
            names.iter().any(|name| name == font.as_ref())
        });
        let font = font.cloned().unwrap_or(own_font);
        let size = look.font_size.map_or(own_size, px);
        Theme::update(cx, |theme| {
            theme.font_family = font;
            theme.font_size = size;
            if let Some(radius) = look.radius {
                theme.radius = px(radius);
                // Hexa's large corners are this much rounder than its small.
                theme.radius_lg = px(radius * 5. / 3.);
            }
            if let Some(colors) = look.colors(theme.is_dark()) {
                colors.paint(&mut theme.colors);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, rgb};

    fn color(value: u32) -> Hsla {
        rgb(value).into()
    }

    fn hex(color: Hsla) -> u32 {
        u32::from(Rgba::from(color)) >> 8
    }

    #[gpui_kit::test]
    fn a_look_goes_on_and_comes_off_whole(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            crate::apply(crate::Appearance::Dark, None, cx);
            let own = cx.theme().clone();
            let look = UiLook {
                dark: Some(LookColors {
                    background: Some(color(0x10_10_10)),
                    accent: Some(color(0xff_ee_00)),
                    ..Default::default()
                }),
                font: Some("No Such Font".into()),
                font_size: Some(20.),
                radius: Some(0.),
                ..Default::default()
            };
            UiLook::set(Some(look), cx);
            assert!(UiLook::has_colors(cx));
            let theme = cx.theme();
            assert_eq!(hex(theme.background), 0x10_10_10);
            assert_eq!(hex(theme.sidebar), 0x10_10_10);
            assert_eq!(hex(theme.primary), 0xff_ee_00);
            // White on yellow can't be read.
            assert_eq!(theme.primary_foreground, black());
            assert_eq!((theme.font_size, theme.radius), (px(20.), px(0.)));
            assert_eq!(theme.font_family, own.font_family);

            // It has nothing for the light theme.
            crate::apply(crate::Appearance::Light, None, cx);
            assert!(!UiLook::has_colors(cx));
            assert_eq!(cx.theme().font_size, px(20.));
            crate::apply(crate::Appearance::Dark, None, cx);
            assert_eq!(hex(cx.theme().background), 0x10_10_10);

            UiLook::set(None, cx);
            let theme = cx.theme();
            assert_eq!(theme.colors.background, own.colors.background);
            assert_eq!(theme.colors.primary, own.colors.primary);
            assert_eq!(theme.colors.sidebar, own.colors.sidebar);
            assert_eq!((theme.font_size, theme.radius), (own.font_size, own.radius));
            assert_eq!(theme.radius_lg, own.radius_lg);
        });
    }

    #[test]
    fn one_color_changes_only_what_it_names() {
        let mut colors = ThemeColor::default();
        colors.background = color(0x20_20_20);
        colors.title_bar = color(0x30_30_30);
        let look = LookColors {
            sidebar: Some(color(0x40_40_40)),
            ..Default::default()
        };
        look.paint(&mut colors);
        assert_eq!(hex(colors.sidebar), 0x40_40_40);
        assert_eq!(hex(colors.background), 0x20_20_20);
        assert_eq!(hex(colors.title_bar), 0x30_30_30);
    }
}
