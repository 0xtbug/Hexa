//! Keybindings the user can change. Hexa commands are bound after GPUI
//! Kit's own bindings; an override replaces a command's default, and an
//! empty override leaves it without a shortcut.

use std::collections::HashSet;

use gpui_kit::*;
use hexa_store::Store;

/// Runs a plugin's command; its shortcuts are bound to this.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = hexa, no_json)]
pub struct RunPluginCommand {
    pub plugin: SharedString,
    pub command: SharedString,
}

/// A plugin's command, for [`with_plugin_commands`].
pub struct PluginKeyCommand {
    pub plugin_id: String,
    pub plugin_name: String,
    pub id: String,
    pub title: String,
    /// The shortcut the plugin suggests.
    pub shortcut: Option<String>,
}

/// A command that can have a shortcut.
pub struct KeyCommand {
    pub action: Box<dyn Action>,
    /// English and Indonesian text; read through [`Self::label`].
    pub labels: (SharedString, SharedString),
    pub groups: (SharedString, SharedString),
    /// GPUI keystroke syntax, e.g. `ctrl-shift-t`; empty for none.
    pub default: SharedString,
    /// What its override is stored under: the action's name, or for a
    /// plugin's command the plugin and command ids.
    key: SharedString,
}

impl Clone for KeyCommand {
    fn clone(&self) -> Self {
        Self {
            action: self.action.boxed_clone(),
            labels: self.labels.clone(),
            groups: self.groups.clone(),
            default: self.default.clone(),
            key: self.key.clone(),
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
            key: action.name().into(),
            action: Box::new(action),
            labels: (labels.0.into(), labels.1.into()),
            groups: (groups.0.into(), groups.1.into()),
            default: default.into(),
        }
    }

    /// The name shown for the command, in the current language.
    pub fn label(&self) -> SharedString {
        in_language(&self.labels)
    }

    pub fn group(&self) -> SharedString {
        in_language(&self.groups)
    }

    /// Tells the command apart from every other one.
    pub(crate) fn key(&self) -> SharedString {
        self.key.clone()
    }

    /// Whether a plugin added it.
    pub fn is_plugin(&self) -> bool {
        self.name() == RunPluginCommand::name_for_type()
    }

    pub fn name(&self) -> &'static str {
        self.action.name()
    }

    fn setting_key(&self) -> String {
        format!("keys.{}", self.key)
    }
}

fn in_language((en, id): &(SharedString, SharedString)) -> SharedString {
    if hexa_i18n::is_indonesian() { id } else { en }.clone()
}

/// `shortcut` spelled the way a captured one is, so equal keys compare
/// equal; `None` when it can't be read.
fn canonical(shortcut: &str, cx: &App) -> Option<String> {
    let os = cx.platform_info().os;
    let strokes: Option<Vec<String>> = shortcut
        .split_whitespace()
        .map(|s| Some(Keystroke::parse_with_os(s, os).ok()?.unparse(os)))
        .collect();
    strokes.map(|s| s.join(" ")).filter(|s| !s.is_empty())
}

/// `base` followed by the plugins' commands. A suggested shortcut that
/// something else already uses is left out: plugins never take keys over.
pub fn with_plugin_commands(
    base: &[KeyCommand],
    plugins: Vec<PluginKeyCommand>,
    store: &Store,
    cx: &App,
) -> Vec<KeyCommand> {
    let os = cx.platform_info().os;
    let ours: HashSet<&str> = base.iter().map(KeyCommand::name).collect();
    let mut taken: HashSet<String> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| {
            let name = b.action().name();
            !ours.contains(name) && name != RunPluginCommand::name_for_type()
        })
        .map(|b| {
            let strokes: Vec<String> = b
                .keystrokes()
                .iter()
                .map(|k| k.inner().unparse(os))
                .collect();
            strokes.join(" ")
        })
        .collect();
    let mut all = base.to_vec();
    taken.extend(
        all.iter()
            .filter_map(|c| canonical(&shortcut_of(c, store), cx)),
    );
    for plugin in plugins {
        let default = plugin
            .shortcut
            .and_then(|s| canonical(&s, cx))
            .filter(|s| !taken.contains(s))
            .unwrap_or_default();
        let label: SharedString = format!("{}: {}", plugin.plugin_name, plugin.title).into();
        let command = KeyCommand {
            key: format!("plugin.{}/{}", plugin.plugin_id, plugin.id).into(),
            action: Box::new(RunPluginCommand {
                plugin: plugin.plugin_id.into(),
                command: plugin.id.into(),
            }),
            labels: (label.clone(), label),
            groups: ("Plugins".into(), "Plugin".into()),
            default: default.into(),
        };
        taken.extend(canonical(&shortcut_of(&command, store), cx));
        all.push(command);
    }
    all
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
    let shortcut = shortcut.filter(|s| *s != command.default.as_ref());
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
    let mut ours: HashSet<&str> = commands.iter().map(KeyCommand::name).collect();
    // Also when the last plugin with commands is gone.
    ours.insert(RunPluginCommand::name_for_type());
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

