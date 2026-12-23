//! What plugins add to a window: the sessions they're told about, their
//! panels in the side panel, and the dialogs they open.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_forwarding::{ForwardState, Forwarder};
use hexa_plugin_host::{
    Approval, Capability, ForwardReport, GrantKey, Level, Panel, PluginHost, PluginHostEvent,
    SessionInfo, SessionKind, ThemeColors, Widget,
};
use hexa_store::ForwardRule;
use hexa_vault::Secret;
use zeroize::Zeroizing;

use super::{ActiveTab, SessionTab, Workspace};
use crate::ssh::SshState;

/// A plugin's panel, with the plugin's id.
type PluginPanel = (String, Panel);

/// Height of a panel chart.
const CHART_HEIGHT: f32 = 48.;

impl Workspace {
    /// Tells the plugins which sessions are open and which is in front. Only
    /// the active window speaks for the app; it sends again whenever what it
    /// would send changes, or when it becomes active.
    pub(super) fn sync_plugin_sessions(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            return;
        }
        let active = match self.active_tab {
            ActiveTab::Session(id) => {
                Some(self.group_of(id).map(|g| g.focused).unwrap_or(id).as_u64())
            }
            _ => None,
        };
        let mut list = Vec::new();
        let mut connections = HashMap::new();
        for tab in &self.tabs {
            let id = tab.id().as_u64();
            let (kind, host_id) = match tab {
                SessionTab::Ssh(panel) => {
                    let panel = panel.read(cx);
                    if let Some(connection) = panel.connection() {
                        connections.insert(id, connection.downgrade());
                    }
                    let kind = if panel.kind() == "telnet" {
                        SessionKind::Telnet
                    } else {
                        SessionKind::Ssh
                    };
                    (kind, Some(panel.host_id()).filter(|h| *h > 0))
                }
                SessionTab::Local(_) => (SessionKind::Local, None),
                SessionTab::Serial(_) => (SessionKind::Serial, None),
            };
            list.push(SessionInfo {
                id,
                kind,
                host_id,
                label: tab.label(cx).to_string(),
                connected: tab.state(cx) == SshState::Connected,
            });
        }
        let snapshot = (active, list);
        if self.plugin_sessions_sent.as_ref() != Some(&snapshot) {
            self.plugin_sessions_sent = Some(snapshot.clone());
            let (active, list) = snapshot;
            self.plugins
                .update(cx, |host, _| host.set_sessions(active, list, connections));
        }
        // After the list, so plugins know the sessions these are about.
        self.sync_plugin_failures(cx);
    }

    /// Tells the plugins once about each session that failed.
    fn sync_plugin_failures(&mut self, cx: &mut Context<Self>) {
        let failed: HashMap<u64, String> = self
            .tabs
            .iter()
            .filter_map(|tab| match tab {
                SessionTab::Ssh(panel) => {
                    let why = panel.read(cx).failure()?.to_string();
                    Some((tab.id().as_u64(), why))
                }
                _ => None,
            })
            .collect();
        for (id, why) in &failed {
            if self.plugin_failures_sent.get(id) != Some(why) {
                self.plugins.read(cx).session_failed(*id, why);
            }
        }
        self.plugin_failures_sent = failed;
    }

    /// Tells the plugins the window's colors; the host drops repeats.
    pub(super) fn sync_plugin_theme(&mut self, cx: &mut Context<Self>) {
        let theme = cx.theme();
        let rgb = |color: Hsla| u32::from(Rgba::from(color)) >> 8;
        let colors = ThemeColors {
            dark: theme.is_dark(),
            background: rgb(theme.background),
            foreground: rgb(theme.foreground),
            accent: rgb(theme.primary),
        };
        self.plugins.update(cx, |host, _| host.set_theme(colors));
    }

    /// Rebuilds the shortcut list when the plugins' commands changed.
    pub(super) fn sync_plugin_commands(&mut self, cx: &mut Context<Self>) {
        let now = self.plugins.read(cx).commands();
        if now == self.plugin_commands {
            return;
        }
        self.plugin_commands = now.clone();
        let plugins = now
            .into_iter()
            .map(|c| hexa_settings::PluginKeyCommand {
                plugin_id: c.plugin_id,
                plugin_name: c.plugin_name,
                id: c.id,
                title: c.title,
                shortcut: c.shortcut,
            })
            .collect();
        let commands =
            hexa_settings::with_plugin_commands(&super::key_commands(), plugins, &self.store, cx);
        self.commands = Rc::new(commands);
        hexa_settings::apply_keymap(&self.commands, &self.store, cx);
        crate::menus::sync(cx);
        if let Some(view) = self.settings_view.clone() {
            let commands = self.commands.clone();
            view.update(cx, |view, cx| view.set_commands(commands, cx));
        }
    }

    /// The forwards this window runs or saw fail, for `forwards.list`.
    fn forward_reports(&self, cx: &App) -> Vec<(i64, ForwardReport)> {
        let forwarder = self.forwarder.read(cx);
        let rules = self.store.forward_rules().unwrap_or_default();
        rules
            .into_iter()
            .filter_map(|rule| {
                let report = match forwarder.status(rule.id) {
                    Some(status) => ForwardReport {
                        state: match status.state {
                            ForwardState::Starting => hexa_plugin_host::ForwardState::Starting,
                            ForwardState::Listening(at) => {
                                hexa_plugin_host::ForwardState::Listening(at)
                            }
                            ForwardState::Failed(why) => {
                                hexa_plugin_host::ForwardState::Failed(why)
                            }
                        },
                        bytes_in: status.bytes_in,
                        bytes_out: status.bytes_out,
                    },
                    None => ForwardReport {
                        state: hexa_plugin_host::ForwardState::Failed(
                            forwarder.stopped_reason(rule.id)?.to_string(),
                        ),
                        ..Default::default()
                    },
                };
                Some((rule.id, report))
            })
            .collect()
    }

    /// Starts or stops a rule for a plugin, if this window can.
    fn switch_forward(
        &mut self,
        plugin_id: &str,
        request: u32,
        rule: &ForwardRule,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let running = self.forwarder.read(cx).is_running(rule.id);
        let connection = self
            .live
            .get(&rule.host_id)
            .and_then(|weak| weak.upgrade())
            .filter(|c| !c.is_closed());
        let able = if on { connection.is_some() } else { running };
        let claimed = able
            && self
                .plugins
                .update(cx, |host, _| host.take_switch(plugin_id, request));
        if !claimed {
            return;
        }
        if !on {
            self.forwarder.update(cx, |f, cx| f.stop(rule.id, cx));
            self.plugins
                .read(cx)
                .answer_switch(plugin_id, request, Ok(()));
            return;
        }
        let listening = self
            .forwarder
            .read(cx)
            .status(rule.id)
            .is_some_and(|s| matches!(s.state, ForwardState::Listening(_)));
        if let Some(connection) = connection.filter(|_| !listening) {
            self.forwarder
                .update(cx, |f, cx| f.start(rule, connection, cx));
        }
        answer_when_listening(
            self.forwarder.clone(),
            self.plugins.downgrade(),
            plugin_id.to_string(),
            request,
            rule.id,
            cx,
        );
    }

    /// Puts the plugins' output tap on the terminals of watched sessions and
    /// takes it off the rest. Every window does this for its own tabs.
    pub(super) fn sync_output_taps(&mut self, cx: &mut Context<Self>) {
        let watched = self.plugins.read(cx).watched_sessions();
        for tab in &self.tabs {
            // Every kind of session can be watched: SSH, Telnet, serial and
            // local shells.
            let Some(terminal) = tab.terminal(cx) else {
                continue;
            };
            let id = tab.id().as_u64();
            let want = watched.contains(&id);
            if terminal.read(cx).has_output_tap() == want {
                continue;
            }
            let tap = want.then(|| self.plugins.read(cx).output_tap(id));
            terminal.update(cx, |terminal, _| terminal.set_output_tap(tap));
        }
    }

    /// Makes one text field per `input` widget in the plugins' panels, and
    /// drops those whose widget is gone. A field keeps what the user typed
    /// even if the plugin sends a new value.
    pub(super) fn sync_plugin_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut wanted = Vec::new();
        for (plugin, panel) in self.plugins.read(cx).ui().panels() {
            for widget in panel.widgets {
                if let Widget::Input { id, value, .. } = widget {
                    wanted.push(((plugin.clone(), id), value));
                }
            }
        }
        self.plugin_inputs
            .retain(|key, _| wanted.iter().any(|(k, _)| k == key));
        for (key, value) in wanted {
            if self.plugin_inputs.contains_key(&key) {
                continue;
            }
            let state = cx.new(|cx| InputState::new(window, cx).default_value(value));
            let (plugin, id) = key.clone();
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |this, state, event: &InputEvent, _, cx| {
                    if let InputEvent::Change = event {
                        let value = state.read(cx).value().to_string();
                        this.plugins.read(cx).input_changed(&plugin, &id, &value);
                    }
                },
            );
            self.plugin_inputs.insert(key, (state, subscription));
        }
    }

    /// Opens one of a plugin's panels in the side panel.
    pub(super) fn open_plugin_panel(
        &mut self,
        plugin_id: String,
        panel_id: String,
        cx: &mut Context<Self>,
    ) {
        self.side_panel = true;
        self.side_tab = super::SideTab::Plugins;
        self.plugin_panel = Some((plugin_id, panel_id));
        cx.notify();
    }

    /// The plugin panel shown, and every panel there is.
    pub(super) fn plugin_panels(&self, cx: &App) -> (Option<PluginPanel>, Vec<PluginPanel>) {
        let panels = self.plugins.read(cx).ui().panels();
        let shown = self
            .plugin_panel
            .as_ref()
            .and_then(|(plugin, id)| {
                panels
                    .iter()
                    .find(|(p, panel)| p == plugin && &panel.id == id)
                    // A panel that went away falls back to the plugin's others.
                    .or_else(|| panels.iter().find(|(p, _)| p == plugin))
            })
            .or_else(|| panels.first())
            .cloned();
        (shown, panels)
    }

    pub(super) fn render_side_plugins(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (shown, panels) = self.plugin_panels(cx);
        let Some((plugin, panel)) = shown else {
            return div().into_any_element();
        };
        let picker = (panels.len() > 1).then(|| {
            h_flex()
                .flex_wrap()
                .gap_1()
                .children(panels.iter().enumerate().map(|(ix, (id, p))| {
                    let key = (id.clone(), p.id.clone());
                    let name = self.plugins.read(cx).ui().plugin_name(id).unwrap_or(id);
                    Button::new(("plugin-panel-pick", ix))
                        .ghost()
                        .xsmall()
                        .label(format!("{name}: {}", p.title))
                        .selected(*id == plugin && p.id == panel.id)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.plugin_panel = Some(key.clone());
                            cx.notify();
                        }))
                }))
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .children(picker)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(panel.title.clone()),
            )
            .child(
                v_flex()
                    .id("plugin-panel-body")
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .overflow_y_scroll()
                    .children(
                        panel
                            .widgets
                            .into_iter()
                            .enumerate()
                            .map(|(ix, w)| self.render_plugin_widget(&plugin, ix, w, cx)),
                    ),
            )
            .into_any_element()
    }

    fn render_plugin_widget(
        &self,
        plugin: &str,
        ix: usize,
        widget: Widget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let element_id = |kind: &str| -> ElementId {
            ElementId::Name(format!("plugin-{plugin}-{kind}-{ix}").into())
        };
        let label_row = |label: String, value: String| {
            h_flex()
                .justify_between()
                .gap_2()
                .text_sm()
                .child(div().text_color(theme.muted_foreground).child(label))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(value),
                )
        };
        match widget {
            Widget::Heading(text) => div()
                .pt_1()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(text)
                .into_any_element(),
            Widget::Text(text) => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element(),
            Widget::Stat { label, value } => label_row(label, value).into_any_element(),
            Widget::Bar {
                label,
                value,
                fraction,
            } => v_flex()
                .gap_1()
                .child(label_row(label, value))
                .child(
                    div()
                        .h(px(6.))
                        .w_full()
                        .rounded_full()
                        .bg(theme.muted)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(theme.primary)
                                .w(relative(fraction.clamp(0., 1.))),
                        ),
                )
                .into_any_element(),
            Widget::Chart { label, points } => {
                let last = points.last().map(|v| format!("{v:.1}")).unwrap_or_default();
                let color = theme.chart_1;
                v_flex()
                    .gap_1()
                    .child(label_row(label, last))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| paint_chart(&points, bounds, color, window),
                        )
                        .w_full()
                        .h(px(CHART_HEIGHT))
                        .rounded(theme.radius)
                        .bg(theme.muted),
                    )
                    .into_any_element()
            }
            Widget::Button { id, label } => {
                let host = self.plugins.clone();
                let plugin = plugin.to_string();
                Button::new(element_id("button"))
                    .small()
                    .label(label)
                    .on_click(move |_, _, cx| host.read(cx).click(&plugin, &id))
                    .into_any_element()
            }
            Widget::Rows(rows) => v_flex()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .children(rows.into_iter().enumerate().map(|(row_ix, row)| {
                    let host = self.plugins.clone();
                    let plugin = plugin.to_string();
                    let id = row.id;
                    h_flex()
                        .id(ElementId::Name(
                            format!("plugin-{plugin}-row-{ix}-{row_ix}").into(),
                        ))
                        .gap_2()
                        .px_2()
                        .py_1()
                        .when(row_ix > 0, |this| {
                            this.border_t_1().border_color(theme.border)
                        })
                        .cursor_pointer()
                        .hover(|this| this.bg(theme.list_hover))
                        .on_click(move |_, _, cx| host.read(cx).click(&plugin, &id))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_sm().truncate().child(row.title))
                                .children(row.detail.map(|detail| {
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .text_color(theme.muted_foreground)
                                        .child(detail)
                                })),
                        )
                        .children(row.trailing.map(|trailing| {
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(trailing)
                        }))
                }))
                .into_any_element(),
            Widget::Image(image) => match self.plugins.read(cx).plugin_dir(plugin) {
                Some(dir) => img(dir.join(&image.path))
                    .w(px(f32::from(image.width)))
                    .h(px(f32::from(image.height)))
                    // A panel taller than the window would squeeze it to
                    // nothing.
                    .flex_none()
                    .into_any_element(),
                None => div().into_any_element(),
            },
            Widget::Input { id, label, .. } => {
                let field = self
                    .plugin_inputs
                    .get(&(plugin.to_string(), id))
                    .map(|(state, _)| Input::new(state).small());
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(label),
                    )
                    .children(field)
                    .into_any_element()
            }
            Widget::Toggle { id, label, on } => {
                let host = self.plugins.clone();
                let plugin = plugin.to_string();
                h_flex()
                    .justify_between()
                    .gap_2()
                    .text_sm()
                    .child(div().text_color(theme.foreground).child(label.clone()))
                    .child(
                        Switch::new(element_id("toggle"))
                            .checked(on)
                            .accessibility_label(label)
                            .on_click(move |on: &bool, _, cx| {
                                host.read(cx).toggled(&plugin, &id, *on);
                            }),
                    )
                    .into_any_element()
            }
            Widget::Separator => div().h(px(1.)).w_full().bg(theme.border).into_any_element(),
        }
    }

    /// A plugin wants something from the user. Only the window they are
    /// looking at asks.
    pub(super) fn on_plugin_event(
        &mut self,
        event: &PluginHostEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // These two don't wait for the active window: the window holding
        // the session answers, and every window shows the new hosts.
        match event {
            PluginHostEvent::SendPassword {
                plugin_id,
                request,
                session,
            } => {
                if self.tabs.iter().any(|tab| tab.id().as_u64() == *session) {
                    let result = self.type_password(*session, cx);
                    self.plugins.update(cx, |host, _| {
                        host.answer_password(plugin_id, *request, result)
                    });
                }
                return;
            }
            PluginHostEvent::SendInput {
                plugin_id,
                request,
                session,
                text,
            } => {
                let terminal = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id().as_u64() == *session)
                    .map(|tab| tab.terminal(cx));
                if let Some(terminal) = terminal {
                    let result = match terminal {
                        Some(terminal) => {
                            terminal.update(cx, |t, cx| t.send_input(text.as_bytes(), cx));
                            Ok(())
                        }
                        None => Err("the session is closed".to_string()),
                    };
                    self.plugins
                        .update(cx, |host, _| host.answer_input(plugin_id, *request, result));
                }
                return;
            }
            PluginHostEvent::SwitchForward {
                plugin_id,
                request,
                rule,
                on,
            } => {
                self.switch_forward(plugin_id, *request, rule, *on, cx);
                return;
            }
            PluginHostEvent::ReportForwards => {
                let reports = self.forward_reports(cx);
                self.plugins
                    .update(cx, |host, _| host.report_forwards(reports));
                return;
            }
            PluginHostEvent::SnippetsChanged => {
                if let Some(view) = self.snippets_view.clone() {
                    view.update(cx, |view, cx| view.reload(cx));
                }
                cx.notify();
                return;
            }
            PluginHostEvent::HostsSynced {
                plugin_name,
                summary,
            } => {
                self.hosts.update(cx, |h, cx| h.reload(cx));
                if window.is_window_active() {
                    window.push_notification(
                        super::notification(
                            Level::Info,
                            hexa_i18n::tf!(
                                "{}: {} added, {} updated, {} removed",
                                "{}: {} ditambah, {} diperbarui, {} dihapus",
                                plugin_name,
                                summary.added,
                                summary.updated,
                                summary.removed
                            ),
                        ),
                        cx,
                    );
                }
                return;
            }
            PluginHostEvent::SetBackdrop {
                plugin_name,
                backdrop,
                opacity,
            } => {
                // Every window hears this; applying the same look twice is
                // harmless, and only the active one tells the user.
                let backdrop = match backdrop {
                    hexa_plugin_host::Backdrop::Opaque => hexa_theme::Backdrop::Opaque,
                    hexa_plugin_host::Backdrop::Transparent => hexa_theme::Backdrop::Transparent,
                    hexa_plugin_host::Backdrop::Blurred => hexa_theme::Backdrop::Blurred,
                    hexa_plugin_host::Backdrop::Mica => hexa_theme::Backdrop::Mica,
                    hexa_plugin_host::Backdrop::MicaAlt => hexa_theme::Backdrop::MicaAlt,
                };
                let look = hexa_theme::WindowLook {
                    backdrop,
                    opacity: *opacity,
                };
                if hexa_settings::window_look(&self.store) != look {
                    hexa_settings::set_window_look(&self.store, look, cx);
                    if window.is_window_active() {
                        window.push_notification(
                            super::notification(
                                Level::Info,
                                hexa_i18n::tf!(
                                    "{} changed the window background ({}). Change it back in Settings → Appearance.",
                                    "{} mengubah latar jendela ({}). Kembalikan di Pengaturan → Tampilan.",
                                    plugin_name,
                                    backdrop.label()
                                ),
                            ),
                            cx,
                        );
                    }
                }
                return;
            }
            _ => {}
        }
        if !window.is_window_active() {
            return;
        }
        let host = self.plugins.downgrade();
        match event {
            PluginHostEvent::Notify(level, text) => {
                window.push_notification(super::notification(*level, text.clone()), cx);
            }
            PluginHostEvent::Confirm {
                plugin_id,
                plugin_name,
                id,
                title,
                text,
            } => confirm(
                host,
                plugin_id.clone(),
                plugin_name,
                *id,
                title,
                text,
                window,
                cx,
            ),
            PluginHostEvent::Prompt {
                plugin_id,
                plugin_name,
                id,
                title,
                label,
                default,
            } => {
                let field = cx.new(|cx| InputState::new(window, cx).default_value(default.clone()));
                prompt(
                    host,
                    plugin_id.clone(),
                    format!("{plugin_name}: {title}"),
                    *id,
                    label.clone(),
                    field,
                    window,
                    cx,
                );
            }
            PluginHostEvent::ApproveHost {
                plugin_id,
                plugin_name,
                host_label,
                key,
                capability,
                kind,
            } => approve_host(
                host,
                plugin_id.clone(),
                plugin_name,
                host_label,
                *key,
                (*capability, *kind),
                window,
                cx,
            ),
            // Handled above.
            PluginHostEvent::PickOpen {
                plugin_id,
                plugin_name,
                request,
                title,
            } => pick_open(
                host,
                plugin_id.clone(),
                format!("{plugin_name}: {title}"),
                *request,
                cx,
            ),
            PluginHostEvent::PickSave {
                plugin_id,
                request,
                name,
                data,
                ..
            } => pick_save(host, plugin_id.clone(), name, data.clone(), *request, cx),
            PluginHostEvent::RequestPassword {
                plugin_id,
                plugin_name,
                request,
                host_id,
                host_label,
                reason,
            } => self.ask_password(
                plugin_id.clone(),
                plugin_name,
                *request,
                *host_id,
                host_label,
                reason,
                window,
                cx,
            ),
            PluginHostEvent::ApproveServer {
                plugin_id,
                plugin_name,
                origin,
                fingerprint,
            } => approve_server(
                host,
                plugin_id.clone(),
                plugin_name,
                origin.clone(),
                fingerprint,
                window,
                cx,
            ),
            PluginHostEvent::ConfirmForward {
                plugin_id,
                plugin_name,
                request,
                host_label,
                rule,
            } => confirm_forward(
                host,
                plugin_id.clone(),
                plugin_name,
                *request,
                host_label,
                rule,
                window,
                cx,
            ),
            PluginHostEvent::SwitchForward { .. }
            | PluginHostEvent::ReportForwards
            | PluginHostEvent::SnippetsChanged
            | PluginHostEvent::SendPassword { .. }
            | PluginHostEvent::SendInput { .. }
            | PluginHostEvent::PackageReady { .. }
            | PluginHostEvent::HostsSynced { .. }
            | PluginHostEvent::SetBackdrop { .. } => {}
        }
    }

    /// Asks whether a plugin may have a saved host's password, and hands it
    /// over only on Allow. Nothing is remembered: each request asks.
    #[allow(clippy::too_many_arguments, reason = "one dialog's inputs")]
    fn ask_password(
        &mut self,
        plugin_id: String,
        plugin_name: &str,
        request: u32,
        host_id: i64,
        host_label: &str,
        reason: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title: SharedString = hexa_i18n::tf!(
            "Give {plugin_name} the password for {host_label}?",
            "Berikan password {host_label} ke {plugin_name}?"
        )
        .into();
        let text: SharedString = hexa_i18n::tf!(
            "It says: \u{201c}{}\u{201d}. The plugin gets the password itself and can keep or send it anywhere it is allowed to. Allow only if you trust it with this server.",
            "Alasannya: \u{201c}{}\u{201d}. Plugin menerima password-nya langsung dan bisa menyimpan atau mengirimnya ke mana pun yang diizinkan. Izinkan hanya jika Anda memercayainya untuk server ini.",
            reason
        )
        .into();
        let ws = cx.entity().downgrade();
        let once = Once::default();
        let answer = Rc::new(move |allow: bool, cx: &mut App| {
            if !once.take() {
                return;
            }
            let plugin_id = plugin_id.clone();
            let _ = ws.update(cx, |ws, cx| {
                let result = if allow {
                    ws.saved_password(host_id, cx)
                } else {
                    Err("denied by the user".to_string())
                };
                let result = result
                    .as_ref()
                    .map(|(user, password)| (user.clone(), password.as_str()))
                    .map_err(Clone::clone);
                ws.plugins.update(cx, |host, _| {
                    host.answer_credential(&plugin_id, request, result)
                });
            });
        });
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .description(text.clone())
                .confirm()
                .ok_text(hexa_i18n::t("Allow", "Izinkan"))
                .cancel_text(hexa_i18n::t("Deny", "Tolak"))
                .on_ok(move |_, _, cx| {
                    ok(true, cx);
                    true
                })
                .on_cancel(move |_, _, cx| {
                    cancel(false, cx);
                    true
                })
                .on_close(move |_, _, cx| close(false, cx))
        });
    }

    /// The login name and password a saved host connects with.
    fn saved_password(
        &mut self,
        host_id: i64,
        cx: &mut Context<Self>,
    ) -> Result<(String, Zeroizing<String>), String> {
        if !self.vault.read(cx).is_unlocked() {
            return Err("the vault is locked".into());
        }
        let host = self
            .store
            .host(host_id)
            .map_err(|e| e.to_string())?
            .ok_or("the host was deleted")?;
        let (username, identity) = self
            .store
            .effective_login(&host)
            .map_err(|e| e.to_string())?;
        let identity = identity.ok_or("the host has no saved login")?;
        let record_user = self
            .store
            .identities()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.id == identity)
            .and_then(|r| r.username);
        let username = username
            .or(record_user)
            .ok_or("the host has no user name")?;
        match self.vault.update(cx, |vault, _| vault.secret(identity)) {
            Ok(Secret::Password(password)) => Ok((username, password)),
            Ok(Secret::Key(_)) => {
                Err("the host logs in with a key; plugins only get passwords".into())
            }
            Err(err) => Err(err.to_string()),
        }
    }

    /// Types the session's saved login password at the prompt under its
    /// cursor. The password never reaches the plugin.
    fn type_password(&mut self, session: u64, cx: &mut Context<Self>) -> Result<(), String> {
        let panel = self
            .tabs
            .iter()
            .find(|tab| tab.id().as_u64() == session)
            .and_then(|tab| match tab {
                SessionTab::Ssh(panel) => Some(panel.clone()),
                _ => None,
            })
            .ok_or("the session is closed")?;
        let (user, identity) = panel.read(cx).login().ok_or("the session is closed")?;
        let identity = identity.ok_or("no saved login for this session")?;
        if !self.vault.read(cx).is_unlocked() {
            return Err("the vault is locked".into());
        }
        let password = match self.vault.update(cx, |vault, _| vault.secret(identity)) {
            Ok(Secret::Password(password)) => password,
            Ok(Secret::Key(_)) => return Err("the login uses a key, not a password".into()),
            Err(err) => return Err(err.to_string()),
        };
        let terminal = panel.read(cx).terminal();
        hexa_plugin_host::password_prompt(&terminal.read(cx).cursor_line(), Some(&user))?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(password.len() + 1));
        bytes.extend_from_slice(password.as_bytes());
        bytes.push(b'\r');
        terminal.update(cx, |terminal, cx| terminal.send_input(&bytes, cx));
        Ok(())
    }
}

