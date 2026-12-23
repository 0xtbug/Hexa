//! What plugins add to a window: the sessions they're told about, their
//! panels in the side panel, and the dialogs they open.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::*;
use hexa_forwarding::{ForwardState, Forwarder};
use hexa_plugin_host::{
    ForwardReport, Level, LineAnswer, Panel, PluginHost, PluginHostEvent, SessionInfo, SessionKind,
    TerminalStart, ThemeColors, UiColors,
};
use hexa_store::ForwardRule;
use hexa_terminal::{LineAction, TerminalView};
use hexa_vault::Secret;
use zeroize::Zeroizing;

use super::plugin_pages::{self, HostEditAsk};
use super::{ActiveTab, SessionTab, Workspace};
use crate::plugin_terminal::PluginTerminal;
use crate::ssh::SshState;

mod dialogs;
mod widgets;

pub(super) use dialogs::Once;
use dialogs::{
    approve_host, approve_program, approve_server, confirm, confirm_forward, pick_open, pick_save,
    prompt,
};

/// A plugin's panel, with the plugin's id.
type PluginPanel = (String, Panel);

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
                SessionTab::Plugin(_) => (SessionKind::Plugin, None),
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
        let host = self.plugins.read(cx);
        let (watched, guarded) = (host.watched_sessions(), host.guarded_sessions());
        // Every kind of session can be watched: SSH, Telnet, serial and
        // local shells.
        let terminals: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|tab| Some((tab.id(), tab.terminal(cx)?)))
            .collect();
        self.listening
            .retain(|id, _| terminals.iter().any(|(_, t)| t.entity_id() == *id));
        for (pane, terminal) in terminals {
            self.listen(pane, &terminal, cx);
            let id = pane.as_u64();
            let guard = guarded.contains(&id);
            if terminal.read(cx).has_line_guard() != guard {
                terminal.update(cx, |terminal, cx| terminal.set_line_guard(guard, cx));
            }
            let want = watched.contains(&id);
            if terminal.read(cx).has_output_tap() == want {
                continue;
            }
            let tap = want.then(|| self.plugins.read(cx).output_tap(id));
            terminal.update(cx, |terminal, _| terminal.set_output_tap(tap));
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
                        panel.widgets.into_iter().enumerate().map(|(ix, w)| {
                            self.render_plugin_widget(&plugin, &ix.to_string(), w, cx)
                        }),
                    ),
            )
            .into_any_element()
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
            PluginHostEvent::HostsChanged => {
                self.hosts.update(cx, |h, cx| h.reload(cx));
                return;
            }
            PluginHostEvent::CloseSession { session } => {
                self.close_for_plugin(*session, window, cx);
                return;
            }
            PluginHostEvent::TerminalData { session, data } => {
                if let Some(panel) = self.plugin_terminal(*session) {
                    panel.update(cx, |panel, cx| panel.feed(data, cx));
                }
                return;
            }
            PluginHostEvent::TerminalFinish { session, message } => {
                if let Some(panel) = self.plugin_terminal(*session) {
                    panel.update(cx, |panel, cx| panel.finish(message.clone(), cx));
                }
                return;
            }
            PluginHostEvent::LineAnswer {
                session,
                line,
                answer,
            } => {
                let action = match answer {
                    LineAnswer::Send => LineAction::Send,
                    LineAnswer::Replace(text) => LineAction::Replace(text.clone()),
                    LineAnswer::Drop => LineAction::Drop,
                    LineAnswer::Hold => LineAction::Hold,
                };
                if let Some(terminal) = self.terminal_of(*session, cx) {
                    terminal.update(cx, |t, cx| t.answer_line(*line, action, cx));
                }
                return;
            }
            PluginHostEvent::Suggest { session, text } => {
                if let Some(terminal) = self.terminal_of(*session, cx) {
                    terminal.update(cx, |t, cx| t.suggest(text.clone(), cx));
                }
                return;
            }
            PluginHostEvent::ReloadFiles => {
                if let Some(sftp) = self.sftp.clone() {
                    sftp.update(cx, |sftp, cx| sftp.reload(window, cx));
                }
                return;
            }
            PluginHostEvent::CustomChanged => {
                // The reloaded theme lost the front session's colors.
                self.chrome = None;
                cx.notify();
                return;
            }
            _ => {}
        }
        if !speaks_for_app(window, cx) {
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
            PluginHostEvent::OpenTab { plugin_id, tab } => {
                self.open_plugin_tab(plugin_id, tab, window, cx);
            }
            PluginHostEvent::OpenSession {
                plugin_id,
                request,
                host_id,
            } => self.open_for_plugin(plugin_id, *request, *host_id, window, cx),
            PluginHostEvent::ConfirmHostEdit {
                plugin_id,
                plugin_name,
                request,
                host_label,
                edit,
                fields,
                sends_login,
            } => plugin_pages::confirm_host_edit(
                host,
                HostEditAsk {
                    plugin_id: plugin_id.clone(),
                    plugin_name,
                    request: *request,
                    host_label,
                    edit,
                    fields,
                    sends_login: *sends_login,
                },
                window,
                cx,
            ),
            PluginHostEvent::ApproveProgram {
                plugin_id,
                plugin_name,
                program,
                path,
            } => approve_program(
                host,
                plugin_id.clone(),
                plugin_name,
                program.clone(),
                path,
                window,
                cx,
            ),
            PluginHostEvent::OpenTerminal {
                plugin_id,
                plugin_name,
                request,
                title,
                start,
            } => {
                let taken = self
                    .plugins
                    .update(cx, |host, _| host.take_terminal(plugin_id, *request));
                if taken {
                    let result =
                        self.open_plugin_terminal(plugin_name, title, start.clone(), window, cx);
                    self.plugins.update(cx, |host, _| {
                        host.answer_terminal(plugin_id, *request, result)
                    });
                }
            }
            PluginHostEvent::SwitchForward { .. }
            | PluginHostEvent::TerminalData { .. }
            | PluginHostEvent::TerminalFinish { .. }
            | PluginHostEvent::LineAnswer { .. }
            | PluginHostEvent::Suggest { .. }
            | PluginHostEvent::ReloadFiles
            | PluginHostEvent::CustomChanged
            | PluginHostEvent::HostsChanged
            | PluginHostEvent::CloseSession { .. }
            | PluginHostEvent::ReportForwards
            | PluginHostEvent::SnippetsChanged
            | PluginHostEvent::SendPassword { .. }
            | PluginHostEvent::SendInput { .. }
            | PluginHostEvent::PackageReady { .. }
            | PluginHostEvent::HostsSynced { .. }
            | PluginHostEvent::SetBackdrop { .. } => {}
        }
    }

    fn terminal_of(&self, session: u64, cx: &App) -> Option<Entity<TerminalView>> {
        let tab = self.tabs.iter().find(|t| t.id().as_u64() == session)?;
        tab.terminal(cx)
    }

    fn plugin_terminal(&self, session: u64) -> Option<Entity<PluginTerminal>> {
        self.tabs.iter().find_map(|tab| match tab {
            SessionTab::Plugin(panel) if panel.entity_id().as_u64() == session => {
                Some(panel.clone())
            }
            _ => None,
        })
    }

    /// Opens a plugin's terminal in a tab, in front, and gives its session.
    fn open_plugin_terminal(
        &mut self,
        plugin_name: &str,
        title: &str,
        start: TerminalStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let (title, owner) = (title.to_string(), plugin_name.to_string());
        let panel = PluginTerminal::open(title, owner, start, &self.plugins, cx)?;
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        let id = panel.entity_id().as_u64();
        self.add_tab(SessionTab::Plugin(panel), None, window, cx);
        Ok(id)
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

/// Whether this window shows what plugins ask of the user: the active one,
/// or while another app is in front, the first. Otherwise a question asked
/// in the background would be lost and its plugin wait forever.
fn speaks_for_app(window: &Window, cx: &App) -> bool {
    window.is_window_active()
        || (cx.active_window().is_none()
            && cx
                .windows()
                .first()
                .is_some_and(|first| *first == window.window_handle()))
}

/// Puts the look and icons plugins ask for on every window, or Hexa's own
/// back.
pub(super) fn apply_custom(host: &Entity<PluginHost>, cx: &mut App) {
    let host = host.read(cx);
    let icons = host.icons();
    let look = host.look().cloned();
    let colors = |c: UiColors| {
        let hsla = |c: Option<u32>| c.map(|c| Hsla::from(rgb(c)));
        hexa_theme::LookColors {
            background: hsla(c.background),
            text: hsla(c.text),
            muted_text: hsla(c.muted_text),
            sidebar: hsla(c.sidebar),
            title_bar: hsla(c.title_bar),
            surface: hsla(c.surface),
            menu: hsla(c.menu),
            border: hsla(c.border),
            accent: hsla(c.accent),
            accent_text: hsla(c.accent_text),
        }
    };
    let ui = look.as_ref().map(|look| hexa_theme::UiLook {
        dark: look.dark.map(colors),
        light: look.light.map(colors),
        font: look.font.clone().map(Into::into),
        font_size: look.font_size,
        radius: look.radius,
    });
    let terminal = look.map(|look| hexa_terminal::PluginStyle {
        scheme: look.terminal_scheme,
        font_size: look.terminal_font_size,
        font_family: look.terminal_font.map(Into::into),
    });
    hexa_theme::UiLook::set(ui, cx);
    hexa_terminal::PluginStyle::set(terminal.unwrap_or_default(), cx);
    crate::icons::replace(icons, cx);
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