#[cfg(test)]
mod tests {
    // Explicit imports: the `gpui_kit::*` glob in the parent carries GPUI's
    // `test` macro, which would shadow the built-in one.
    use gpui_kit::{Action as _, App, TestAppContext};
    use hexa_store::Store;

    use super::{
        KeyCommand, PluginKeyCommand, RunPluginCommand, apply_keymap, set_shortcut, shortcut_of,
        with_plugin_commands,
    };

    gpui_kit::actions!(keymap_tests, [Ours]);

    fn suggested(id: &str, shortcut: &str) -> PluginKeyCommand {
        PluginKeyCommand {
            plugin_id: "dev.test".into(),
            plugin_name: "Test".into(),
            id: id.into(),
            title: id.into(),
            shortcut: Some(shortcut.into()),
        }
    }

    fn base() -> Vec<KeyCommand> {
        vec![KeyCommand::new(
            Ours,
            ("Ours", "Kami"),
            ("App", "Aplikasi"),
            "ctrl-alt-t",
        )]
    }

    #[gpui_kit::test]
    fn plugins_never_take_a_used_shortcut(cx: &mut TestAppContext) {
        let store = Store::open_in_memory().unwrap();
        cx.update(|cx| {
            let plugins = || {
                vec![
                    suggested("free", "ctrl-alt-g"),
                    suggested("ours", "ctrl-alt-t"),
                    suggested("again", "ctrl-alt-g"),
                ]
            };
            let all = with_plugin_commands(&base(), plugins(), &store, cx);
            let defaults: Vec<&str> = all.iter().map(|c| c.default.as_ref()).collect();
            assert_eq!(defaults, ["ctrl-alt-t", "ctrl-alt-g", "", ""]);
            // Bound shortcuts of plugins don't count against themselves.
            apply_keymap(&all, &store, cx);
            let again = with_plugin_commands(&base(), plugins(), &store, cx);
            assert_eq!(again[1].default.as_ref(), "ctrl-alt-g");
        });
    }

    #[gpui_kit::test]
    fn a_stopped_plugin_takes_its_shortcut_along(cx: &mut TestAppContext) {
        let store = Store::open_in_memory().unwrap();
        cx.update(|cx| {
            let bound = |cx: &App| {
                let name = RunPluginCommand::name_for_type();
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                keymap
                    .bindings()
                    .filter(|b| b.action().name() == name)
                    .count()
            };
            let all = with_plugin_commands(&base(), vec![suggested("a", "ctrl-alt-g")], &store, cx);
            apply_keymap(&all, &store, cx);
            assert_eq!(bound(cx), 1);
            apply_keymap(&base(), &store, cx);
            assert_eq!(bound(cx), 0);
        });
    }

    #[gpui_kit::test]
    fn each_plugin_command_has_its_own_override(cx: &mut TestAppContext) {
        let store = Store::open_in_memory().unwrap();
        cx.update(|cx| {
            let plugins = vec![suggested("a", "ctrl-alt-g"), suggested("b", "ctrl-alt-h")];
            let all = with_plugin_commands(&base(), plugins, &store, cx);
            set_shortcut(&all[1], Some("ctrl-alt-j"), &store);
            assert_eq!(shortcut_of(&all[1], &store), "ctrl-alt-j");
            assert_eq!(shortcut_of(&all[2], &store), "ctrl-alt-h");
        });
    }
}
