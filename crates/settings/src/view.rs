//! The Settings page: theme preference and the searchable shortcut list.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_i18n::Language;
use hexa_store::Store;
use hexa_terminal::TerminalStyle;
use hexa_theme::{Appearance, Backdrop, WindowLook};

use crate::keymap::{
    KeyCommand, apply_keymap, binding_text, is_overridden, set_shortcut, shortcut_of,
};

/// The keymap changed; views showing shortcut hints may want to redraw.
pub struct SettingsEvent;

/// Asks the app to back everything up, or to put a backup back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupRequest {
    Backup,
    Restore,
}

pub struct SettingsView {
    store: Rc<Store>,
    commands: Rc<Vec<KeyCommand>>,
    search: Entity<InputState>,
    /// Window opacity in percent.
    opacity: Entity<SliderState>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}
impl EventEmitter<BackupRequest> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsView {
    pub fn new(
        store: Rc<Store>,
        commands: Rc<Vec<KeyCommand>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(hexa_i18n::t(
                "Search commands or keys…",
                "Cari perintah atau tombol…",
            ))
        });
        let percent = crate::window_look(&store).opacity * 100.;
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(WindowLook::MIN_OPACITY * 100.)
                .max(100.)
                .step(5.)
                .default_value(percent)
        });
        let subscriptions = vec![
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&opacity, |this: &mut Self, _, event: &SliderEvent, cx| {
                if let SliderEvent::Release(value) = event {
                    let look = WindowLook {
                        opacity: value.end() / 100.,
                        ..crate::window_look(&this.store)
                    };
                    crate::set_window_look(&this.store, look, cx);
                }
            }),
        ];
        Self {
            store,
            commands,
            search,
            opacity,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Focuses the shortcut search (from the command palette).
    pub fn search_focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }

    /// The commands changed: a plugin with some started or stopped.
    pub fn set_commands(&mut self, commands: Rc<Vec<KeyCommand>>, cx: &mut Context<Self>) {
        self.commands = commands;
        cx.notify();
    }

    /// Changes the command with this [`KeyCommand::key`]; the list may have
    /// changed since a dialog for it opened.
    fn set(&mut self, key: &str, shortcut: Option<&str>, cx: &mut Context<Self>) {
        let Some((ix, command)) = self
            .commands
            .iter()
            .enumerate()
            .find(|(_, c)| c.key() == key)
        else {
            return;
        };
        // A shortcut belongs to one command: the one that had it lets go.
        if let Some(shortcut) = shortcut.filter(|s| !s.is_empty()) {
            for (other_ix, other) in self.commands.iter().enumerate() {
                if other_ix != ix && shortcut_of(other, &self.store) == shortcut {
                    set_shortcut(other, Some(""), &self.store);
                }
            }
        }
        set_shortcut(command, shortcut, &self.store);
        apply_keymap(&self.commands, &self.store, cx);
        cx.emit(SettingsEvent);
        cx.notify();
    }

    fn edit_shortcut(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let commands = self.commands.clone();
        let store = self.store.clone();
        let capture = cx.new(|cx| ShortcutCapture::new(ix, commands, store, cx));
        let focus = capture.read(cx).focus_handle.clone();
        let title: SharedString = hexa_i18n::tf!(
            "Shortcut for \"{}\"",
            "Shortcut untuk \"{}\"",
            self.commands[ix].label()
        )
        .into();
        let key = self.commands[ix].key();
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (key_save, key_clear) = (key.clone(), key.clone());
            let save = capture.clone();
            let this_save = this.clone();
            let this_clear = this.clone();
            dialog
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .close_button(false)
                .child(capture.clone())
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("clear-shortcut")
                                .label(hexa_i18n::t("No shortcut", "Tanpa shortcut"))
                                .on_click(move |_, window, cx| {
                                    _ = this_clear
                                        .update(cx, |this, cx| this.set(&key_clear, Some(""), cx));
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("cancel")
                                .label(hexa_i18n::t("Cancel", "Batal"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("save")
                                .primary()
                                .label(hexa_i18n::t("Save", "Simpan"))
                                .on_click(move |_, window, cx| {
                                    let Some(shortcut) = save.read(cx).shortcut(cx) else {
                                        return;
                                    };
                                    _ = this_save.update(cx, |this, cx| {
                                        this.set(&key_save, Some(&shortcut), cx)
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
        window.defer(cx, move |window, cx| focus.focus(window, cx));
    }

    fn render_keys(shortcut: &str, cx: &App) -> AnyElement {
        match binding_text(shortcut, cx) {
            Some(strokes) => h_flex()
                .gap_1()
                .children(strokes.into_iter().map(Kbd::new))
                .into_any_element(),
            None => div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("—")
                .into_any_element(),
        }
    }

    fn render_shortcuts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self.search.read(cx).value().to_lowercase();
        let rows: Vec<AnyElement> = self
            .commands
            .iter()
            .enumerate()
            .filter_map(|(ix, command)| {
                let shortcut = shortcut_of(command, &self.store);
                let readable = binding_text(&shortcut, cx)
                    .map(|s| s.iter().map(Kbd::format).collect::<Vec<_>>().join(" "))
                    .unwrap_or_default();
                let matches = query.is_empty()
                    || command.label().to_lowercase().contains(&query)
                    || command.group().to_lowercase().contains(&query)
                    || shortcut.contains(&query)
                    || readable.to_lowercase().contains(&query);
                if !matches {
                    return None;
                }
                let overridden = is_overridden(command, &self.store);
                let key = command.key();
                Some(
                    h_flex()
                        .id(("shortcut", ix))
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(theme.radius)
                        .hover(|this| this.bg(theme.muted))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_sm().child(command.label()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(command.group()),
                                ),
                        )
                        .child(Self::render_keys(&shortcut, cx))
                        .child(
                            Button::new(("edit-shortcut", ix))
                                .small()
                                .ghost()
                                .icon(IconName::Pencil)
                                .tooltip(hexa_i18n::t("Change shortcut", "Ubah shortcut"))
                                .accessibility_label(hexa_i18n::t(
                                    "Change shortcut",
                                    "Ubah shortcut",
                                ))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_shortcut(ix, window, cx)
                                })),
                        )
                        .child(
                            Button::new(("reset-shortcut", ix))
                                .small()
                                .ghost()
                                .icon(IconName::RotateCcw)
                                .tooltip(hexa_i18n::t("Reset to default", "Kembalikan ke bawaan"))
                                .accessibility_label(hexa_i18n::t(
                                    "Reset to default",
                                    "Kembalikan ke bawaan",
                                ))
                                .disabled(!overridden)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.set(&key, None, cx)),
                                ),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        let none = rows.is_empty();

        v_flex()
            .gap_2()
            .child(
                Input::new(&self.search)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).small()),
            )
            .when(none, |this| {
                this.child(
                    div()
                        .p_2()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(hexa_i18n::tf!(
                            "No commands match \"{query}\"",
                            "Tidak ada perintah yang cocok dengan \"{query}\""
                        )),
                )
            })
            .children(rows)
    }
}

fn heading(text: &'static str) -> impl IntoElement {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let appearance = crate::appearance(&self.store);
        let selected = Appearance::ALL.iter().position(|a| *a == appearance);
        let look = crate::window_look(&self.store);
        let backdrop_ix = Backdrop::available()
            .iter()
            .position(|b| *b == look.backdrop);
        let language = crate::language(&self.store);
        let language_ix = Language::ALL.iter().position(|l| *l == language);

        v_flex()
            .id("settings")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scrollbar()
            .p_4()
            .gap_6()
            .child(
                v_flex()
                    .gap_2()
                    .max_w(rems(40.))
                    .child(heading(hexa_i18n::t("Appearance", "Tampilan")))
                    .child(
                        RadioGroup::horizontal("appearance")
                            .selected_index(selected)
                            .children(
                                Appearance::ALL
                                    .iter()
                                    .map(|a| Radio::new(a.as_str()).label(a.label())),
                            )
                            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                crate::set_appearance(&this.store, Appearance::ALL[*ix], window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .pt_2()
                            .text_sm()
                            .child(hexa_i18n::t("Window background", "Latar jendela")),
                    )
                    .child(
                        RadioGroup::horizontal("backdrop")
                            .selected_index(backdrop_ix)
                            .children(
                                Backdrop::available()
                                    .iter()
                                    .map(|b| Radio::new(b.as_str()).label(b.label())),
                            )
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                let look = WindowLook {
                                    backdrop: Backdrop::available()[*ix],
                                    ..crate::window_look(&this.store)
                                };
                                crate::set_window_look(&this.store, look, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .when(look.backdrop == Backdrop::Opaque, |d| {
                                        d.text_color(theme.muted_foreground)
                                    })
                                    .child(hexa_i18n::t("Opacity", "Kepekatan")),
                            )
                            .child(
                                div().w(rems(14.)).child(
                                    Slider::new(&self.opacity)
                                        .disabled(look.backdrop == Backdrop::Opaque),
                                ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{:.0}%", look.opacity * 100.)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t(
                                "Lets the desktop show through the window. Blurred and Mica depend on the system; where they aren't available the window stays solid or plain see-through.",
                                "Membuat desktop terlihat menembus jendela. Buram dan Mica bergantung pada sistem; jika tidak tersedia, jendela tetap solid atau transparan biasa.",
                            )),
                    )
                    .child(
                        Switch::new("animations")
                            .checked(crate::animations(&self.store))
                            .label(hexa_i18n::t("Animations", "Animasi"))
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                let _ = this.store.set_setting(crate::ANIMATIONS_KEY, Some(if *on { "1" } else { "0" }));
                                cx.emit(SettingsEvent);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t(
                                "Lets plugins draw effects such as falling snow over the window.",
                                "Membolehkan plugin menggambar efek seperti salju turun di atas jendela.",
                            )),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .max_w(rems(40.))
                    .child(heading("Language / Bahasa"))
                    .child(
                        RadioGroup::horizontal("language")
                            .selected_index(language_ix)
                            .children(
                                Language::ALL
                                    .iter()
                                    .map(|l| Radio::new(l.as_str()).label(l.label())),
                            )
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                crate::set_language(&this.store, Language::ALL[*ix], cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t(
                                "Some field hints change after Hexa restarts.",
                                "Sebagian petunjuk di kolom isian berubah setelah Hexa dibuka ulang.",
                            )),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .max_w(rems(40.))
                    .child(heading("Terminal"))
                    .child(
                        Switch::new("copy-on-select")
                            .checked(crate::copy_on_select(&self.store))
                            .label(hexa_i18n::t("Copy text on select", "Salin teks saat dipilih"))
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                let _ = this.store.set_setting(crate::COPY_ON_SELECT_KEY, Some(if *on { "1" } else { "0" }));
                                let style = TerminalStyle { copy_on_select: *on, ..TerminalStyle::get(cx) };
                                TerminalStyle::set(style, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t(
                                "When off, select with the mouse and copy with Ctrl+C (Cmd+C on a Mac).",
                                "Kalau mati, pilih teks dengan mouse lalu salin dengan Ctrl+C (Cmd+C di Mac).",
                            )),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .max_w(rems(40.))
                    .child(heading(hexa_i18n::t("Updates", "Pembaruan")))
                    .child(
                        Switch::new("auto-check-updates")
                            .checked(crate::auto_check_updates(&self.store))
                            .label(hexa_i18n::t("Check for updates automatically", "Cek pembaruan otomatis"))
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                let _ = this.store.set_setting(crate::UPDATE_CHECK_KEY, Some(if *on { "1" } else { "0" }));
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("auto-install-updates")
                            .checked(crate::auto_install_updates(&self.store))
                            .label(hexa_i18n::t(
                                "Download and install updates automatically",
                                "Unduh dan pasang pembaruan otomatis",
                            ))
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                let _ = this.store.set_setting(crate::UPDATE_INSTALL_KEY, Some(if *on { "1" } else { "0" }));
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("auto-update-plugins")
                            .checked(self.store.auto_update_plugins())
                            .label(hexa_i18n::t(
                                "Update plugins from the catalog automatically",
                                "Perbarui plugin dari katalog otomatis",
                            ))
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                let _ = this.store.set_auto_update_plugins(*on);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t(
                                "Hexa checks GitHub at startup and every 6 hours. An installed update takes effect after a restart.",
                                "Hexa mengecek GitHub saat dibuka dan setiap 6 jam. Pembaruan yang sudah dipasang berlaku setelah Hexa dibuka ulang.",
                            )),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .max_w(rems(40.))
                    .child(heading(hexa_i18n::t("Backup", "Backup")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t(
                                "One file with your hosts, groups, keys, passwords, snippets, forwards and settings, locked with a password you choose.",
                                "Satu file berisi host, grup, key, password, snippet, forward dan pengaturan, dikunci dengan password pilihanmu.",
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("backup")
                                    .icon(IconName::Download)
                                    .label(hexa_i18n::t("Back up…", "Backup…"))
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(BackupRequest::Backup))),
                            )
                            .child(
                                Button::new("restore")
                                    .icon(IconName::Upload)
                                    .label(hexa_i18n::t("Restore…", "Pulihkan…"))
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(BackupRequest::Restore))),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .max_w(rems(40.))
                    .child(heading("Shortcut"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t("Change the keys for Hexa commands. Changes apply and save right away.", "Ubah tombol untuk perintah Hexa. Perubahan langsung berlaku dan tersimpan.")),
                    )
                    .child(self.render_shortcuts(cx)),
            )
    }
}

/// Waits for the key combination to use.
struct ShortcutCapture {
    ix: usize,
    commands: Rc<Vec<KeyCommand>>,
    store: Rc<Store>,
    captured: Option<Keystroke>,
    focus_handle: FocusHandle,
}

impl ShortcutCapture {
    fn new(
        ix: usize,
        commands: Rc<Vec<KeyCommand>>,
        store: Rc<Store>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            ix,
            commands,
            store,
            captured: None,
            focus_handle: cx.focus_handle(),
        }
    }

    fn shortcut(&self, cx: &App) -> Option<String> {
        self.captured
            .as_ref()
            .map(|k| k.unparse(cx.platform_info().os))
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if matches!(
            keystroke.key.as_str(),
            "shift" | "control" | "alt" | "platform" | "function" | "capslock"
        ) {
            return;
        }
        // Esc and Tab keep their dialog meaning; plain letters would steal typing.
        let function_key = keystroke.key.len() > 1
            && keystroke.key.starts_with('f')
            && keystroke.key[1..].chars().all(|c| c.is_ascii_digit());
        if !keystroke.modifiers.modified() && !function_key {
            return;
        }
        let mut keystroke = keystroke.clone();
        keystroke.key_char = None;
        self.captured = Some(keystroke);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for ShortcutCapture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let shortcut = self.shortcut(cx);
        let conflict = shortcut.as_ref().and_then(|s| {
            self.commands
                .iter()
                .enumerate()
                .find(|(ix, c)| *ix != self.ix && shortcut_of(c, &self.store) == *s)
                .map(|(_, c)| c.label())
        });
        let focused = self.focus_handle.is_focused(window);

        v_flex()
            .gap_2()
            .child(
                div()
                    .id("shortcut-capture")
                    .track_focus(&self.focus_handle)
                    .on_key_down(cx.listener(Self::on_key_down))
                    .h(rems(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(if focused { theme.ring } else { theme.border })
                    .bg(theme.muted)
                    .child(match &self.captured {
                        Some(keystroke) => Kbd::new(keystroke.clone()).into_any_element(),
                        None => div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t("Press a key combination, e.g. Ctrl+Shift+K", "Tekan kombinasi tombol, mis. Ctrl+Shift+K"))
                            .into_any_element(),
                    }),
            )
            .when_some(conflict, |this, label| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(theme.warning)
                        .child(hexa_i18n::tf!("Already used by \"{label}\". Saving removes its shortcut.", "Sudah dipakai \"{label}\". Kalau disimpan, perintah itu jadi tanpa shortcut.")),
                )
            })
    }
}
