use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui_kit::component::Theme;
use gpui_kit::{Hsla, Rgba};

use crate::scheme::Scheme;

/// Resolves terminal colors against the active theme.
///
/// The 16 ANSI colors map onto the theme's `base.*` roles. Black and white have
/// no role of their own, so they derive from the theme's background and
/// foreground. Explicit RGB and 256-color cube values come from the program
/// running in the terminal; they are data, not interface chrome.
pub(crate) struct Palette<'a> {
    theme: &'a Theme,
    overrides: &'a Colors,
    scheme: Option<&'static Scheme>,
}

impl<'a> Palette<'a> {
    pub fn new(theme: &'a Theme, overrides: &'a Colors, scheme: Option<&'static Scheme>) -> Self {
        Self {
            theme,
            overrides,
            scheme,
        }
    }

    pub fn foreground(&self) -> Hsla {
        self.scheme
            .map_or(self.theme.foreground, Scheme::foreground)
    }

    /// A scheme's background takes the theme background's alpha, so a
    /// see-through window shows through every terminal alike.
    pub fn background(&self) -> Hsla {
        self.scheme.map_or(self.theme.background, |s| {
            s.background().opacity(self.theme.background.a)
        })
    }

    pub fn cursor(&self) -> Hsla {
        self.scheme.map_or(self.theme.caret, Scheme::cursor)
    }

    pub fn resolve(&self, color: Color) -> Hsla {
        match color {
            Color::Spec(rgb) => from_rgb(rgb),
            Color::Named(named) => self.named(named),
            Color::Indexed(index) => self.indexed(index),
        }
    }

    fn indexed(&self, index: u8) -> Hsla {
        if let Some(rgb) = self.overrides[index as usize] {
            return from_rgb(rgb);
        }
        match index {
            0..=15 => self.ansi(index),
            16..=231 => {
                let i = index - 16;
                let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                from_rgb(Rgb {
                    r: step(i / 36),
                    g: step((i / 6) % 6),
                    b: step(i % 6),
                })
            }
            _ => {
                let v = 8 + (index - 232) * 10;
                from_rgb(Rgb { r: v, g: v, b: v })
            }
        }
    }

    fn ansi(&self, index: u8) -> Hsla {
        if let Some(scheme) = self.scheme {
            return scheme.ansi(index);
        }
        let t = self.theme;
        match index {
            0 => self.black(),
            1 => t.red,
            2 => t.green,
            3 => t.yellow,
            4 => t.blue,
            5 => t.magenta,
            6 => t.cyan,
            7 => t.muted_foreground,
            8 => t.muted_foreground.opacity(0.75),
            9 => t.red_light,
            10 => t.green_light,
            11 => t.yellow_light,
            12 => t.blue_light,
            13 => t.magenta_light,
            14 => t.cyan_light,
            _ => t.foreground,
        }
    }

    fn named(&self, named: NamedColor) -> Hsla {
        if let Some(rgb) = self.overrides[named] {
            return from_rgb(rgb);
        }
        use NamedColor::*;
        match named {
            Foreground | BrightForeground => self.foreground(),
            Background => self.background(),
            Cursor => self.cursor(),
            DimForeground => self.foreground().opacity(0.7),
            Black => self.ansi(0),
            Red => self.ansi(1),
            Green => self.ansi(2),
            Yellow => self.ansi(3),
            Blue => self.ansi(4),
            Magenta => self.ansi(5),
            Cyan => self.ansi(6),
            White => self.ansi(7),
            BrightBlack => self.ansi(8),
            BrightRed => self.ansi(9),
            BrightGreen => self.ansi(10),
            BrightYellow => self.ansi(11),
            BrightBlue => self.ansi(12),
            BrightMagenta => self.ansi(13),
            BrightCyan => self.ansi(14),
            BrightWhite => self.ansi(15),
            DimBlack => self.ansi(0).opacity(0.7),
            DimRed => self.ansi(1).opacity(0.7),
            DimGreen => self.ansi(2).opacity(0.7),
            DimYellow => self.ansi(3).opacity(0.7),
            DimBlue => self.ansi(4).opacity(0.7),
            DimMagenta => self.ansi(5).opacity(0.7),
            DimCyan => self.ansi(6).opacity(0.7),
            DimWhite => self.ansi(7).opacity(0.7),
        }
    }

    /// ANSI black must stay visible on the theme background, so it sits
    /// between background and foreground rather than at pure black.
    fn black(&self) -> Hsla {
        let bg = self.theme.background;
        let fg = self.theme.foreground;
        let l = bg.l + (fg.l - bg.l) * 0.18;
        Hsla { l, ..bg }
    }
}

/// The Windows console's 16 colors (Campbell), in ANSI order.
const CONSOLE: [(u8, u8, u8); 16] = [
    (0x0c, 0x0c, 0x0c),
    (0xc5, 0x0f, 0x1f),
    (0x13, 0xa1, 0x0e),
    (0xc1, 0x9c, 0x00),
    (0x00, 0x37, 0xda),
    (0x88, 0x17, 0x98),
    (0x3a, 0x96, 0xdd),
    (0xcc, 0xcc, 0xcc),
    (0x76, 0x76, 0x76),
    (0xe7, 0x48, 0x56),
    (0x16, 0xc6, 0x0c),
    (0xf9, 0xf1, 0xa5),
    (0x3b, 0x78, 0xff),
    (0xb4, 0x00, 0x9e),
    (0x61, 0xd6, 0xd6),
    (0xf2, 0xf2, 0xf2),
];

/// The console color nearest to `rgb`.
fn nearest_console(rgb: Rgb) -> u8 {
    let distance = |&(r, g, b): &(u8, u8, u8)| {
        let d = |a: u8, b: u8| (a as i32 - b as i32).pow(2);
        d(r, rgb.r) + d(g, rgb.g) + d(b, rgb.b)
    };
    (0..16u8)
        .min_by_key(|&i| distance(&CONSOLE[i as usize]))
        .unwrap_or(0)
}

/// A 256-color index as RGB.
fn indexed_rgb(index: u8) -> Rgb {
    match index {
        0..=15 => {
            let (r, g, b) = CONSOLE[index as usize];
            Rgb { r, g, b }
        }
        16..=231 => {
            let i = index - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Rgb {
                r: step(i / 36),
                g: step((i / 6) % 6),
                b: step(i % 6),
            }
        }
        _ => {
            let v = 8 + (index - 232) * 10;
            Rgb { r: v, g: v, b: v }
        }
    }
}

/// Folds a cell color into the 16 colors of the classic Windows console, as
/// a local shell looks in Termius: a prompt's own RGB colors turn into the
/// scheme's colors, a dark background becomes the terminal's background
/// and plain grey text becomes its text color, so nothing clashes with
/// the scheme.
pub(crate) fn console(color: Color, background: bool) -> Color {
    let index = match color {
        Color::Spec(rgb) => nearest_console(rgb),
        Color::Indexed(i) if i < 16 => i,
        Color::Indexed(i) => nearest_console(indexed_rgb(i)),
        Color::Named(named) => match named as usize {
            n @ 0..=15 => n as u8,
            _ => return color,
        },
    };
    match (background, index) {
        (true, 0) => Color::Named(NamedColor::Background),
        (false, 7) => Color::Named(NamedColor::Foreground),
        _ => Color::Indexed(index),
    }
}

fn from_rgb(rgb: Rgb) -> Hsla {
    Rgba {
        r: rgb.r as f32 / 255.,
        g: rgb.g as f32 / 255.,
        b: rgb.b as f32 / 255.,
        a: 1.,
    }
    .into()
}