/// Draws the points as a line, the largest value at the top.
fn paint_chart(points: &[f32], bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    if points.len() < 2 {
        return;
    }
    let max = points.iter().copied().fold(0f32, f32::max);
    let max = if max > 0. { max } else { 1. };
    let step = bounds.size.width / (points.len() - 1) as f32;
    let inset = px(3.);
    let height = bounds.size.height - inset * 2.;
    let mut path = PathBuilder::stroke(px(1.5));
    for (ix, value) in points.iter().enumerate() {
        let x = bounds.origin.x + step * ix as f32;
        let y = bounds.origin.y + inset + height * (1. - (value / max).clamp(0., 1.));
        if ix == 0 {
            path.move_to(point(x, y));
        } else {
            path.line_to(point(x, y));
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Answers once: by a button, or as "no" when the dialog closes otherwise.
#[derive(Clone, Default)]
struct Once(Rc<Cell<bool>>);

impl Once {
    /// True the first time only.
    fn take(&self) -> bool {
        !self.0.replace(true)
    }
}

#[allow(clippy::too_many_arguments, reason = "one dialog's inputs")]
fn confirm(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    plugin_name: &str,
    id: u32,
    title: &str,
    text: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = format!("{plugin_name}: {title}").into();
    let text: SharedString = text.to_string().into();
    let once = Once::default();
    let answer = move |yes: bool, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, _| host.answer_confirm(&plugin_id, id, yes));
        }
    };
    let answer = Rc::new(answer);
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
        alert
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .description(text.clone())
            .confirm()
            .ok_text(hexa_i18n::t("Yes", "Ya"))
            .cancel_text(hexa_i18n::t("No", "Tidak"))
            .on_ok(move |_, _, cx| {
                ok(true, cx);
                true
            })
            .on_cancel(move |_, _, cx| {
                cancel(false, cx);
                true
            })
            .on_close(move |_, _, cx| close(false, cx))
    });
}

