//! The Port Forwarding page (PRD P-1..P-3): saved rules, a switch to start
//! and stop each one, live counters, and the rule editor.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{Select, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, WindowExt as _, h_flex,
    scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_session::Connection;
use hexa_store::{ForwardKind, ForwardRule, Host, Store};
use hexa_theme::ui;

use crate::runtime::{ForwardSpec, ForwardState, ForwardStatus, Running, start};

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `-L 127.0.0.1:5433 → db:5432` and friends.
pub fn describe(rule: &ForwardRule) -> String {
    let bind = format!("{}:{}", rule.bind_address, rule.bind_port);
    let target = format!("{}:{}", rule.target_host, rule.target_port);
    match rule.kind {
        ForwardKind::Local => format!("-L {bind} → {target}"),
        ForwardKind::Remote => format!("-R {bind} (server) → {target}"),
        ForwardKind::Dynamic => format!("-D {bind} (SOCKS5)"),
    }
}

/// The forwards running in this window, by rule id.
pub struct Forwarder {
    running: HashMap<i64, Running>,
    /// Why a rule stopped on its own, until it is started again.
    stopped: HashMap<i64, String>,
    polling: bool,
}

impl EventEmitter<()> for Forwarder {}

impl Forwarder {
    pub fn new() -> Self {
        Self {
            running: HashMap::new(),
            stopped: HashMap::new(),
            polling: false,
        }
    }

    pub fn is_running(&self, id: i64) -> bool {
        self.running.contains_key(&id)
    }

    pub fn running_count(&self) -> usize {
        self.running.len()
    }

    pub fn status(&self, id: i64) -> Option<ForwardStatus> {
        self.running.get(&id).map(Running::status)
    }

    pub fn stopped_reason(&self, id: i64) -> Option<&str> {
        self.stopped.get(&id).map(String::as_str)
    }

    pub fn start(&mut self, rule: &ForwardRule, connection: Connection, cx: &mut Context<Self>) {
        self.stopped.remove(&rule.id);
        // Replacing an old run drops it, which closes its listener first.
        self.running.remove(&rule.id);
        self.running
            .insert(rule.id, start(ForwardSpec::from(rule), connection));
        self.poll(cx);
        cx.emit(());
        cx.notify();
    }

    pub fn stop(&mut self, id: i64, cx: &mut Context<Self>) {
        self.running.remove(&id);
        self.stopped.remove(&id);
        cx.emit(());
        cx.notify();
    }

