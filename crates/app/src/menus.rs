//! The macOS menu bar: Hexa, File, Edit and Window. Every item dispatches
//! an action, so the menu doubles as the app's app-level command surface;
//! [`init`] also binds the global shortcuts and registers the OS actions.

use gpui_kit::{App, component::WindowExt as _};

use crate::workspace::Workspace;

#[cfg(target_os = "macos")]
use gpui_kit::KeyBinding;

#[cfg(any(target_os = "macos", test))]
use gpui_kit::{
    Menu, MenuItem, OsAction, SystemMenuType,
    base::input::{Copy, Cut, Paste, SelectAll},
};
#[cfg(any(target_os = "macos", test))]
use hexa_i18n::t;

#[cfg(any(target_os = "macos", test))]
use crate::workspace::{CloseTab, CloseWindow, NewTab, OpenLocalTerminal, ShowAbout, ShowSettings};

#[cfg(any(target_os = "macos", test))]
gpui_kit::actions!(hexa, [Quit, Hide, HideOthers, Minimize]);

/// Registers the global app actions and the native menu bar on macOS.
/// The Close Tab/Window handlers are global (bubble phase) so that Cmd+W,
/// Cmd+Shift+W and the File menu still work while a dialog — a sibling
/// subtree of `Workspace` mounted on `Root` — owns focus.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &crate::workspace::CloseWindow, cx| {
        let Some(handle) = cx.active_window() else {
            return;
        };
        // Deferred: dispatch already holds the window out of the map, so a
        // nested `handle.update` would miss it ("window not found").
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
    });
    cx.on_action(|_: &crate::workspace::CloseTab, cx| {
        let Some(handle) = cx.active_window() else {
            return;
        };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                if window.has_active_dialog(cx) {
                    window.close_dialog(cx);
                    return;
                }
                let root = gpui_kit::base::Root::read(window, cx);
                let Ok(ws) = root.view().clone().downcast::<Workspace>() else {
                    return;
                };
                ws.update(cx, |this, cx| this.close_active_tab(window, cx));
            });
        });
    });
    #[cfg(target_os = "macos")]
    {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &Minimize, cx| {
            if let Some(handle) = cx.active_window() {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.minimize_window());
                });
            }
        });
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("cmd-alt-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
        sync(cx);
    }
}

/// Rebuilds the menu bar from the current language or keymap. No-op off
/// macOS.
pub(crate) fn sync(cx: &App) {
    #[cfg(target_os = "macos")]
    cx.set_menus(build_macos_menus());
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// The four macOS menus. The top-level names stay literal, English included:
/// gpui-pre-macos calls `setWindowsMenu:` on the menu named `"Window"`.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_menus() -> Vec<Menu> {
    vec![
        Menu::new("Hexa").items([
            MenuItem::action(t("About Hexa", "Tentang Hexa"), ShowAbout),
            MenuItem::action(t("Settings…", "Pengaturan…"), ShowSettings),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(t("Hide Hexa", "Sembunyikan Hexa"), Hide),
            MenuItem::action(t("Hide Others", "Sembunyikan Lainnya"), HideOthers),
            MenuItem::separator(),
            MenuItem::action(t("Quit Hexa", "Keluar Hexa"), Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action(t("New Tab", "Tab Baru"), NewTab),
            MenuItem::action(
                t("New Local Terminal", "Terminal Lokal Baru"),
                OpenLocalTerminal,
            ),
            MenuItem::separator(),
            MenuItem::action(t("Close Tab", "Tutup Tab"), CloseTab),
            MenuItem::action(t("Close Window", "Tutup Jendela"), CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action(t("Cut", "Potong"), Cut, OsAction::Cut),
            MenuItem::os_action(t("Copy", "Salin"), Copy, OsAction::Copy),
            MenuItem::os_action(t("Paste", "Tempel"), Paste, OsAction::Paste),
            MenuItem::os_action(
                t("Select All", "Pilih Semua"),
                SelectAll,
                OsAction::SelectAll,
            ),
        ]),
        Menu::new("Window").items([MenuItem::action(t("Minimize", "Perkecil"), Minimize)]),
    ]
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::input::{Copy, Cut, Paste, SelectAll};
    use gpui_kit::{Menu, MenuItem, OsAction, SystemMenuType};

    use super::build_macos_menus;
    use super::{Hide, HideOthers, Minimize, Quit};
    use crate::workspace::{
        CloseTab, CloseWindow, NewTab, OpenLocalTerminal, ShowAbout, ShowSettings,
    };

    fn menu_named<'a>(menus: &'a [Menu], name: &str) -> &'a Menu {
        menus
            .iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("no {name:?} menu"))
    }

    /// The action behind a menu item, if it carries one.
    fn item_action(item: &MenuItem) -> Option<Box<dyn gpui_kit::Action>> {
        match item {
            MenuItem::Action { action, .. } => Some(action.boxed_clone()),
            _ => None,
        }
    }

    fn has_action(menu: &Menu, expected: &dyn gpui_kit::Action) -> bool {
        menu.items
            .iter()
            .filter_map(item_action)
            .any(|a| a.partial_eq(expected))
    }

    fn item_with_os_action(menu: &Menu, os_action: OsAction) -> &MenuItem {
        menu.items
            .iter()
            .find(|item| matches!(item, MenuItem::Action { os_action: Some(found), .. } if *found == os_action))
            .unwrap_or_else(|| panic!("no item with that OsAction"))
    }

    #[test]
    fn has_four_menus_with_literal_names() {
        let menus = build_macos_menus();
        let names: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(names, ["Hexa", "File", "Edit", "Window"]);
    }

    #[test]
    fn app_menu_carries_about_settings_services_hide_and_quit() {
        let menus = build_macos_menus();
        let hexa = menu_named(&menus, "Hexa");
        assert!(has_action(hexa, &ShowAbout));
        assert!(has_action(hexa, &ShowSettings));
        assert!(has_action(hexa, &Hide));
        assert!(has_action(hexa, &HideOthers));
        assert!(has_action(hexa, &Quit));
        assert!(hexa.items.iter().any(|item| matches!(
            item,
            MenuItem::SystemMenu(menu) if menu.menu_type == SystemMenuType::Services
        )));
    }

    #[test]
    fn file_menu_carries_new_tab_terminal_close_tab_and_window() {
        let menus = build_macos_menus();
        let file = menu_named(&menus, "File");
        assert!(has_action(file, &NewTab));
        assert!(has_action(file, &OpenLocalTerminal));
        assert!(has_action(file, &CloseTab));
        assert!(has_action(file, &CloseWindow));
    }

    #[test]
    fn edit_menu_pairs_os_actions_with_input_actions() {
        let menus = build_macos_menus();
        let edit = menu_named(&menus, "Edit");
        let cut = item_with_os_action(edit, OsAction::Cut);
        assert!(item_action(cut).unwrap().partial_eq(&Cut));
        let copy = item_with_os_action(edit, OsAction::Copy);
        assert!(item_action(copy).unwrap().partial_eq(&Copy));
        let paste = item_with_os_action(edit, OsAction::Paste);
        assert!(item_action(paste).unwrap().partial_eq(&Paste));
        let select_all = item_with_os_action(edit, OsAction::SelectAll);
        assert!(item_action(select_all).unwrap().partial_eq(&SelectAll));
    }

    #[test]
    fn window_menu_carries_minimize() {
        let menus = build_macos_menus();
        let window = menu_named(&menus, "Window");
        assert!(has_action(window, &Minimize));
    }
}
