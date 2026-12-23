//! Settings (PRD G-2, G-3): the theme preference and keybindings the user
//! can change and search. Both are stored in the `settings` table.

mod keymap;
mod view;

pub use keymap::{
    KeyCommand, PluginKeyCommand, RunPluginCommand, apply_keymap, binding_text, shortcut_of,
    with_plugin_commands,
};
pub use view::{BackupRequest, SettingsEvent, SettingsView};

use gpui_kit::{App, Window};
use hexa_store::Store;
use hexa_theme::{Appearance, Backdrop, WindowLook};

const THEME_KEY: &str = "theme";
const BACKDROP_KEY: &str = "window.backdrop";
const OPACITY_KEY: &str = "window.opacity";
/// The opacity a see-through backdrop starts at before the user moves the
/// slider: solid enough to read, clear enough to notice.
const DEFAULT_OPACITY: f32 = 0.85;
const LANGUAGE_KEY: &str = "language";

/// The stored theme preference (dark when unset).
/// The setting behind "Copy text on select".
pub const COPY_ON_SELECT_KEY: &str = "terminal.copy_on_select";

/// Whether selecting text in a terminal copies it right away.
pub fn copy_on_select(store: &Store) -> bool {
    store.setting(COPY_ON_SELECT_KEY).ok().flatten().as_deref() == Some("1")
}

/// The setting behind "Animations": plugin decorations such as falling
/// snow (on when unset).
pub const ANIMATIONS_KEY: &str = "appearance.animations";

/// Whether plugin decorations may animate.
pub fn animations(store: &Store) -> bool {
    store.setting(ANIMATIONS_KEY).ok().flatten().as_deref() != Some("0")
}

/// The setting behind "Check for updates automatically" (on when unset).
pub const UPDATE_CHECK_KEY: &str = "updates.auto_check";
/// The setting behind "Download and install updates automatically" (off
/// when unset).
pub const UPDATE_INSTALL_KEY: &str = "updates.auto_install";

/// Whether Hexa looks for a new version at startup and every few hours.
pub fn auto_check_updates(store: &Store) -> bool {
    store.setting(UPDATE_CHECK_KEY).ok().flatten().as_deref() != Some("0")
}

/// Whether a new version found by the automatic check is downloaded and
/// installed without asking first.
pub fn auto_install_updates(store: &Store) -> bool {
    store.setting(UPDATE_INSTALL_KEY).ok().flatten().as_deref() == Some("1")
}

pub fn appearance(store: &Store) -> Appearance {
    store
        .setting(THEME_KEY)
        .ok()
        .flatten()
        .map(|v| Appearance::parse(&v))
        .unwrap_or_default()
}

pub fn set_appearance(store: &Store, appearance: Appearance, window: &mut Window, cx: &mut App) {
    let _ = store.set_setting(THEME_KEY, Some(appearance.as_str()));
    hexa_theme::apply(appearance, Some(window), cx);
}

/// The stored window background (opaque when unset).
pub fn window_look(store: &Store) -> WindowLook {
    let read = |key| store.setting(key).ok().flatten();
    WindowLook {
        backdrop: read(BACKDROP_KEY).map_or_else(Backdrop::default, |v| Backdrop::parse(&v)),
        opacity: read(OPACITY_KEY)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(DEFAULT_OPACITY, |v| v.clamp(WindowLook::MIN_OPACITY, 1.0)),
    }
}

/// Saves `look` without applying it.
pub fn save_window_look(store: &Store, look: WindowLook) {
    let _ = store.set_setting(BACKDROP_KEY, Some(look.backdrop.as_str()));
    let _ = store.set_setting(OPACITY_KEY, Some(&format!("{:.2}", look.opacity)));
}

/// Saves `look` and applies it to every window.
pub fn set_window_look(store: &Store, look: WindowLook, cx: &mut App) {
    save_window_look(store, look);
    look.set(cx);
}

/// The stored interface language (English when unset).
pub fn language(store: &Store) -> hexa_i18n::Language {
    store
        .setting(LANGUAGE_KEY)
        .ok()
        .flatten()
        .map(|v| hexa_i18n::Language::parse(&v))
        .unwrap_or_default()
}

/// Stores and applies the language, then redraws every window so the new
/// text shows at once.
pub fn set_language(store: &Store, language: hexa_i18n::Language, cx: &mut App) {
    let _ = store.set_setting(LANGUAGE_KEY, Some(language.as_str()));
    hexa_i18n::set(language);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_look_round_trips_and_defaults() {
        let store = Store::open_in_memory().unwrap();
        let look = window_look(&store);
        assert_eq!(look.backdrop, Backdrop::Opaque);
        assert_eq!(look.opacity, DEFAULT_OPACITY);

        let mica = WindowLook {
            backdrop: Backdrop::Mica,
            opacity: 0.7,
        };
        save_window_look(&store, mica);
        assert_eq!(window_look(&store), mica);

        store.set_setting(OPACITY_KEY, Some("0.1")).unwrap();
        assert_eq!(window_look(&store).opacity, WindowLook::MIN_OPACITY);
        store.set_setting(OPACITY_KEY, Some("NaN")).unwrap();
        assert_eq!(window_look(&store).opacity, DEFAULT_OPACITY);
    }
}
