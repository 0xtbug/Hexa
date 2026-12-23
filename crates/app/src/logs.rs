//! Logs: every session and connection attempt, newest first, with how it
//! ended. A saved host's row connects again on click.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_i18n::{t, tf};
use hexa_store::{HistoryEntry, Store};
use hexa_theme::ui;

pub enum LogsEvent {
    /// Connect to this saved host again, the same way as before.
    Reconnect { host_id: i64, sftp: bool },
}

pub struct LogsView {
    store: Rc<Store>,
}

impl EventEmitter<LogsEvent> for LogsView {}

impl LogsView {
    pub fn new(store: Rc<Store>) -> Self {
        Self { store }
    }

    fn confirm_clear(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let this = this.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(t("Clear all logs?", "Hapus semua log?"))
                .description(t(
                    "The session history is removed from this device. Hosts and keys stay.",
                    "Riwayat sesi dihapus dari perangkat ini. Host dan key tetap ada.",
                ))
                .confirm()
                .cancel_text(t("Cancel", "Batal"))
                .ok_text(t("Clear", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        let _ = this.store.clear_history();
                        cx.notify();
                    });
                    true
                })
        });
    }

    fn render_row(
        &self,
        ix: usize,
        entry: HistoryEntry,
        now: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (icon, kind) = match entry.kind.as_str() {
            "local" => (
                IconName::SquareTerminal,
                t("Local terminal", "Terminal lokal"),
            ),
            "sftp" => (IconName::Folder, "SFTP"),
            "forward" => (IconName::Forward, "Port Forwarding"),
            _ => (IconName::Server, "SSH"),
        };
        let title = if entry.label.is_empty() {
            kind.to_string()
        } else {
            entry.label.clone()
        };
        let local = entry.kind == "local";
        let subtitle = if local {
            t("This computer", "Komputer ini").to_string()
        } else if entry.target.is_empty() {
            kind.to_string()
        } else {
            format!("{kind}, {}", entry.target)
        };
        let failed = entry.error.is_some();
        let (status_icon, status_color, status_text): (IconName, Hsla, SharedString) =
            match &entry.error {
                None if local => (
                    IconName::CircleCheck,
                    theme.success,
                    t("Opened", "Dibuka").into(),
                ),
                None => (
                    IconName::CircleCheck,
                    theme.success,
                    t("Connected", "Tersambung").into(),
                ),
                Some(e) if e.is_empty() => {
                    (IconName::CircleX, theme.danger, t("Failed", "Gagal").into())
                }
                Some(e) => (IconName::CircleX, theme.danger, e.clone().into()),
            };
        let reconnect = entry.host_id.filter(|_| entry.kind != "local");
        let sftp = entry.kind == "sftp";
        ui::card(
            ("log", ix),
            format!("log-{ix}"),
            (icon, failed.then_some(theme.danger.opacity(0.6))),
            title,
            subtitle,
            cx,
        )
        .when(reconnect.is_none(), |this| this.cursor_default())
        .when_some(reconnect, |this, host_id| {
            this.on_click(
                cx.listener(move |_, _, _, cx| cx.emit(LogsEvent::Reconnect { host_id, sftp })),
            )
        })
        .child(
            h_flex()
                .id(("log-status", ix))
                .flex_shrink_0()
                .max_w(rems(18.))
                .gap_2()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(if failed {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(status_text.clone()),
                )
                .child(Icon::new(status_icon).small().text_color(status_color))
                .child(div().flex_shrink_0().child(ago(now - entry.at)))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(status_text.clone())
                        .build(window, cx)
                }),
        )
        .into_any_element()
    }
}

/// "5 min ago" and the like.
fn ago(seconds: i64) -> String {
    let s = seconds.max(0);
    match s {
        0..60 => t("just now", "baru saja").to_string(),
        60..3600 => tf!("{} min ago", "{} mnt lalu", s / 60),
        3600..86400 => tf!("{} h ago", "{} jam lalu", s / 3600),
        _ => tf!("{} d ago", "{} hari lalu", s / 86400),
    }
}

impl Render for LogsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let history = self.store.history().unwrap_or_default();
        let now = HistoryEntry::now("", None, "", "", None).at;
        let empty = history.is_empty();
        let rows: Vec<AnyElement> = history
            .into_iter()
            .enumerate()
            .map(|(ix, entry)| self.render_row(ix, entry, now, cx))
            .collect();
        v_flex()
            .size_full()
            .child(
                ui::toolbar(cx).child(div().flex_1()).child(
                    Button::new("clear-logs")
                        .ghost()
                        .small()
                        .icon(IconName::Trash)
                        .label(t("Clear logs", "Hapus log"))
                        .disabled(empty)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.confirm_clear(window, cx)),
                        ),
                ),
            )
            .child(if empty {
                ui::empty_state(
                    IconName::Clock,
                    t("No logs yet", "Belum ada log"),
                    t(
                        "Session history and connection results will show up here.",
                        "Riwayat sesi dan hasil koneksi akan muncul di sini.",
                    ),
                    cx,
                )
                .into_any_element()
            } else {
                ui::page_body("logs")
                    .child(ui::section(
                        t("Logs", "Log"),
                        v_flex().gap_2().children(rows),
                    ))
                    .into_any_element()
            })
    }
}
