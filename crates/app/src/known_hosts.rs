//! Known Hosts: the server keys Hexa has trusted, and a way to forget one.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;
use hexa_session::HostKey;
use hexa_store::{KnownHost, Store};
use hexa_theme::ui;

pub struct KnownHostsView {
    store: Rc<Store>,
}

impl KnownHostsView {
    pub fn new(store: Rc<Store>) -> Self {
        Self { store }
    }

    fn confirm_forget(&self, known: &KnownHost, window: &mut Window, cx: &mut Context<Self>) {
        let title: SharedString =
            hexa_i18n::tf!("Forget the key for {}?", "Lupakan kunci {}?", known.host).into();
        let (host, port) = (known.host.clone(), known.port);
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let this = this.clone();
            let host = host.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .description(hexa_i18n::t(
                    "The next connection to this host will ask about its fingerprint again.",
                    "Koneksi berikutnya ke host ini akan menanyakan fingerprint lagi.",
                ))
                .confirm()
                .cancel_text(hexa_i18n::t("Cancel", "Batal"))
                .ok_text(hexa_i18n::t("Forget", "Lupakan"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        let _ = this.store.delete_known_host(&host, port);
                        cx.notify();
                    });
                    true
                })
        });
    }
}

impl Render for KnownHostsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let known = self.store.known_hosts().unwrap_or_default();
        let empty = known.is_empty();
        let columns = ui::columns(ui::page_width(window), window);
        let cards: Vec<AnyElement> = known
            .into_iter()
            .enumerate()
            .map(|(ix, k)| {
                let target = if k.port == 22 {
                    k.host.clone()
                } else {
                    format!("[{}]:{}", k.host, k.port)
                };
                let group: SharedString = format!("known-card-{ix}").into();
                let for_forget = k.clone();
                ui::card(
                    ("known", ix),
                    group.clone(),
                    (IconName::FingerprintPattern, None),
                    target,
                    format!("{} {}", k.key_type, k.fingerprint),
                    cx,
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .invisible()
                        .group_hover(group, |this| this.visible())
                        .child(
                            Button::new(("forget", ix))
                                .small()
                                .ghost()
                                .icon(IconName::Trash)
                                .tooltip(hexa_i18n::t("Forget key", "Lupakan kunci"))
                                .accessibility_label(hexa_i18n::t("Forget key", "Lupakan kunci"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_forget(&for_forget, window, cx)
                                })),
                        ),
                )
                .into_any_element()
            })
            .collect();

        v_flex().size_full().child(if empty {
            ui::empty_state(
                IconName::FingerprintPattern,
                hexa_i18n::t("No known hosts yet", "Belum ada host yang dikenali"),
                hexa_i18n::t(
                    "Server keys are saved here once you trust a host on first connect.",
                    "Kunci server tersimpan di sini setelah koneksi pertama ke host dipercayai.",
                ),
                cx,
            )
            .into_any_element()
        } else {
            ui::page_body("known-hosts")
                .child(ui::section("Known Hosts", ui::grid(columns, cards)))
                .into_any_element()
        })
    }
}

/// A server key Hexa has not seen, or one that changed, waiting for the
/// user to trust it or not.
pub struct HostKeyPrompt {
    pub title: SharedString,
    pub description: SharedString,
    /// The key (and, when it changed, the saved one) to compare.
    pub fingerprint: SharedString,
    /// The key differs from the saved one: a warning, not a question.
    pub changed: bool,
    reply: RefCell<Option<oneshot::Sender<bool>>>,
    record: KnownHost,
    store: Rc<Store>,
}