#[allow(clippy::too_many_arguments, reason = "one dialog's inputs")]
fn prompt(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    title: String,
    id: u32,
    label: String,
    field: Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) {
    let once = Once::default();
    let answer = Rc::new(move |value: Option<String>, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, _| host.answer_prompt(&plugin_id, id, value));
        }
    });
    let title: SharedString = title.into();
    let label: SharedString = label.into();
    let focus = field.read(cx).focus_handle(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
        let read = field.clone();
        // Enter in the field confirms, like the OK button.
        let (entered, typed) = (answer.clone(), field.clone());
        dialog
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().child(label.clone()))
                    .child(Input::new(&field)),
            )
            .on_ok(move |_, _, cx| {
                let value = typed.read(cx).value().to_string();
                entered(Some(value), cx);
                true
            })
            .on_close(move |_, _, cx| close(None, cx))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("plugin-prompt-cancel")
                            .label(hexa_i18n::t("Cancel", "Batal"))
                            .on_click(move |_, window, cx| {
                                cancel(None, cx);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("plugin-prompt-ok")
                            .primary()
                            .label("OK")
                            .on_click(move |_, window, cx| {
                                let value = read.read(cx).value().to_string();
                                ok(Some(value), cx);
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
    window.defer(cx, move |window, cx| focus.focus(window, cx));
}

#[allow(clippy::too_many_arguments)] // one per field of the event it answers
fn approve_host(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    plugin_name: &str,
    host_label: &str,
    key: GrantKey,
    (capability, kind): (Capability, SessionKind),
    window: &mut Window,
    cx: &mut App,
) {
    let (plugin, server) = (plugin_name, host_label);
    // Local shells and serial ports have no saved host, so they only get
    // "once"; what is on the other end deserves its own line.
    let place: Option<&'static str> = match kind {
        SessionKind::Local => Some(hexa_i18n::t(
            "This is a shell on this PC: whatever is typed there runs here, with your rights, outside the plugin's sandbox.",
            "Ini shell di PC ini: apa pun yang diketik di sana berjalan di sini, dengan hak akses Anda, di luar sandbox plugin.",
        )),
        SessionKind::Serial => Some(hexa_i18n::t(
            "This is a device on a serial port: the plugin talks to it as you would.",
            "Ini perangkat di port serial: plugin berbicara dengannya seperti Anda.",
        )),
        SessionKind::Ssh | SessionKind::Telnet => None,
    };
    let (title, warning): (SharedString, &'static str) = match capability {
        Capability::RemoteExec => (
            hexa_i18n::tf!(
                "{plugin} wants to run commands on {server}",
                "{plugin} ingin menjalankan perintah di {server}"
            )
            .into(),
            hexa_i18n::t(
                "The plugin can run any command there, with your login's rights. Every command is written to the plugin's log.",
                "Plugin bisa menjalankan perintah apa pun di sana, dengan hak akses login Anda. Setiap perintah dicatat di log plugin.",
            ),
        ),
        Capability::TerminalRead => (
            hexa_i18n::tf!(
                "Let {plugin} read the terminal on {server}?",
                "Izinkan {plugin} membaca terminal di {server}?"
            )
            .into(),
            hexa_i18n::t(
                "It sees everything this session shows, including anything secret printed there.",
                "Plugin melihat semua yang tampil di sesi ini, termasuk rahasia apa pun yang tercetak di sana.",
            ),
        ),
        Capability::TerminalWrite => (
            hexa_i18n::tf!(
                "Let {plugin} type into the terminal on {server}?",
                "Izinkan {plugin} mengetik ke terminal di {server}?"
            )
            .into(),
            hexa_i18n::t(
                "It can type anything there as if it were you, including commands that change or delete things.",
                "Plugin bisa mengetik apa pun di sana seolah-olah Anda, termasuk perintah yang mengubah atau menghapus sesuatu.",
            ),
        ),
        Capability::SftpRead => (
            hexa_i18n::tf!(
                "Let {plugin} read files on {server}?",
                "Izinkan {plugin} membaca file di {server}?"
            )
            .into(),
            hexa_i18n::t(
                "It can list and read every file your login can, private keys and configuration included.",
                "Plugin bisa melihat dan membaca semua file yang bisa dibuka login Anda, termasuk kunci privat dan konfigurasi.",
            ),
        ),
        Capability::SftpWrite => (
            hexa_i18n::tf!(
                "Let {plugin} change files on {server}?",
                "Izinkan {plugin} mengubah file di {server}?"
            )
            .into(),
            hexa_i18n::t(
                "It can replace, rename and delete every file your login can. Every change is written to the plugin's log.",
                "Plugin bisa mengganti, menamai ulang, dan menghapus semua file yang bisa diubah login Anda. Setiap perubahan dicatat di log plugin.",
            ),
        ),
        Capability::Forwards => (
            hexa_i18n::tf!(
                "Let {plugin} start and stop port forwards on {server}?",
                "Izinkan {plugin} menyalakan dan mematikan port forward di {server}?"
            )
            .into(),
            hexa_i18n::t(
                "A running forward opens a way into the network behind the server. It can only use rules you saved.",
                "Forward yang menyala membuka jalan ke jaringan di balik server. Plugin hanya bisa memakai aturan yang Anda simpan.",
            ),
        ),
    };
    let once = Once::default();
    let answer = Rc::new(move |approval: Approval, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, cx| {
                host.answer_host(&plugin_id, capability, key, approval);
                // A watch it allowed needs the terminal tapped.
                cx.notify();
            });
        }
    });
    // A quick connection has no saved host to remember.
    let can_save = matches!(key, GrantKey::Host(_));
    window.open_dialog(cx, move |dialog, _, cx| {
        let danger = cx.theme().danger;
        let (always, once, deny, close) = (
            answer.clone(),
            answer.clone(),
            answer.clone(),
            answer.clone(),
        );
        dialog
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .child(div().text_sm().text_color(danger).child(warning))
            .children(place.map(|line| div().text_sm().text_color(danger).child(line)))
            .on_close(move |_, _, cx| close(Approval::Deny, cx))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("plugin-exec-deny")
                            .label(hexa_i18n::t("Deny", "Tolak"))
                            .on_click(move |_, window, cx| {
                                deny(Approval::Deny, cx);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("plugin-exec-once")
                            .label(hexa_i18n::t("Allow this time", "Izinkan kali ini"))
                            .on_click(move |_, window, cx| {
                                once(Approval::Once, cx);
                                window.close_dialog(cx);
                            }),
                    )
                    .when(can_save, |footer| {
                        footer.child(
                            Button::new("plugin-exec-always")
                                .primary()
                                .label(hexa_i18n::t("Allow always", "Selalu izinkan"))
                                .on_click(move |_, window, cx| {
                                    always(Approval::Always, cx);
                                    window.close_dialog(cx);
                                }),
                        )
                    }),
            )
    });
}