    /// Refreshes counters twice a second while anything runs, and drops
    /// forwards whose SSH connection went away.
    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let more = this.update(cx, |this, cx| {
                    let dead: Vec<i64> = this
                        .running
                        .iter()
                        .filter(|(_, r)| r.connection_closed())
                        .map(|(id, _)| *id)
                        .collect();
                    for id in &dead {
                        this.running.remove(id);
                        this.stopped.insert(
                            *id,
                            hexa_i18n::t("SSH connection lost", "Koneksi SSH terputus").into(),
                        );
                    }
                    if !dead.is_empty() {
                        cx.emit(());
                    }
                    cx.notify();
                    this.polling = !this.running.is_empty();
                    this.polling
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Default for Forwarder {
    fn default() -> Self {
        Self::new()
    }
}

pub enum ForwardingEvent {
    /// The user wants this rule running; the workspace finds a connection.
    Start(i64),
}

pub struct ForwardingView {
    store: Rc<Store>,
    forwarder: Entity<Forwarder>,
    /// The rule editor on the right: the wizard for a new rule, the whole
    /// form for an existing one.
    panel: Option<Entity<ForwardForm>>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<ForwardingEvent> for ForwardingView {}

impl Focusable for ForwardingView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ForwardingView {
    pub fn new(store: Rc<Store>, forwarder: Entity<Forwarder>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&forwarder, |_, _, cx| cx.notify());
        Self {
            store,
            forwarder,
            panel: None,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    fn edit(&mut self, rule: ForwardRule, window: &mut Window, cx: &mut Context<Self>) {
        let hosts = self.store.hosts().unwrap_or_default();
        if hosts.is_empty() {
            window.push_notification(
                hexa_i18n::t(
                    "Add a host on the Hosts page first",
                    "Tambahkan host dulu di halaman Hosts",
                ),
                cx,
            );
            return;
        }
        let store = self.store.clone();
        let form = cx.new(|cx| ForwardForm::new(store, hosts, rule, window, cx));
        let focus = form.read(cx).first_field(cx);
        self.panel = Some(form);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    fn save_panel(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.panel.clone() else {
            return;
        };
        if let Some(rule) = form.update(cx, |f, cx| f.submit(cx)) {
            self.panel = None;
            // A running rule picks up its new settings.
            if self.forwarder.read(cx).is_running(rule.id) {
                cx.emit(ForwardingEvent::Start(rule.id));
            }
            cx.notify();
        }
    }

    fn render_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.panel.clone()?;
        let theme = cx.theme().clone();
        let (step, is_new) = {
            let f = form.read(cx);
            (f.step, f.rule.id == 0)
        };
        let title = if is_new {
            hexa_i18n::t("New port forwarding", "Port forwarding baru")
        } else {
            hexa_i18n::t("Edit port forwarding", "Edit port forwarding")
        };
        let footer = match step {
            Some(step) => {
                let next = form.clone();
                let back = form.clone();
                let skip = form.clone();
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .when(step != Step::Kind, |this| {
                                this.child(
                                    Button::new("fwd-back")
                                        .flex_1()
                                        .outline()
                                        .label(hexa_i18n::t("Back", "Kembali"))
                                        .on_click(move |_, _, cx| {
                                            back.update(cx, |f, cx| f.back(cx))
                                        }),
                                )
                            })
                            .child(
                                Button::new("fwd-continue")
                                    .flex_1()
                                    .primary()
                                    .label(hexa_i18n::t("Continue", "Lanjut"))
                                    .on_click(move |_, window, cx| {
                                        next.update(cx, |f, cx| f.next(window, cx))
                                    }),
                            ),
                    )
                    .child(
                        Button::new("fwd-skip")
                            .ghost()
                            .w_full()
                            .label(hexa_i18n::t("Skip wizard", "Lewati wizard"))
                            .on_click(move |_, _, cx| {
                                skip.update(cx, |f, cx| f.set_step(None, cx))
                            }),
                    )
                    .into_any_element()
            }
            None => Button::new("fwd-save")
                .primary()
                .w_full()
                .label(hexa_i18n::t("Save", "Simpan"))
                .on_click(cx.listener(|this, _, _, cx| this.save_panel(cx)))
                .into_any_element(),
        };
        Some(
            v_flex()
                .id("forward-panel")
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
                                .child(title),
                        )
                        .child(
                            Button::new("close-forward-panel")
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
                        .id("forward-panel-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .px_4()
                        .pb_4()
                        .child(form),
                )
                .child(div().p_3().child(footer))
                .into_any_element(),
        )
    }

    fn confirm_delete(&mut self, rule: &ForwardRule, window: &mut Window, cx: &mut Context<Self>) {
        let id = rule.id;
        let title: SharedString =
            hexa_i18n::tf!("Delete forwarding {}?", "Hapus aturan {}?", describe(rule)).into();
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let this = this.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .description(hexa_i18n::t(
                    "It is stopped first if it is running.",
                    "Forward ini dihentikan kalau sedang aktif.",
                ))
                .confirm()
                .cancel_text(hexa_i18n::t("Cancel", "Batal"))
                .ok_text(hexa_i18n::t("Delete", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        this.forwarder.update(cx, |f, cx| f.stop(id, cx));
                        let _ = this.store.delete_forward_rule(id);
                        cx.notify();
                    });
                    true
                })
        });
    }

