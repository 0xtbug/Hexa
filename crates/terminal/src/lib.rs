//! Terminal element for Hexa.
//!
//! `alacritty_terminal` owns the VT state machine and the PTY; this crate paints
//! its grid with GPUI Kit and feeds keyboard input back to the PTY. Colors come
//! from the active GPUI Kit theme, so the terminal follows `themes/hexa.json`.

mod guard;
mod highlight;
mod input;
mod palette;
mod scheme;
mod view;

pub use guard::{LineAction, LineText};
pub use highlight::{Highlight, HighlightColor, set_plugin_highlights};
pub use scheme::{
    FONT_SIZES, PluginStyle, Scheme, TerminalStyle, register_plugin_schemes, scheme, schemes,
    unregister_plugin_schemes, user_themes_dir,
};
pub use view::{LocalProgram, OutputTap, RemoteIo, TerminalEvent, TerminalView, init};
