//! Keybindings the user can change. Hexa commands are bound after GPUI
//! Kit's own bindings; an override replaces a command's default, and an
//! empty override leaves it without a shortcut.

use std::collections::HashSet;

use gpui_kit::*;
use hexa_store::Store;

/// A command that can have a shortcut.
pub struct KeyCommand {
    pub action: Box<dyn Action>,
    /// English and Indonesian text; read through [`Self::label`].
    pub labels: (&'static str, &'static str),
    pub groups: (&'static str, &'static str),
    /// GPUI keystroke syntax, e.g. `ctrl-shift-t`; empty for none.
    pub default: &'static str,
}

impl Clone for KeyCommand {
    fn clone(&self) -> Self {
        Self {
            action: self.action.boxed_clone(),
            labels: self.labels,
            groups: self.groups,
            default: self.default,
        }
    }
}

impl KeyCommand {
    pub fn new<A: Action>(
        action: A,
        labels: (&'static str, &'static str),
        groups: (&'static str, &'static str),
        default: &'static str,
    ) -> Self {
        Self {
            action: Box::new(action),
            labels,
            groups,
            default,
        }
    }

    /// The name shown for the command, in the current language.
    pub fn label(&self) -> &'static str {
        hexa_i18n::t(self.labels.0, self.labels.1)
    }

    pub fn group(&self) -> &'static str {
        hexa_i18n::t(self.groups.0, self.groups.1)
    }

    pub fn name(&self) -> &'static str {
        self.action.name()
    }

    fn setting_key(&self) -> String {
        format!("keys.{}", self.name())
    }
}

/// The shortcut a command has now: its override, or its default.
pub fn shortcut_of(command: &KeyCommand, store: &Store) -> String {
    store
        .setting(&command.setting_key())
        .ok()
        .flatten()
        .unwrap_or_else(|| command.default.to_string())
}

/// Stores a new shortcut (`None` goes back to the default, `Some("")`
/// removes it).
pub(crate) fn set_shortcut(command: &KeyCommand, shortcut: Option<&str>, store: &Store) {
    let shortcut = shortcut.filter(|s| *s != command.default);
    let _ = store.set_setting(&command.setting_key(), shortcut);
}

pub(crate) fn is_overridden(command: &KeyCommand, store: &Store) -> bool {
    store
        .setting(&command.setting_key())
        .ok()
        .flatten()
        .is_some()
}

/// Rebinds every command to its current shortcut, keeping all other
/// bindings (GPUI Kit's inputs, lists, dialogs) as they are.
pub fn apply_keymap(commands: &[KeyCommand], store: &Store, cx: &mut App) {
    let ours: HashSet<&str> = commands.iter().map(KeyCommand::name).collect();
    let kept: Vec<KeyBinding> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| !ours.contains(b.action().name()))
        .cloned()
        .collect();
    let mut bindings = kept;
    for command in commands {
        let shortcut = shortcut_of(command, store);
        if shortcut.is_empty() {
            continue;
        }
        match KeyBinding::load(
            &shortcut,
            command.action.boxed_clone(),
            None,
            false,
            None,
            cx,
        ) {
            Ok(binding) => bindings.push(binding),
            Err(err) => eprintln!(
                "hexa: ignoring shortcut {shortcut:?} for {}: {err}",
                command.name()
            ),
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

/// A shortcut as the user reads it on this platform (`Ctrl+Shift+T`).
pub fn binding_text(shortcut: &str, cx: &App) -> Option<Vec<Keystroke>> {
    if shortcut.is_empty() {
        return None;
    }
    let os = cx.platform_info().os;
    shortcut
        .split_whitespace()
        .map(|s| Keystroke::parse_with_os(s, os).ok())
        .collect()
}
