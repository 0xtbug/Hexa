//! Backup and restore: everything Hexa keeps, in one file locked with a
//! password the user picks.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::*;
use hexa_vault::Vault;
use zeroize::Zeroizing;

/// Runs after a restore, so open pages can reload.
pub type AfterRestore = Rc<dyn Fn(&mut Window, &mut App)>;

/// The shortest backup password accepted.
const MIN_PASSWORD: usize = 8;

fn password_input(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder(placeholder)
    })
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

fn note(text: &'static str, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// Asks for a backup password, then where to save the file.
pub fn ask_backup(vault: Entity<Vault>, window: &mut Window, cx: &mut App) {
    let password = password_input(
        hexa_i18n::t("Backup password", "Password backup"),
        window,
        cx,
    );
    let confirm = password_input(hexa_i18n::t("Type it again", "Ketik ulang"), window, cx);
    let first = password.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (password, confirm, vault) = (password.clone(), confirm.clone(), vault.clone());
        dialog
            .bg(hexa_theme::solid_background(cx))
            .title(hexa_i18n::t("Back up Hexa", "Backup Hexa"))
            .close_button(false)
            .child(
                v_flex()
                    .gap_2()
                    .child(note(
                        hexa_i18n::t(
                            "The backup opens only with this password. Keep it somewhere safe.",
                            "Backup hanya bisa dibuka dengan password ini. Simpan di tempat aman.",
                        ),
                        cx,
                    ))
                    .child(Input::new(&password))
                    .child(Input::new(&confirm)),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("cancel-backup")
                            .label(hexa_i18n::t("Cancel", "Batal"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save-backup")
                            .primary()
                            .label(hexa_i18n::t("Save backup…", "Simpan backup…"))
                            .on_click(move |_, window, cx| {
                                let typed = Zeroizing::new(password.read(cx).value().to_string());
                                let again = Zeroizing::new(confirm.read(cx).value().to_string());
                                let problem = if typed.chars().count() < MIN_PASSWORD {
                                    Some(hexa_i18n::t(
                                        "Use at least 8 characters",
                                        "Pakai minimal 8 karakter",
                                    ))
                                } else if *typed != *again {
                                    Some(hexa_i18n::t(
                                        "The two passwords are not the same",
                                        "Kedua password tidak sama",
                                    ))
                                } else {
                                    None
                                };
                                if let Some(problem) = problem {
                                    window.push_notification(Notification::warning(problem), cx);
                                    return;
                                }
                                window.close_dialog(cx);
                                save_backup(vault.clone(), typed, window, cx);
                            }),
                    ),
            )
    });
    window.defer(cx, move |window, cx| {
        first.update(cx, |s, cx| s.focus(window, cx))
    });
}

fn save_backup(
    vault: Entity<Vault>,
    password: Zeroizing<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let path = cx.prompt_for_new_path(&home(), Some("hexa-backup.hexa"));
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = path.await else {
            return;
        };
        _ = handle.update(cx, |_, window, cx| {
            let result = vault
                .read(cx)
                .backup(&password)
                .and_then(|bytes| std::fs::write(&path, bytes).map_err(Into::into));
            let notification = match result {
                Ok(()) => Notification::success(hexa_i18n::tf!(
                    "Backup saved to {}",
                    "Backup disimpan di {}",
                    path.display()
                )),
                Err(err) => Notification::error(err.to_string()),
            };
            window.push_notification(notification, cx);
        });
    })
    .detach();
}

/// Picks a backup file, asks for its password and puts it back. `done`
/// runs after a restore, so open pages can reload.
pub fn ask_restore(vault: Entity<Vault>, done: AfterRestore, window: &mut Window, cx: &mut App) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(hexa_i18n::t("Restore", "Pulihkan").into()),
    });
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = paths.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        _ = handle.update(cx, |_, window, cx| match std::fs::read(&path) {
            Ok(bytes) => confirm_restore(vault, Rc::new(bytes), done, window, cx),
            Err(err) => window.push_notification(Notification::error(err.to_string()), cx),
        });
    })
    .detach();
}

fn confirm_restore(
    vault: Entity<Vault>,
    bytes: Rc<Vec<u8>>,
    done: AfterRestore,
    window: &mut Window,
    cx: &mut App,
) {
    let password = password_input(
        hexa_i18n::t("Backup password", "Password backup"),
        window,
        cx,
    );
    let first = password.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (password, vault, bytes, done) = (password.clone(), vault.clone(), bytes.clone(), done.clone());
        dialog
            .bg(hexa_theme::solid_background(cx))
            .title(hexa_i18n::t("Restore backup", "Pulihkan backup"))
            .close_button(false)
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div().text_sm().text_color(cx.theme().warning).child(hexa_i18n::t(
                            "This replaces every host, key, password, snippet and setting here with the ones in the backup.",
                            "Ini mengganti semua host, key, password, snippet dan pengaturan di sini dengan isi backup.",
                        )),
                    )
                    .child(Input::new(&password)),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("cancel-restore")
                            .label(hexa_i18n::t("Cancel", "Batal"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("restore-backup")
                            .danger()
                            .label(hexa_i18n::t("Restore", "Pulihkan"))
                            .on_click(move |_, window, cx| {
                                let typed = Zeroizing::new(password.read(cx).value().to_string());
                                match vault.update(cx, |v, cx| v.restore(&bytes, &typed, cx)) {
                                    Ok(()) => {
                                        window.close_dialog(cx);
                                        done(window, cx);
                                        window.push_notification(
                                            Notification::success(hexa_i18n::t(
                                                "Backup restored. Restart Hexa so every page shows it.",
                                                "Backup dipulihkan. Buka ulang Hexa supaya semua halaman memuatnya.",
                                            )),
                                            cx,
                                        );
                                    }
                                    Err(err) => window.push_notification(Notification::error(err.to_string()), cx),
                                }
                            }),
                    ),
            )
    });
    window.defer(cx, move |window, cx| {
        first.update(cx, |s, cx| s.focus(window, cx))
    });
}