    fn set_autostart(&mut self, rule: &ForwardRule, on: bool, cx: &mut Context<Self>) {
        let mut rule = rule.clone();
        rule.autostart = on;
        let _ = self.store.save_forward_rule(&mut rule);
        cx.notify();
    }

    fn render_rule(
        &self,
        rule: ForwardRule,
        host: Option<&Host>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = rule.id;
        let forwarder = self.forwarder.read(cx);
        let running = forwarder.is_running(id);
        let status = forwarder.status(id);
        let stopped = forwarder.stopped_reason(id).map(String::from);

        // Words and an icon, not only color (PRD 8).
        let (state_text, state_icon, state_color) = match (&status, &stopped) {
            (
                Some(ForwardStatus {
                    state: ForwardState::Failed(e),
                    ..
                }),
                _,
            ) => (
                hexa_i18n::tf!("Failed: {e}", "Gagal: {e}"),
                IconName::CircleX,
                theme.danger,
            ),
            (
                Some(ForwardStatus {
                    state: ForwardState::Listening(addr),
                    ..
                }),
                _,
            ) => (
                hexa_i18n::tf!("Listening on {addr}", "Aktif di {addr}"),
                IconName::CircleCheck,
                theme.success,
            ),
            (Some(_), _) => (
                hexa_i18n::t("Connecting…", "Menyambung…").into(),
                IconName::Loader,
                theme.warning,
            ),
            (None, Some(reason)) => (
                hexa_i18n::tf!("Stopped: {reason}", "Berhenti: {reason}"),
                IconName::TriangleAlert,
                theme.warning,
            ),
            (None, None) => (
                hexa_i18n::t("Off", "Mati").into(),
                IconName::CircleDashed,
                theme.muted_foreground,
            ),
        };
        let counters = status.as_ref().filter(|s| s.total > 0).map(|s| {
            hexa_i18n::tf!(
                "{} active · {} total · ↑ {} · ↓ {}",
                "{} koneksi aktif · {} total · ↑ {} · ↓ {}",
                s.active,
                s.total,
                format_bytes(s.bytes_out),
                format_bytes(s.bytes_in)
            )
        });
        let kind = match rule.kind {
            ForwardKind::Local => "Local",
            ForwardKind::Remote => "Remote",
            ForwardKind::Dynamic => "SOCKS",
        };
        let host_label = host
            .map(|h| h.label.clone())
            .unwrap_or_else(|| hexa_i18n::t("deleted host", "host terhapus").into());
        let title = if rule.label.is_empty() {
            describe(&rule)
        } else {
            rule.label.clone()
        };
        let for_edit = rule.clone();
        let for_delete = rule.clone();
        let for_auto = rule.clone();

        h_flex()
            .id(("rule", id as u64))
            .gap_3()
            .px_3()
            .py_2()
            .rounded(theme.radius_lg)
            .bg(theme.secondary)
            .hover(|this| this.bg(theme.secondary_hover))
            .child(
                Switch::new(("run", id as u64))
                    .checked(running)
                    .accessibility_label(hexa_i18n::tf!("Run {title}", "Jalankan {title}"))
                    .tooltip(if running {
                        hexa_i18n::t("Stop", "Hentikan")
                    } else {
                        hexa_i18n::t("Run", "Jalankan")
                    })
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        if *on {
                            cx.emit(ForwardingEvent::Start(id));
                        } else {
                            this.forwarder.update(cx, |f, cx| f.stop(id, cx));
                        }
                    })),
            )
            .child(Tag::secondary().small().child(kind))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(title.clone()),
                            )
                            .child(
                                div().text_xs().text_color(theme.muted_foreground).child(
                                    hexa_i18n::tf!("via {host_label}", "lewat {host_label}"),
                                ),
                            ),
                    )
                    .when(!rule.label.is_empty(), |this| {
                        this.child(
                            div()
                                .text_xs()
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.muted_foreground)
                                .child(describe(&rule)),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(state_color)
                            .child(Icon::new(state_icon).xsmall())
                            .child(div().truncate().child(state_text)),
                    )
                    .when_some(counters, |this, counters| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(counters),
                        )
                    }),
            )
            .child(
                Checkbox::new(("auto", id as u64))
                    .label(hexa_i18n::t("Auto", "Otomatis"))
                    .checked(rule.autostart)
                    .tooltip(hexa_i18n::t(
                        "Start when a session to this host connects",
                        "Jalankan saat sesi ke host ini tersambung",
                    ))
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        this.set_autostart(&for_auto, *on, cx)
                    })),
            )
            .child(
                Button::new(("edit", id as u64))
                    .small()
                    .ghost()
                    .icon(IconName::Pencil)
                    .tooltip("Edit")
                    .accessibility_label("Edit")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit(for_edit.clone(), window, cx)
                    })),
            )
            .child(
                Button::new(("delete", id as u64))
                    .small()
                    .ghost()
                    .icon(IconName::Trash)
                    .tooltip(hexa_i18n::t("Delete", "Hapus"))
                    .accessibility_label(hexa_i18n::t("Delete", "Hapus"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_delete(&for_delete, window, cx)
                    })),
            )
            .into_any_element()
    }
}

