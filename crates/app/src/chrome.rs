//! The window takes on the colors of the session in front, like Termius:
//! when a terminal uses a color scheme, the title bar, tabs, panels and
//! buttons are drawn from the same palette, so the terminal does not sit in
//! a frame of clashing colors.

use gpui_kit::component::{Theme, ThemeColor};
use gpui_kit::{App, Global, Hsla, black, white};
use hexa_terminal::Scheme;

/// `a` with `t` of `b` painted over it.
fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    a.blend(b.opacity(t))
}

/// Relative lightness, enough to tell dark schemes from light ones.
fn is_dark(color: Hsla) -> bool {
    color.l < 0.5
}

/// Fills the UI colors from a terminal scheme.
pub fn paint(colors: &mut ThemeColor, scheme: &Scheme) {
    let bg = scheme.background();
    let fg = scheme.foreground();
    let dark = is_dark(bg);
    // Like Termius, the frame is the terminal's own background; tabs and
    // raised surfaces step toward the text color.
    let chrome = bg;
    let raise = |t: f32| mix(bg, fg, t);
    let (s1, s2, s3) = (raise(0.06), raise(0.11), raise(0.18));
    let muted_text = mix(fg, bg, 0.42);

    let accent = scheme.ansi(4);
    // Like Termius: white text and icons on the accent unless it is very pale.
    let accent_text = if accent.l < 0.8 { white() } else { black() };
    let green = scheme.ansi(2);
    let red = scheme.ansi(1);
    let yellow = scheme.ansi(3);
    let cyan = scheme.ansi(6);

    colors.background = bg;
    colors.foreground = fg;
    colors.title_bar = chrome;
    colors.title_bar_border = s1;
    colors.tab_bar = chrome;
    colors.tab_bar_segmented = s1;
    colors.tab = s1;
    colors.tab_active = s2;
    colors.tab_foreground = muted_text;
    colors.tab_active_foreground = fg;
    colors.window_border = s2;
    colors.border = s2;
    colors.input = s2;
    colors.ring = accent;
    colors.caret = scheme.cursor();
    colors.selection = accent.opacity(0.35);

    colors.muted = s1;
    colors.muted_foreground = muted_text;
    colors.secondary = s1;
    colors.secondary_hover = s2;
    colors.secondary_active = s3;
    colors.secondary_foreground = fg;
    colors.accent = s2;
    colors.accent_foreground = fg;
    colors.popover = if dark { mix(bg, fg, 0.04) } else { bg };
    colors.popover_foreground = fg;
    colors.overlay = black().opacity(if dark { 0.5 } else { 0.25 });

    colors.sidebar = chrome;
    colors.sidebar_foreground = fg;
    colors.sidebar_border = s1;
    colors.sidebar_accent = s2;
    colors.sidebar_accent_foreground = fg;
    colors.sidebar_primary = accent;
    colors.sidebar_primary_foreground = accent_text;

    colors.list = bg;
    colors.list_even = bg;
    colors.list_head = s1;
    colors.list_hover = s1;
    colors.list_active = s2;
    colors.list_active_border = accent;

    colors.primary = accent;
    colors.primary_hover = mix(accent, fg, 0.12);
    colors.primary_active = mix(accent, bg, 0.15);
    colors.primary_foreground = accent_text;
    colors.button_primary = accent;
    colors.button_primary_hover = colors.primary_hover;
    colors.button_primary_active = colors.primary_active;
    colors.button_primary_foreground = accent_text;
    colors.button = s1;
    colors.button_hover = s2;
    colors.button_active = s3;
    colors.button_foreground = fg;
    colors.link = accent;
    colors.link_hover = colors.primary_hover;
    colors.link_active = colors.primary_active;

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

    colors.scrollbar = bg.opacity(0.);
    colors.scrollbar_thumb = s3;
    colors.scrollbar_thumb_hover = raise(0.26);
    colors.switch = s3;
    colors.progress_bar = accent;
    colors.slider_bar = accent;
    colors.slider_thumb = fg;
    colors.skeleton = s1;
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
    let t = Theme::global(cx);
    let base = Base {
        background: t.background,
        foreground: t.foreground,
    };
    cx.set_global(base);
    if let Some(scheme) = scheme {
        Theme::update(cx, |theme| paint(&mut theme.colors, scheme));
    }
    hexa_theme::fade_theme(cx);
}
