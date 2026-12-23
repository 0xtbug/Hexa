//! Vault screens: first-time setup, unlock, and the identity list with its
//! add/import/generate dialogs.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, WindowExt as _,
    h_flex, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::keys::{KeyType, fingerprint};
use crate::model::{Identity, Vault, VaultEvent};
use hexa_store::IdentityKind;
use hexa_theme::ui;

pub struct VaultView {
    vault: Entity<Vault>,
    password: Entity<InputState>,
    error: Option<SharedString>,
    /// The open add panel (new key, generate key, new identity).
    panel: Option<Entity<IdentityForm>>,
    /// Filters the cards by name or username.
    search: Entity<InputState>,
    /// One card per row instead of a grid.
    as_list: bool,
    _subscriptions: Vec<Subscription>,
}

/// "RSA", "ED25519", "ECDSA" from an OpenSSH public key line.
fn key_kind(public_key: &str) -> Option<&'static str> {
    let algorithm = public_key.split_whitespace().next()?;
    Some(match algorithm {
        "ssh-ed25519" | "sk-ssh-ed25519@openssh.com" => "ED25519",
        "ssh-rsa" => "RSA",
        "ssh-dss" => "DSA",
        a if a.starts_with("ecdsa-") || a.starts_with("sk-ecdsa-") => "ECDSA",
        _ => return None,
    })
}