impl Render for ForwardingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rules = self.store.forward_rules().unwrap_or_default();
        let hosts = self.store.hosts().unwrap_or_default();
        let empty = rules.is_empty();
        let rows: Vec<AnyElement> = rules
            .into_iter()
            .map(|rule| {
                let host = hosts.iter().find(|h| h.id == rule.host_id);
                self.render_rule(rule, host, cx)
            })
            .collect();

        let panel = self.render_panel(cx);
        let list = v_flex()
            .size_full()
            .child(
                ui::toolbar(cx).child(
                    ui::pill(cx).child(
                        Button::new("new-rule")
                            .small()
                            .ghost()
                            .icon(IconName::Plus)
                            .label(hexa_i18n::t("New forwarding", "Forwarding baru"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit(
                                    ForwardRule {
                                        bind_address: "127.0.0.1".into(),
                                        target_host: "localhost".into(),
                                        ..Default::default()
                                    },
                                    window,
                                    cx,
                                )
                            })),
                    ),
                ),
            )
            .child(if empty {
                ui::empty_state(
                    IconName::Forward,
                    hexa_i18n::t("Set up port forwarding", "Siapkan port forwarding"),
                    hexa_i18n::t("Save port forwarding to access databases, web apps, and other services.", "Simpan port forwarding untuk membuka database, aplikasi web, dan layanan lain lewat SSH."),
                    cx,
                )
                .into_any_element()
            } else {
                ui::page_body("forwarding")
                    .child(ui::section("Port Forwarding", v_flex().gap_2().children(rows)))
                    .into_any_element()
            });
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_row()
            .child(div().flex_1().min_w_0().h_full().child(list))
            .children(panel)
    }
}

#[derive(Clone)]
struct HostChoice {
    title: SharedString,
    id: i64,
}

impl SelectItem for HostChoice {
    type Value = i64;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &i64 {
        &self.id
    }
}

/// One page of the forwarding wizard.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Kind,
    Listen,
    Host,
    Destination,
}

struct ForwardForm {
    store: Rc<Store>,
    rule: ForwardRule,
    kind: ForwardKind,
    host: Entity<SelectState<Vec<HostChoice>>>,
    label: Entity<InputState>,
    bind_address: Entity<InputState>,
    bind_port: Entity<InputState>,
    target_host: Entity<InputState>,
    target_port: Entity<InputState>,
    autostart: bool,
    /// The wizard page, or `None` for the whole form.
    step: Option<Step>,
    error: Option<SharedString>,
}

