//! The plugin inspector: a plugin's log and its recent calls, for authors
//! working on one.

use std::time::{Duration, UNIX_EPOCH};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_i18n::t;

use crate::host::PluginHost;
use crate::{TraceEntry, TraceKind};

/// How often the inspector refreshes while it is open.
const REFRESH: Duration = Duration::from_millis(500);

/// How many log lines it shows.
const LOG_LINES: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Log,
    Calls,
}

pub struct InspectorView {
    host: Entity<PluginHost>,
    plugin_id: String,
    tab: Tab,
}

impl InspectorView {
    pub fn new(host: Entity<PluginHost>, plugin_id: String, cx: &mut Context<Self>) -> Self {
        // Stops when the view goes away with its dialog.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            host,
            plugin_id,
            tab: Tab::Calls,
        }
    }

    fn render_calls(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let entries = self.host.read(cx).trace(&self.plugin_id);
        if entries.is_empty() {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(t(
                    "No calls yet. Is the plugin turned on?",
                    "Belum ada panggilan. Apakah plugin menyala?",
                ))
                .into_any_element();
        }
        v_flex()
            .gap_0p5()
            .font_family("monospace")
            .text_xs()
            .children(entries.into_iter().rev().map(|entry| {
                let failed = entry.result.is_err();
                h_flex()
                    .gap_2()
                    .text_color(if failed {
                        theme.danger
                    } else {
                        theme.foreground
                    })
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground)
                            .child(clock(&entry)),
                    )
                    .child(div().w(px(14.)).flex_shrink_0().child(match entry.kind {
                        TraceKind::Event => "→",
                        TraceKind::Call => "←",
                    }))
                    .child(div().flex_shrink_0().child(entry.name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme.muted_foreground)
                            .child(line(&entry)),
                    )
            }))
            .into_any_element()
    }

    fn render_log(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let lines = self.host.read(cx).log_tail(&self.plugin_id, LOG_LINES);
        if lines.is_empty() {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(t("The log is empty.", "Log masih kosong."))
                .into_any_element();
        }
        v_flex()
            .font_family("monospace")
            .text_xs()
            .children(lines.into_iter().rev().map(|l| div().child(l)))
            .into_any_element()
    }
}

/// The time of day in UTC, to the second.
fn clock(entry: &TraceEntry) -> String {
    let secs = entry
        .at
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    )
}

/// The detail, the time taken and the error, if any.
fn line(entry: &TraceEntry) -> String {
    let mut parts = Vec::new();
    if !entry.detail.is_empty() {
        parts.push(entry.detail.clone());
    }
    if entry.kind == TraceKind::Event {
        parts.push(format!("{} µs", entry.micros));
    }
    if let Err(err) = &entry.result {
        parts.push(err.clone());
    }
    parts.join(" · ")
}

impl Render for InspectorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.tab;
        let tab_button = |id: &'static str, label: &'static str, value: Tab| {
            Button::new(id)
                .ghost()
                .small()
                .label(label)
                .selected(tab == value)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = value;
                    cx.notify();
                }))
        };
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_1()
                    .child(tab_button(
                        "inspector-calls",
                        t("Calls", "Panggilan"),
                        Tab::Calls,
                    ))
                    .child(tab_button("inspector-log", "Log", Tab::Log)),
            )
            .child(
                div()
                    .id("inspector-body")
                    .h(px(420.))
                    .overflow_y_scroll()
                    .map(|this| match tab {
                        Tab::Calls => this.child(self.render_calls(cx)),
                        Tab::Log => this.child(self.render_log(cx)),
                    }),
            )
    }
}