/// Tells the plugin how starting a forward went, once it is known.
fn answer_when_listening(
    forwarder: Entity<Forwarder>,
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    request: u32,
    rule: i64,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let mut result = Err("the forward didn't start within 10 s".to_string());
        for _ in 0..100 {
            let state = forwarder.read_with(cx, |f, _| f.status(rule).map(|s| s.state));
            match state {
                Some(ForwardState::Starting) => {}
                Some(ForwardState::Listening(_)) => {
                    result = Ok(());
                    break;
                }
                Some(ForwardState::Failed(why)) => {
                    result = Err(why);
                    break;
                }
                None => {
                    result = Err("the forward was stopped".to_string());
                    break;
                }
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
        }
        let _ = host.update(cx, |host, _| {
            host.answer_switch(&plugin_id, request, result)
        });
    })
    .detach();
}

/// Shows a rule a plugin suggests, and saves it only on Allow.
#[allow(clippy::too_many_arguments, reason = "one dialog's inputs")]
fn confirm_forward(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    plugin_name: &str,
    request: u32,
    host_label: &str,
    rule: &ForwardRule,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = hexa_i18n::tf!(
        "Let {} add a port forwarding rule?",
        "Izinkan {} menambah aturan port forwarding?",
        plugin_name
    )
    .into();
    let name = if rule.label.is_empty() {
        String::new()
    } else {
        format!("\u{201c}{}\u{201d}: ", rule.label)
    };
    let text: SharedString = hexa_i18n::tf!(
        "{}{} through {}. It is saved but not started. A forward opens a way into the network behind the server.",
        "{}{} lewat {}. Aturan disimpan tetapi tidak dinyalakan. Forward membuka jalan ke jaringan di balik server.",
        name,
        hexa_forwarding::describe(rule),
        host_label
    )
    .into();
    let once = Once::default();
    let answer = Rc::new(move |allow: bool, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, cx| {
                host.answer_new_forward(&plugin_id, request, allow, cx)
            });
        }
    });
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
        alert
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .description(text.clone())
            .confirm()
            .ok_text(hexa_i18n::t("Allow", "Izinkan"))
            .cancel_text(hexa_i18n::t("Deny", "Tolak"))
            .on_ok(move |_, _, cx| {
                ok(true, cx);
                true
            })
            .on_cancel(move |_, _, cx| {
                cancel(false, cx);
                true
            })
            .on_close(move |_, _, cx| close(false, cx))
    });
}