impl ForwardForm {
    fn new(
        store: Rc<Store>,
        hosts: Vec<Host>,
        rule: ForwardRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = hosts.iter().position(|h| h.id == rule.host_id).unwrap_or(0);
        let choices = hosts
            .into_iter()
            .map(|h| HostChoice {
                title: format!("{} ({})", h.label, h.address).into(),
                id: h.id,
            })
            .collect();
        let host =
            cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(selected)), window, cx));
        let mut text = |value: String, placeholder: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let port = |p: u16| if p == 0 { String::new() } else { p.to_string() };
        let step = (rule.id == 0).then_some(Step::Kind);
        Self {
            label: text(rule.label.clone(), "Label"),
            bind_address: text(rule.bind_address.clone(), "127.0.0.1"),
            bind_port: text(port(rule.bind_port), "5433"),
            target_host: text(rule.target_host.clone(), "localhost"),
            target_port: text(port(rule.target_port), "5432"),
            kind: rule.kind,
            autostart: rule.autostart,
            host,
            store,
            rule,
            step,
            error: None,
        }
    }

    fn steps(&self) -> Vec<Step> {
        let mut steps = vec![Step::Kind, Step::Listen, Step::Host];
        if self.kind != ForwardKind::Dynamic {
            steps.push(Step::Destination);
        }
        steps
    }

    fn first_field(&self, cx: &App) -> FocusHandle {
        match self.step {
            Some(_) => self.bind_port.read(cx).focus_handle(cx),
            None => self.label.read(cx).focus_handle(cx),
        }
    }

    fn value(input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().trim().to_string()
    }

    fn port(text: String) -> Option<u16> {
        text.parse::<u16>().ok().filter(|p| *p > 0)
    }

    /// What is wrong on one wizard page, if anything.
    fn check(&self, step: Step, cx: &App) -> Option<&'static str> {
        match step {
            Step::Kind => None,
            Step::Listen => Self::port(Self::value(&self.bind_port, cx))
                .is_none()
                .then(|| hexa_i18n::t("Port number must be 1–65535", "Nomor port harus 1–65535")),
            Step::Host => self
                .host
                .read(cx)
                .selected_value()
                .is_none()
                .then(|| hexa_i18n::t("Select host", "Pilih host")),
            Step::Destination => {
                if Self::value(&self.target_host, cx).is_empty() {
                    Some(hexa_i18n::t(
                        "Destination address is required",
                        "Alamat tujuan wajib diisi",
                    ))
                } else if Self::port(Self::value(&self.target_port, cx)).is_none() {
                    Some(hexa_i18n::t(
                        "Destination port must be 1–65535",
                        "Port tujuan harus angka 1–65535",
                    ))
                } else {
                    None
                }
            }
        }
    }

    /// Next wizard page; after the last one the whole form shows for review.
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = self.step else {
            return;
        };
        if let Some(error) = self.check(step, cx) {
            self.error = Some(error.into());
            cx.notify();
            return;
        }
        self.error = None;
        let steps = self.steps();
        let ix = steps.iter().position(|s| *s == step).unwrap_or(0);
        self.step = steps.get(ix + 1).copied();
        let focus = match self.step {
            Some(Step::Listen) => Some(self.bind_port.read(cx).focus_handle(cx)),
            Some(Step::Destination) => Some(self.target_host.read(cx).focus_handle(cx)),
            None => Some(self.label.read(cx).focus_handle(cx)),
            _ => None,
        };
        if let Some(focus) = focus {
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.step {
            let steps = self.steps();
            let ix = steps.iter().position(|s| *s == step).unwrap_or(0);
            self.step = Some(steps[ix.saturating_sub(1)]);
            self.error = None;
            cx.notify();
        }
    }

    fn set_step(&mut self, step: Option<Step>, cx: &mut Context<Self>) {
        self.step = step;
        self.error = None;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) -> Option<ForwardRule> {
        let mut rule = self.rule.clone();
        rule.kind = self.kind;
        rule.autostart = self.autostart;
        rule.label = Self::value(&self.label, cx);
        rule.bind_address = Self::value(&self.bind_address, cx);
        if rule.bind_address.is_empty() {
            rule.bind_address = "127.0.0.1".into();
        }
        rule.host_id = self.host.read(cx).selected_value().copied().unwrap_or(0);
        let mut error = self
            .steps()
            .into_iter()
            .find_map(|step| self.check(step, cx));
        if error.is_none() && rule.host_id == 0 {
            error = Some(hexa_i18n::t("Select host", "Pilih host"));
        }
        if let Some(error) = error {
            self.error = Some(error.into());
            cx.notify();
            return None;
        }
        rule.bind_port = Self::port(Self::value(&self.bind_port, cx)).unwrap_or_default();
        if rule.kind == ForwardKind::Dynamic {
            rule.target_host.clear();
            rule.target_port = 0;
        } else {
            rule.target_host = Self::value(&self.target_host, cx);
            rule.target_port = Self::port(Self::value(&self.target_port, cx)).unwrap_or_default();
        }
        if let Err(err) = self.store.save_forward_rule(&mut rule) {
            self.error =
                Some(hexa_i18n::tf!("Could not save: {err}", "Gagal menyimpan: {err}").into());
            cx.notify();
            return None;
        }
        self.rule = rule.clone();
        Some(rule)
    }

    fn kind_name(kind: ForwardKind) -> &'static str {
        match kind {
            ForwardKind::Local => "Local",
            ForwardKind::Remote => "Remote",
            ForwardKind::Dynamic => "Dynamic",
        }
    }

    fn kind_help(kind: ForwardKind) -> &'static str {
        match kind {
            ForwardKind::Local => hexa_i18n::t(
                "Local forwarding opens a port on this computer. Whatever connects to it reaches the destination through the SSH host, for example a database that only the server can see.",
                "Local forwarding membuka port di komputer ini. Apa pun yang tersambung ke port itu sampai ke tujuan lewat host SSH, misalnya database yang hanya terlihat dari server.",
            ),
            ForwardKind::Remote => hexa_i18n::t(
                "Remote forwarding opens a port on the SSH host. Whatever connects to it there reaches the destination through this computer, for example to show a local web app to the server.",
                "Remote forwarding membuka port di host SSH. Apa pun yang tersambung ke port itu di sana sampai ke tujuan lewat komputer ini, misalnya untuk memperlihatkan aplikasi web lokal ke server.",
            ),
            ForwardKind::Dynamic => hexa_i18n::t(
                "Dynamic forwarding runs a SOCKS5 proxy on this computer. Apps set to use it reach any address through the SSH host.",
                "Dynamic forwarding menjalankan proxy SOCKS5 di komputer ini. Aplikasi yang memakainya bisa ke alamat mana pun lewat host SSH.",
            ),
        }
    }

    fn render_kind_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = self.kind;
        h_flex()
            .gap_1()
            .p_0p5()
            .rounded(theme.radius)
            .bg(theme.muted)
            .children(ForwardKind::ALL.iter().map(|kind| {
                let kind = *kind;
                Button::new(SharedString::from(format!(
                    "fwd-kind-{}",
                    Self::kind_name(kind)
                )))
                .small()
                .flex_1()
                .when(kind == current, |b| b.primary())
                .when(kind != current, |b| b.ghost())
                .label(Self::kind_name(kind))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.kind = kind;
                    cx.notify();
                }))
            }))
    }

    /// Who listens and where the traffic goes, as three boxes.
    fn render_diagram(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        // The box the current wizard page asks about stands out.
        let focus = match self.step {
            Some(Step::Host) => IconName::Server,
            Some(Step::Destination) => IconName::Globe,
            _ => match self.kind {
                ForwardKind::Remote => IconName::Server,
                _ => IconName::Monitor,
            },
        };
        let node = |icon: IconName, label: &'static str| {
            let lit = icon == focus;
            v_flex()
                .flex_1()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .size_10()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(if lit { theme.primary } else { theme.border })
                        .bg(if lit { theme.primary } else { theme.secondary })
                        .text_color(if lit {
                            theme.primary_foreground
                        } else {
                            theme.foreground
                        })
                        .child(Icon::new(icon)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_center()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
        };
        let arrow = || {
            div()
                .pb_5()
                .text_color(theme.muted_foreground)
                .child(Icon::new(IconName::ArrowRight).small())
        };
        let this_computer = hexa_i18n::t("This computer", "Komputer ini");
        let ssh_host = hexa_i18n::t("SSH host", "Host SSH");
        let destination = hexa_i18n::t("Destination", "Tujuan");
        let row = h_flex().gap_1().py_2();
        match self.kind {
            ForwardKind::Local => row
                .child(node(IconName::Monitor, this_computer))
                .child(arrow())
                .child(node(IconName::Server, ssh_host))
                .child(arrow())
                .child(node(IconName::Globe, destination)),
            ForwardKind::Remote => row
                .child(node(IconName::Server, ssh_host))
                .child(arrow())
                .child(node(IconName::Monitor, this_computer))
                .child(arrow())
                .child(node(IconName::Globe, destination)),
            ForwardKind::Dynamic => row
                .child(node(
                    IconName::Monitor,
                    hexa_i18n::t("SOCKS5 on this computer", "SOCKS5 di komputer ini"),
                ))
                .child(arrow())
                .child(node(IconName::Server, ssh_host))
                .child(arrow())
                .child(node(
                    IconName::Globe,
                    hexa_i18n::t("Any address", "Alamat mana pun"),
                )),
        }
    }

    fn listen_labels(&self) -> (&'static str, &'static str) {
        match self.kind {
            ForwardKind::Remote => (
                hexa_i18n::t("Remote port number *", "Nomor port remote *"),
                hexa_i18n::t("Bind address on the server", "Alamat bind di server"),
            ),
            _ => (
                hexa_i18n::t("Local port number *", "Nomor port lokal *"),
                hexa_i18n::t("Bind address", "Alamat bind"),
            ),
        }
    }

    fn render_wizard(&self, step: Step, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let steps = self.steps();
        let ix = steps.iter().position(|s| *s == step).unwrap_or(0);
        let (port_label, bind_label) = self.listen_labels();
        let body = match step {
            Step::Kind => v_flex()
                .gap_3()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(hexa_i18n::t(
                    "Select the port forwarding type",
                    "Pilih jenis port forwarding",
                )))
                .child(self.render_kind_picker(cx))
                .child(self.render_diagram(cx))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(Self::kind_help(self.kind)),
                ),
            Step::Listen => v_flex()
                .gap_3()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(match self.kind {
                            ForwardKind::Remote => hexa_i18n::t(
                                "Which port should the server open?",
                                "Port mana yang dibuka di server?",
                            ),
                            _ => hexa_i18n::t(
                                "Which port should this computer open?",
                                "Port mana yang dibuka di komputer ini?",
                            ),
                        }),
                )
                .child(self.render_diagram(cx))
                .child(field(port_label, Input::new(&self.bind_port), cx))
                .child(field(bind_label, Input::new(&self.bind_address), cx)),
            Step::Host => v_flex()
                .gap_3()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(hexa_i18n::t(
                    "Which SSH host does the traffic go through?",
                    "Lalu lintas lewat host SSH mana?",
                )))
                .child(self.render_diagram(cx))
                .child(field(
                    hexa_i18n::t("Intermediate host *", "Host perantara *"),
                    Select::new(&self.host),
                    cx,
                )),
            Step::Destination => v_flex()
                .gap_3()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(hexa_i18n::t(
                    "Where does the traffic end up?",
                    "Lalu lintas berakhir di mana?",
                )))
                .child(self.render_diagram(cx))
                .child(field(
                    hexa_i18n::t("Destination address *", "Alamat tujuan *"),
                    Input::new(&self.target_host),
                    cx,
                ))
                .child(field(
                    hexa_i18n::t("Destination port number *", "Nomor port tujuan *"),
                    Input::new(&self.target_port),
                    cx,
                )),
        };
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(hexa_i18n::tf!(
                        "Step {} of {}",
                        "Langkah {} dari {}",
                        ix + 1,
                        steps.len()
                    )),
            )
            .child(body)
            .into_any_element()
    }

    fn render_full(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (port_label, bind_label) = self.listen_labels();
        let letter = match self.kind {
            ForwardKind::Local => "L",
            ForwardKind::Remote => "R",
            ForwardKind::Dynamic => "D",
        };
        let card = || {
            v_flex()
                .gap_3()
                .p_3()
                .rounded(theme.radius_lg)
                .bg(theme.background)
                .border_1()
                .border_color(theme.border)
        };
        v_flex()
            .gap_4()
            .child(
                card().child(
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
                                .font_weight(FontWeight::BOLD)
                                .child(letter),
                        )
                        .child(div().flex_1().child(Input::new(&self.label))),
                ),
            )
            .child(card().child(self.render_kind_picker(cx)))
            .child(
                card()
                    .child(field(port_label, Input::new(&self.bind_port), cx))
                    .child(field(bind_label, Input::new(&self.bind_address), cx))
                    .child(field(
                        hexa_i18n::t("Intermediate host *", "Host perantara *"),
                        Select::new(&self.host),
                        cx,
                    ))
                    .when(self.kind != ForwardKind::Dynamic, |this| {
                        this.child(field(
                            hexa_i18n::t("Destination address *", "Alamat tujuan *"),
                            Input::new(&self.target_host),
                            cx,
                        ))
                        .child(field(
                            hexa_i18n::t("Destination port number *", "Nomor port tujuan *"),
                            Input::new(&self.target_port),
                            cx,
                        ))
                    }),
            )
            .child(
                Checkbox::new("autostart")
                    .label(hexa_i18n::t(
                        "Start automatically when a session to this host connects",
                        "Jalankan otomatis saat sesi ke host ini tersambung",
                    ))
                    .checked(self.autostart)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.autostart = *on;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("open-wizard")
                    .link()
                    .small()
                    .label(hexa_i18n::t(
                        "Open Port Forwarding Wizard",
                        "Buka wizard port forwarding",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.set_step(Some(Step::Kind), cx))),
            )
            .into_any_element()
    }
}

fn field(label: &'static str, input: impl IntoElement, cx: &App) -> impl IntoElement {
    v_flex()
        .gap_1()
        .flex_1()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(input)
}

impl Render for ForwardForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.error.clone();
        let danger = cx.theme().danger;
        v_flex()
            .gap_3()
            .child(match self.step {
                Some(step) => self.render_wizard(step, cx),
                None => self.render_full(cx),
            })
            .when_some(error, |this, error| {
                this.child(div().text_sm().text_color(danger).child(error))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{describe, format_bytes};
    use hexa_store::{ForwardKind, ForwardRule};

    #[test]
    fn describes_rules() {
        let mut rule = ForwardRule {
            kind: ForwardKind::Local,
            bind_address: "127.0.0.1".into(),
            bind_port: 5433,
            target_host: "db".into(),
            target_port: 5432,
            ..Default::default()
        };
        assert_eq!(describe(&rule), "-L 127.0.0.1:5433 → db:5432");
        rule.kind = ForwardKind::Dynamic;
        rule.bind_port = 1080;
        assert_eq!(describe(&rule), "-D 127.0.0.1:1080 (SOCKS5)");
        assert_eq!(format_bytes(2048), "2.0 KB");
    }
}