impl HostKeyPrompt {
    /// Checks a server's key: a known one is accepted at once (`None`);
    /// a new or changed one needs an answer. `name` is what the user
    /// calls the host.
    pub fn check(
        name: &str,
        key: HostKey,
        reply: oneshot::Sender<bool>,
        host: &str,
        port: u16,
        store: Rc<Store>,
    ) -> Option<Self> {
        // With host chaining the jump host's key comes first; it names itself.
        let chained = key.host.clone();
        let (host, port) = if chained.is_empty() {
            (host, port)
        } else {
            (chained.as_str(), key.port)
        };
        let known = store.known_host(host, port).ok().flatten();
        if let Some(known) = &known
            && known.fingerprint == key.fingerprint
        {
            let _ = reply.send(true);
            return None;
        }
        let target = if port == 22 {
            host.to_string()
        } else {
            format!("{host}:{port}")
        };
        let changed = known.is_some();
        let fingerprint: SharedString = match &known {
            Some(old) => hexa_i18n::tf!(
                "Saved:   {} {}\nNow:     {} {}",
                "Tersimpan: {} {}\nSekarang:  {} {}",
                old.key_type,
                old.fingerprint,
                key.key_type,
                key.fingerprint
            ),
            None => format!("{} {}", key.key_type, key.fingerprint),
        }
        .into();
        let (title, description): (SharedString, SharedString) = if changed {
            (
                hexa_i18n::tf!("Host key for {name} changed", "Kunci host {name} berubah").into(),
                hexa_i18n::t("The server sent a different key from the saved one. The server may have been reinstalled, or someone may be intercepting the connection. Continue only if you know why.", "Server mengirim kunci yang berbeda dari yang tersimpan. Ini bisa berarti server diinstal ulang, atau ada yang menyadap koneksi. Lanjutkan hanya kalau kamu tahu sebabnya.").into(),
            )
        } else {
            (
                hexa_i18n::tf!("Are you sure you want to connect to {target}?", "Yakin mau tersambung ke {target}?").into(),
                hexa_i18n::t("This is the first connection to this host. Compare the fingerprint below with the one from the server admin.", "Ini pertama kali Hexa tersambung ke host ini. Cocokkan fingerprint di bawah dengan yang diberikan admin server.").into(),
            )
        };
        let record = KnownHost {
            host: host.to_string(),
            port,
            key_type: key.key_type.clone(),
            fingerprint: key.fingerprint.clone(),
            first_seen: now(),
        };
        Some(Self {
            title,
            description,
            fingerprint,
            changed,
            reply: RefCell::new(Some(reply)),
            record,
            store,
        })
    }

    /// Whether the answer has been given.
    pub fn answered(&self) -> bool {
        self.reply.borrow().is_none()
    }

    /// Answers once. `save` keeps the key for next time; a key that could
    /// not be saved is reported on `window`.
    pub fn answer(&self, trust: bool, save: bool, window: &mut Window, cx: &mut App) {
        let Some(reply) = self.reply.borrow_mut().take() else {
            return;
        };
        if trust
            && save
            && let Err(err) = self.store.save_known_host(&self.record)
        {
            window.push_notification(
                hexa_i18n::tf!(
                    "Host key not saved: {err}",
                    "Kunci host tidak tersimpan: {err}"
                ),
                cx,
            );
        }
        let _ = reply.send(trust);
    }
}

impl Drop for HostKeyPrompt {
    /// A prompt dropped unanswered (its tab closed) refuses the key.
    fn drop(&mut self) {
        if let Some(reply) = self.reply.get_mut().take() {
            let _ = reply.send(false);
        }
    }
}

/// Checks a server's key against the saved ones, asking in a dialog when it
/// is new or changed. Used where there is no terminal to ask in (SFTP and
/// port forwards).
#[allow(clippy::too_many_arguments)]
pub fn verify_host_key(
    name: &str,
    key: HostKey,
    reply: oneshot::Sender<bool>,
    host: &str,
    port: u16,
    store: Rc<Store>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(prompt) = HostKeyPrompt::check(name, key, reply, host, port, store) else {
        return;
    };
    let prompt = Rc::new(prompt);
    // A plain dialog on purpose: an alert dialog confirms on Enter, and
    // a key typed as this pops up must not trust a host. Esc, the close
    // button or dropping the dialog all count as "no".
    window.open_dialog(cx, move |dialog, _, cx| {
        let accept = prompt.clone();
        let reject = prompt.clone();
        let dismissed = prompt.clone();
        let theme = cx.theme();
        let ok_text = if prompt.changed {
            hexa_i18n::t("Replace saved key", "Ganti kunci tersimpan")
        } else {
            hexa_i18n::t("Add and continue", "Simpan dan lanjut")
        };
        dialog
            .bg(hexa_theme::solid_background(cx))
            .title(
                h_flex()
                    .gap_2()
                    .child(if prompt.changed {
                        Icon::new(IconName::TriangleAlert).text_color(theme.danger)
                    } else {
                        Icon::new(IconName::ShieldCheck).text_color(theme.muted_foreground)
                    })
                    .child(prompt.title.clone()),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(prompt.description.clone()),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(prompt.fingerprint.clone()),
                    ),
            )
            .on_close(move |_, window, cx| dismissed.answer(false, false, window, cx))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("reject")
                            .label(hexa_i18n::t("Close", "Tutup"))
                            .on_click(move |_, window, cx| {
                                reject.answer(false, false, window, cx);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("trust")
                            .with_variant(if prompt.changed {
                                ButtonVariant::Danger
                            } else {
                                ButtonVariant::Primary
                            })
                            .label(ok_text)
                            .on_click(move |_, window, cx| {
                                accept.answer(true, true, window, cx);
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