/// Asks whether a plugin with `network-ask` may reach a server, showing
/// the server's certificate fingerprint for the user to compare.
fn approve_server(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    plugin_name: &str,
    origin: String,
    fingerprint: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = hexa_i18n::tf!(
        "Allow {} to connect to {}?",
        "Izinkan {} terhubung ke {}?",
        plugin_name,
        origin
    )
    .into();
    let text: SharedString = hexa_i18n::tf!(
        "Hexa hasn't seen this server before. Its certificate fingerprint (SHA-256) is:\n{}\nCompare it with the one the server shows (on Proxmox: the node's System → Certificates). If you allow it, Hexa only connects while the server keeps this certificate. Remove it on the Plugins page to stop.",
        "Hexa belum pernah melihat server ini. Sidik jari sertifikatnya (SHA-256):\n{}\nBandingkan dengan yang ditampilkan server (di Proxmox: System → Certificates pada node). Bila diizinkan, Hexa hanya terhubung selama server memakai sertifikat ini. Hapus di halaman Plugins untuk menghentikannya.",
        fingerprint
    )
    .into();
    let once = Once::default();
    let answer = Rc::new(move |allow: bool, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, _| host.answer_server(&plugin_id, &origin, allow));
        }
    });
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
        alert
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .description(text.clone())
            .confirm()
            .ok_text(hexa_i18n::t("Allow", "Izinkan"))
            .cancel_text(hexa_i18n::t("Deny", "Tolak"))
            .on_ok(move |_, _, cx| {
                ok(true, cx);
                true
            })
            .on_cancel(move |_, _, cx| {
                cancel(false, cx);
                true
            })
            .on_close(move |_, _, cx| close(false, cx))
    });
}

