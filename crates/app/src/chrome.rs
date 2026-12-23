//! The window takes on the colors of the session in front, like Termius:
//! when a terminal uses a color scheme, the title bar, tabs, panels and
//! buttons are drawn from the same palette, so the terminal does not sit in
//! a frame of clashing colors.

use gpui_kit::component::{Theme, ThemeColor};
use gpui_kit::{App, Global, Hsla, black, white};
use hexa_terminal::Scheme;
use hexa_theme::{UiLook, mix, paint_accent, paint_surfaces};

/// Fills the UI colors from a terminal scheme.
pub fn paint(colors: &mut ThemeColor, scheme: &Scheme) {
    // Like Termius, the frame is the terminal's own background; tabs and
    // raised surfaces step toward the text color.
    let (bg, fg) = (scheme.background(), scheme.foreground());
    paint_surfaces(colors, bg, fg, mix(bg, fg, 0.06));

    let accent = scheme.ansi(4);
    // Like Termius: white text and icons on the accent unless it is very pale.
    let accent_text = if accent.l < 0.8 { white() } else { black() };
    let chart = colors.chart_1;
    paint_accent(colors, accent, accent_text);
    colors.chart_1 = chart;
    colors.caret = scheme.cursor();

    let green = scheme.ansi(2);
    let red = scheme.ansi(1);
    let yellow = scheme.ansi(3);
    let cyan = scheme.ansi(6);
    colors.success = green;
    colors.success_hover = mix(green, fg, 0.12);
    colors.success_active = mix(green, bg, 0.15);
    colors.danger = red;
    colors.danger_hover = mix(red, fg, 0.12);
    colors.danger_active = mix(red, bg, 0.15);
    colors.warning = yellow;
    colors.warning_hover = mix(yellow, fg, 0.12);
    colors.warning_active = mix(yellow, bg, 0.15);
    colors.info = cyan;
    colors.info_hover = mix(cyan, fg, 0.12);
    colors.info_active = mix(cyan, bg, 0.15);
    colors.drop_target = green.opacity(0.16);
    colors.drag_border = green;
}

/// The app theme's own background and text, before any scheme is painted.
struct Base {
    background: Hsla,
    foreground: Hsla,
}

impl Global for Base {}

/// The app theme's background and text, even while a scheme is painted.
pub fn base(cx: &App) -> (Hsla, Hsla) {
    match cx.try_global::<Base>() {
        Some(b) => (b.background, b.foreground),
        None => {
            let t = Theme::global(cx);
            (t.background, t.foreground)
        }
    }
}

/// Puts the app theme back, then paints `scheme` over it when there is one.
pub fn apply(scheme: Option<&Scheme>, cx: &mut App) {
    let mode = Theme::global(cx).mode;
    // Reloads the registered Hexa theme for the current light/dark mode.
    Theme::change(mode, None, cx);
    UiLook::paint(cx);
    let t = Theme::global(cx);
    let base = Base {
        background: t.background,
        foreground: t.foreground,
    };
    cx.set_global(base);
    // A plugin's colors are for the whole window, whatever is in front.
    if let Some(scheme) = scheme
        && !UiLook::has_colors(cx)
    {
        Theme::update(cx, |theme| paint(&mut theme.colors, scheme));
    }
    hexa_theme::fade_theme(cx);
}