impl VaultView {
    pub fn new(vault: Entity<Vault>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(hexa_i18n::t("Old master password", "Master password lama"))
        });
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(hexa_i18n::t("Search", "Cari")));
        let subscriptions = vec![
            cx.subscribe(&vault, |_, _, _: &VaultEvent, cx| cx.notify()),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe_in(&password, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_password(window, cx);
                }
            }),
        ];
        Self {
            vault,
            password,
            error: None,
            panel: None,
            search,
            as_list: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn password_focus_handle(&self, cx: &App) -> FocusHandle {
        self.password.read(cx).focus_handle(cx)
    }

    fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.password.read(cx).value().to_string();
        match self.vault.update(cx, |v, cx| v.unlock(&password, cx)) {
            Ok(()) => {
                self.error = None;
                self.password
                    .update(cx, |s, cx| s.set_value("", window, cx));
            }
            Err(err) => self.error = Some(err.to_string().into()),
        }
        cx.notify();
    }

    /// Shown once, for a vault an older Hexa locked with a master
    /// password: after it is given, the vault opens on its own.
    fn render_gate(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let problem = self
            .vault
            .read(cx)
            .problem()
            .map(|p| SharedString::from(p.to_string()));
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .w_96()
                    .gap_3()
                    .child(Icon::new(IconName::KeyRound).text_color(theme.muted_foreground))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(hexa_i18n::t("One last time", "Sekali lagi saja")),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t(
                                "Hexa no longer uses a master password. Enter your old one once so your saved passwords and keys can open by themselves on this Windows account from now on.",
                                "Hexa tidak lagi memakai master password. Masukkan password lamamu sekali ini supaya password dan key tersimpan bisa terbuka sendiri di akun Windows ini mulai sekarang.",
                            )),
                    )
                    .child(Input::new(&self.password).mask_toggle())
                    .when_some(self.error.clone().or(problem), |this, error| {
                        this.child(div().text_sm().text_color(theme.danger).child(error))
                    })
                    .child(
                        Button::new("vault-submit")
                            .primary()
                            .label(hexa_i18n::t("Continue", "Lanjut"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.submit_password(window, cx)),
                            ),
                    ),
            )
    }

    fn open_form(&mut self, mode: FormMode, window: &mut Window, cx: &mut Context<Self>) {
        let vault = self.vault.clone();
        let form = cx.new(|cx| IdentityForm::new(mode, vault, window, cx));
        let focus = form.read(cx).name.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        cx.subscribe(&form, |this, _, _: &FormDone, cx| {
            this.panel = None;
            cx.notify();
        })
        .detach();
        self.panel = Some(form);
        cx.notify();
    }

    fn confirm_delete(&self, identity: &Identity, window: &mut Window, cx: &mut Context<Self>) {
        let vault = self.vault.clone();
        let id = identity.id;
        let title: SharedString =
            hexa_i18n::tf!("Delete \"{}\"?", "Hapus \"{}\"?", identity.name).into();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let vault = vault.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .description(hexa_i18n::t(
                    "Hosts that use this identity will need another one.",
                    "Host yang memakai identitas ini harus diberi identitas lain.",
                ))
                .confirm()
                .cancel_text(hexa_i18n::t("Cancel", "Batal"))
                .ok_text(hexa_i18n::t("Delete", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    if let Err(err) = vault.update(cx, |v, cx| v.delete(id, cx)) {
                        window.push_notification(Notification::error(err.to_string()), cx);
                    }
                    true
                })
        });
    }

    fn render_identity(&self, identity: Identity, cx: &mut Context<Self>) -> AnyElement {
        let detail = match identity.kind {
            IdentityKind::Password => match &identity.username {
                Some(user) => user.clone(),
                None => "Password".to_string(),
            },
            IdentityKind::Key => {
                let kind = identity.public_key.as_deref().and_then(key_kind);
                match kind {
                    Some(kind) => hexa_i18n::tf!("Type {kind}", "Tipe {kind}"),
                    None => identity
                        .public_key
                        .as_deref()
                        .and_then(fingerprint)
                        .unwrap_or_else(|| "Private key".into()),
                }
            }
        };
        let id = identity.id;
        let group: SharedString = format!("identity-card-{id}").into();
        let public_key = identity.public_key.clone();
        let for_menu = identity.clone();
        let this = cx.entity().downgrade();

        ui::card(
            ("identity", id as u64),
            group.clone(),
            (
                match identity.kind {
                    IdentityKind::Password => IconName::UserRound,
                    IdentityKind::Key => IconName::KeyRound,
                },
                None,
            ),
            identity.name.clone(),
            detail,
            cx,
        )
        .when_some(public_key, |this, key| {
            this.child(
                div()
                    .flex_shrink_0()
                    .invisible()
                    .group_hover(group.clone(), |this| this.visible())
                    .child(
                        Button::new(("copy", id as u64))
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .tooltip(hexa_i18n::t("Copy public key", "Salin public key"))
                            .accessibility_label(hexa_i18n::t(
                                "Copy public key",
                                "Salin public key",
                            ))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                cx.write_to_clipboard(ClipboardItem::new_string(key.clone()));
                                window.push_notification(
                                    hexa_i18n::t("Public key copied", "Public key disalin"),
                                    cx,
                                );
                            }),
                    ),
            )
        })
        .context_menu(move |menu, _, _| {
            let identity = for_menu.clone();
            let key = identity.public_key.clone();
            let this = this.clone();
            menu.when_some(key, |menu, key| {
                menu.item(
                    PopupMenuItem::new(hexa_i18n::t("Copy public key", "Salin public key"))
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(key.clone()));
                            window.push_notification(
                                hexa_i18n::t("Public key copied", "Public key disalin"),
                                cx,
                            );
                        }),
                )
            })
            .item(
                PopupMenuItem::new(hexa_i18n::t("Delete", "Hapus")).on_click(
                    move |_, window, cx| {
                        let identity = identity.clone();
                        let this = this.clone();
                        window.defer(cx, move |window, cx| {
                            _ = this
                                .update(cx, |this, cx| this.confirm_delete(&identity, window, cx));
                        });
                    },
                ),
            )
        })
        .into_any_element()
    }

    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let all = self.vault.read(cx).identities();
        let empty = all.is_empty();
        let identities: Vec<_> = all
            .into_iter()
            .filter(|i| {
                query.is_empty()
                    || i.name.to_lowercase().contains(&query)
                    || i.username
                        .as_deref()
                        .is_some_and(|u| u.to_lowercase().contains(&query))
            })
            .collect();
        let (keys, passwords): (Vec<_>, Vec<_>) = identities
            .into_iter()
            .partition(|i| i.kind == IdentityKind::Key);
        let keys: Vec<_> = keys
            .into_iter()
            .map(|i| self.render_identity(i, cx))
            .collect();
        let passwords: Vec<_> = passwords
            .into_iter()
            .map(|i| self.render_identity(i, cx))
            .collect();
        let columns = if self.as_list {
            1
        } else {
            ui::columns(ui::page_width(window), window)
        };
        let this = cx.entity().downgrade();
        let theme = cx.theme().clone();

        v_flex()
            .size_full()
            .child(
                ui::toolbar(cx)
                    .child(
                        ui::pill(cx)
                            .child(
                                Button::new("new-key")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Plus)
                                    .label(hexa_i18n::t("New key", "Key baru"))
                                    .dropdown_caret(true)
                                    .dropdown_menu(move |menu, _, _| {
                                        let open = |mode: FormMode| {
                                            let this = this.clone();
                                            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                                let this = this.clone();
                                                window.defer(cx, move |window, cx| {
                                                    _ = this.update(cx, |this, cx| {
                                                        this.open_form(mode, window, cx)
                                                    });
                                                });
                                            }
                                        };
                                        menu.item(
                                            PopupMenuItem::new(hexa_i18n::t("Import key", "Impor key"))
                                                .icon(Icon::new(IconName::Upload))
                                                .on_click(open(FormMode::ImportKey)),
                                        )
                                        .item(
                                            PopupMenuItem::new(hexa_i18n::t("Generate key", "Generate key"))
                                                .icon(Icon::new(IconName::Sparkles))
                                                .on_click(open(FormMode::Generate)),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        Button::new("add-password")
                            .small()
                            .ghost()
                            .icon(IconName::UserRound)
                            .label(hexa_i18n::t("Identity", "Identitas"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_form(FormMode::Password, window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .w(rems(14.))
                            .px_2()
                            .gap_1()
                            .items_center()
                            .rounded(theme.radius_lg)
                            .bg(theme.muted)
                            .child(Icon::new(IconName::Search).small().text_color(theme.muted_foreground))
                            .child(div().flex_1().child(Input::new(&self.search).small().appearance(false))),
                    )
                    .child(
                        ui::pill(cx)
                            .child(
                                Button::new("keys-grid")
                                    .small()
                                    .ghost()
                                    .icon(IconName::LayoutGrid)
                                    .selected(!self.as_list)
                                    .tooltip(hexa_i18n::t("Grid", "Grid"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.as_list = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("keys-list")
                                    .small()
                                    .ghost()
                                    .icon(IconName::List)
                                    .selected(self.as_list)
                                    .tooltip(hexa_i18n::t("List", "Daftar"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.as_list = true;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(if empty {
                ui::empty_state(
                    IconName::KeyRound,
                    hexa_i18n::t("Store keys and passwords", "Simpan key dan password"),
                    hexa_i18n::t("Generate an ed25519 key, import a private key, or save a login identity. Everything is encrypted on this device.", "Buat key ed25519, impor private key, atau simpan identitas login. Semuanya terenkripsi di perangkat ini."),
                    cx,
                )
                .into_any_element()
            } else {
                ui::page_body("identities")
                    .when(!keys.is_empty(), |this| {
                        this.child(ui::section("Keys", ui::grid(columns, keys)))
                    })
                    .when(!passwords.is_empty(), |this| {
                        this.child(ui::section("Identities", ui::grid(columns, passwords)))
                    })
                    .into_any_element()
            })
    }
}

impl Render for VaultView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vault = self.vault.read(cx);
        let unlocked = vault.is_unlocked();
        if !unlocked {
            self.panel = None;
        }
        div().size_full().map(|this| {
            if unlocked {
                this.child(
                    div()
                        .size_full()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(self.render_list(window, cx)),
                        )
                        .children(self.render_panel(cx)),
                )
            } else {
                this.child(self.render_gate(cx))
            }
        })
    }
}

impl VaultView {
    /// The add panel on the right, like the host editor.
    fn render_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.panel.clone()?;
        let theme = cx.theme().clone();
        let (mode, busy) = {
            let f = form.read(cx);
            (f.mode, f.busy)
        };
        let submit = form.clone();
        Some(
            v_flex()
                .id("identity-panel")
                .w(rems(24.))
                .h_full()
                .flex_shrink_0()
                .bg(theme.sidebar)
                .border_l_1()
                .border_color(theme.sidebar_border)
                .child(
                    h_flex()
                        .h(rems(3.25))
                        .px_4()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(mode.title()),
                        )
                        .child(
                            Button::new("close-identity-panel")
                                .ghost()
                                .small()
                                .icon(IconName::PanelRightClose)
                                .tooltip(hexa_i18n::t("Close", "Tutup"))
                                .accessibility_label(hexa_i18n::t("Close", "Tutup"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.panel = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("identity-panel-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .px_4()
                        .pb_4()
                        .child(form),
                )
                .child(
                    div().p_3().child(
                        Button::new("identity-panel-save")
                            .primary()
                            .w_full()
                            .loading(busy)
                            .disabled(busy)
                            .label(mode.action())
                            .on_click(move |_, window, cx| {
                                submit.update(cx, |f, cx| f.submit(window, cx));
                            }),
                    ),
                )
                .into_any_element(),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormMode {
    Password,
    ImportKey,
    Generate,
}

impl FormMode {
    fn title(self) -> &'static str {
        match self {
            Self::Password => hexa_i18n::t("New identity", "Identitas baru"),
            Self::ImportKey => hexa_i18n::t("New key", "Key baru"),
            Self::Generate => hexa_i18n::t("Generate key", "Generate key"),
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::Generate => hexa_i18n::t("Generate & save", "Generate & simpan"),
            _ => hexa_i18n::t("Save", "Simpan"),
        }
    }
}

/// The add form has saved; the panel can close.
struct FormDone;

/// The form inside the add/import/generate panel.
struct IdentityForm {
    mode: FormMode,
    vault: Entity<Vault>,
    name: Entity<InputState>,
    username: Entity<InputState>,
    secret: Entity<InputState>,
    key_text: Entity<TextareaState>,
    key_type: KeyType,
    busy: bool,
    error: Option<SharedString>,
}

impl EventEmitter<FormDone> for IdentityForm {}

impl IdentityForm {
    fn new(
        mode: FormMode,
        vault: Entity<Vault>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            mode,
            vault,
            name: cx
                .new(|cx| InputState::new(window, cx).placeholder(hexa_i18n::t("Label", "Label"))),
            username: cx.new(|cx| {
                InputState::new(window, cx).placeholder(match mode {
                    FormMode::Password => hexa_i18n::t("Username", "Nama pengguna"),
                    _ => hexa_i18n::t("Default username (optional)", "Username default (opsional)"),
                })
            }),
            secret: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder(match mode {
                        FormMode::ImportKey => hexa_i18n::t(
                            "Passphrase, if the key has one",
                            "Passphrase, kalau kuncinya punya",
                        ),
                        _ => "Password",
                    })
            }),
            key_text: cx.new(|cx| {
                TextareaState::new(window, cx).placeholder("-----BEGIN OPENSSH PRIVATE KEY-----")
            }),
            key_type: KeyType::Ed25519,
            busy: false,
            error: None,
        }
    }

    fn fail(&mut self, error: impl ToString, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error.to_string().into());
        cx.notify();
    }

    fn saved(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        window.push_notification(Notification::success(message), cx);
        cx.emit(FormDone);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = self.name.read(cx).value().trim().to_string();
        let username = self.username.read(cx).value().trim().to_string();
        let secret = self.secret.read(cx).value().to_string();
        let key_text = self.key_text.read(cx).value().to_string();
        if name.is_empty() {
            return self.fail(hexa_i18n::t("Label is required", "Label wajib diisi"), cx);
        }
        let saved_message = hexa_i18n::tf!("\"{}\" saved", "\"{}\" disimpan", name);
        let username = (!username.is_empty()).then_some(username);
        match self.mode {
            FormMode::Password => {
                if username.is_none() {
                    return self.fail(
                        hexa_i18n::t("Username is required", "Nama pengguna wajib diisi"),
                        cx,
                    );
                }
                match self
                    .vault
                    .update(cx, |v, cx| v.add_password(&name, username, &secret, cx))
                {
                    Ok(_) => self.saved(saved_message, window, cx),
                    Err(err) => self.fail(err, cx),
                }
            }
            FormMode::ImportKey => {
                if key_text.trim().is_empty() {
                    return self.fail(
                        hexa_i18n::t(
                            "Paste a private key or import a key file",
                            "Tempel private key atau impor file key",
                        ),
                        cx,
                    );
                }
                match self.vault.update(cx, |v, cx| {
                    v.add_key(&name, username, &key_text, Some(&secret), cx)
                }) {
                    Ok(_) => self.saved(saved_message, window, cx),
                    Err(err) => self.fail(err, cx),
                }
            }
            FormMode::Generate => {
                // RSA takes a while; keep the window responsive.
                self.busy = true;
                self.error = None;
                cx.notify();
                let key_type = self.key_type;
                let comment = format!("hexa:{name}");
                let task =
                    cx.background_spawn(async move { crate::keys::generate(key_type, &comment) });
                let message = hexa_i18n::tf!("Key \"{}\" created", "Key \"{}\" dibuat", name);
                cx.spawn_in(window, async move |this, cx| {
                    let parsed = task.await;
                    _ = this.update_in(cx, |this, window, cx| {
                        let result = parsed.and_then(|parsed| {
                            this.vault
                                .update(cx, |v, cx| v.add_generated(&name, username, parsed, cx))
                        });
                        match result {
                            Ok(_) => this.saved(message, window, cx),
                            Err(err) => this.fail(err, cx),
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn load_key_file(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                self.key_text
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                let empty = self.name.read(cx).value().trim().is_empty();
                if empty && let Some(stem) = path.file_stem() {
                    let stem = stem.to_string_lossy().into_owned();
                    self.name
                        .update(cx, |state, cx| state.set_value(stem, window, cx));
                }
                self.error = None;
                cx.notify();
            }
            Err(err) => self.fail(
                hexa_i18n::tf!(
                    "Could not read {}: {err}",
                    "{} tidak bisa dibaca: {err}",
                    path.display()
                ),
                cx,
            ),
        }
    }

    fn pick_key_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(hexa_i18n::t("Import", "Impor").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                _ = this.update_in(cx, |this, window, cx| this.load_key_file(&path, window, cx));
            }
        })
        .detach();
    }
}

fn field(label: &'static str, input: impl IntoElement, cx: &App) -> impl IntoElement {
    v_flex()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(input)
}

fn card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .gap_3()
        .p_3()
        .rounded(theme.radius_lg)
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
}

impl Render for IdentityForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.mode;
        let theme = cx.theme().clone();
        let tile = match mode {
            FormMode::Password => IconName::UserRound,
            _ => IconName::KeyRound,
        };
        v_flex()
            .gap_4()
            .child(
                card(cx).child(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .size_9()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(theme.radius)
                                .bg(theme.primary)
                                .text_color(theme.primary_foreground)
                                .child(Icon::new(tile)),
                        )
                        .child(div().flex_1().child(Input::new(&self.name))),
                ),
            )
            .when(mode == FormMode::Password, |this| {
                this.child(
                    card(cx)
                        .child(Input::new(&self.username))
                        .child(Input::new(&self.secret).mask_toggle()),
                )
            })
            .when(mode == FormMode::ImportKey, |this| {
                this.child(
                    card(cx)
                        .child(field(
                            hexa_i18n::t("Private key *", "Private key *"),
                            Textarea::new(&self.key_text).h_32(),
                            cx,
                        ))
                        .child(
                            v_flex()
                                .id("key-drop")
                                .gap_2()
                                .p_4()
                                .items_center()
                                .rounded(theme.radius_lg)
                                .border_2()
                                .border_dashed()
                                .border_color(theme.border)
                                .drag_over::<ExternalPaths>(|style, _, _, cx| {
                                    style.bg(cx.theme().drop_target).border_color(cx.theme().primary)
                                })
                                .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                                    if let Some(path) = paths.paths().first() {
                                        let path = path.clone();
                                        this.load_key_file(&path, window, cx);
                                    }
                                }))
                                .child(Icon::new(IconName::FileKey).text_color(theme.muted_foreground))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_center()
                                        .text_color(theme.muted_foreground)
                                        .child(hexa_i18n::t(
                                            "Drag and drop a private key file to import it. OpenSSH, PEM and PuTTY keys work.",
                                            "Seret dan lepas file private key untuk mengimpornya. Key OpenSSH, PEM dan PuTTY bisa.",
                                        )),
                                )
                                .child(
                                    Button::new("import-key-file")
                                        .small()
                                        .outline()
                                        .icon(IconName::Upload)
                                        .label(hexa_i18n::t("Import from key file", "Impor dari file key"))
                                        .on_click(cx.listener(|this, _, window, cx| this.pick_key_file(window, cx))),
                                ),
                        )
                        .child(field("Passphrase", Input::new(&self.secret).mask_toggle(), cx))
                        .child(field(hexa_i18n::t("Username", "Nama pengguna"), Input::new(&self.username), cx)),
                )
            })
            .when(mode == FormMode::Generate, |this| {
                let current = self.key_type;
                this.child(
                    card(cx)
                        .child(field(
                            hexa_i18n::t("Key type", "Jenis key"),
                            h_flex().gap_1().p_0p5().rounded(theme.radius).bg(theme.muted).children(
                                KeyType::ALL.iter().map(|kind| {
                                    let kind = *kind;
                                    Button::new(SharedString::from(format!("key-type-{}", kind.label())))
                                        .small()
                                        .flex_1()
                                        .when(kind == current, |b| b.primary())
                                        .when(kind != current, |b| b.ghost())
                                        .label(kind.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.key_type = kind;
                                            cx.notify();
                                        }))
                                }),
                            ),
                            cx,
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(self.key_type.hint()),
                        )
                        .child(field(hexa_i18n::t("Username", "Nama pengguna"), Input::new(&self.username), cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(hexa_i18n::t("Copy the public key from the list after it is created, then add it to ~/.ssh/authorized_keys on the server.", "Public key bisa disalin dari daftar setelah dibuat, lalu ditambahkan ke ~/.ssh/authorized_keys di server.")),
                        ),
                )
            })
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(theme.danger).child(error))
            })
    }
}