/// Shows the open dialog for a plugin and sends it the file's name and
/// bytes; it never learns the folder.
fn pick_open(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    title: String,
    request: u32,
    cx: &mut App,
) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(title.into()),
    });
    cx.spawn(async move |cx| {
        let picked = match paths.await {
            Ok(Ok(Some(paths))) => paths.into_iter().next(),
            _ => None,
        };
        let result = match picked {
            None => Err("cancelled".to_string()),
            Some(path) => match std::fs::metadata(&path) {
                Ok(meta) if meta.len() > hexa_plugin_host::FILE_MAX as u64 => {
                    Err("the file is over 8 MB".to_string())
                }
                _ => std::fs::read(&path)
                    .map(|data| {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        (name, data)
                    })
                    .map_err(|e| e.to_string()),
            },
        };
        let _ = host.update(cx, |host, _| {
            host.answer_pick_open(&plugin_id, request, result)
        });
    })
    .detach();
}

/// Shows the save dialog for a plugin's file and writes it where the user
/// chose; the plugin gets only the file's name.
fn pick_save(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    name: &str,
    data: Vec<u8>,
    request: u32,
    cx: &mut App,
) {
    let home = dirs_home();
    let path = cx.prompt_for_new_path(&home, Some(name));
    cx.spawn(async move |cx| {
        let result = match path.await {
            Ok(Ok(Some(path))) => std::fs::write(&path, &data)
                .map(|()| {
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .map_err(|e| e.to_string()),
            _ => Err("cancelled".to_string()),
        };
        let _ = host.update(cx, |host, _| {
            host.answer_pick_save(&plugin_id, request, result)
        });
    })
    .detach();
}

/// Where save dialogs start.
fn dirs_home() -> std::path::PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
}
