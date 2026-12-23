//! The Serial tab: pick a COM port and its line settings, then the same tab
//! becomes the console.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_session::{BAUD_RATES, FlowControl, Parity, SerialParams, serial_ports};
use hexa_store::Store;

use crate::ssh::{HostOptions, SshPanel, SshState};

/// Sets one value on the page.
type Pick = Rc<dyn Fn(&mut SerialPage)>;
/// A menu entry: what it says and what picking it sets.
type Choice = (SharedString, Pick);

/// The Close button: the workspace closes the tab.
pub struct CloseSerial;

/// Encodings offered for the console, besides UTF-8.
const CHARSETS: [&str; 11] = [
    "ISO-8859-1",
    "ISO-8859-15",
    "Windows-1252",
    "Windows-1251",
    "KOI8-R",
    "Shift_JIS",
    "EUC-JP",
    "GBK",
    "GB18030",
    "Big5",
    "EUC-KR",
];

pub struct SerialPage {
    store: Rc<Store>,
    ports: Vec<String>,
    port: Option<String>,
    baud: u32,
    charset: String,
    data_bits: u8,
    stop_bits: u8,
    parity: Parity,
    flow: FlowControl,
    advanced: bool,
    /// The console, once connected.
    panel: Option<Entity<SshPanel>>,
    focus_handle: FocusHandle,
    _observe: Option<Subscription>,
}

impl EventEmitter<CloseSerial> for SerialPage {}

impl Focusable for SerialPage {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.panel {
            Some(panel) => panel.read(cx).focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl SerialPage {
    pub fn new(store: Rc<Store>, cx: &mut Context<Self>) -> Self {
        let ports = serial_ports();
        Self {
            store,
            port: ports.first().cloned(),
            ports,
            baud: 9600,
            charset: String::new(),
            data_bits: 8,
            stop_bits: 1,
            parity: Parity::None,
            flow: FlowControl::None,
            advanced: true,
            panel: None,
            focus_handle: cx.focus_handle(),
            _observe: None,
        }
    }

    pub fn label(&self) -> SharedString {
        self.port
            .clone()
            .filter(|_| self.panel.is_some())
            .unwrap_or_else(|| "Serial".into())
            .into()
    }

    pub fn subtitle(&self, cx: &App) -> SharedString {
        match &self.panel {
            Some(panel) => panel.read(cx).subtitle(),
            None => "serial".into(),
        }
    }

    pub fn panel(&self) -> Option<&Entity<SshPanel>> {
        self.panel.as_ref()
    }

    pub fn state(&self, cx: &App) -> SshState {
        match &self.panel {
            Some(panel) => panel.read(cx).state(),
            // The form is ready to use, like an open session.
            None => SshState::Connected,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.ports = serial_ports();
        if self.port.as_ref().is_none_or(|p| !self.ports.contains(p)) {
            self.port = self.ports.first().cloned();
        }
        cx.notify();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(port) = self.port.clone() else {
            return;
        };
        let params = SerialParams {
            data_bits: self.data_bits,
            stop_bits: self.stop_bits,
            parity: self.parity,
            flow: self.flow,
            ..SerialParams::new(port, self.baud)
        };
        let options = HostOptions {
            charset: self.charset.clone(),
            ..Default::default()
        };
        let panel = SshPanel::serial(params, options, self.store.clone(), window, cx);
        self._observe = Some(cx.observe(&panel, |_, _, cx| cx.notify()));
        let focus = panel.read(cx).focus_handle(cx);
        self.panel = Some(panel);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    /// A field that opens a menu of choices, with its name above the value.
    fn menu_field(
        &self,
        id: &'static str,
        title: &'static str,
        value: SharedString,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let current = value.clone();
        Button::new(id)
            .outline()
            .w_full()
            .h(rems(3.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .items_start()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(value),
                            ),
                    )
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .small()
                            .text_color(theme.muted_foreground),
                    ),
            )
            .dropdown_menu(move |menu, window, _| {
                let width = rems(26.).to_pixels(window.rem_size());
                choices.iter().fold(
                    menu.min_w(width)
                        .max_h(rems(20.).to_pixels(window.rem_size()))
                        .scrollable(true),
                    |menu, (label, pick)| {
                        let pick = pick.clone();
                        let this = this.clone();
                        menu.item(
                            PopupMenuItem::new(label.clone())
                                .checked(*label == current)
                                .on_click(move |_, _, cx| {
                                    _ = this.update(cx, |this, cx| {
                                        pick(this);
                                        cx.notify();
                                    });
                                }),
                        )
                    },
                )
            })
    }

    /// One row of mutually exclusive options, like Termius' segmented bars.
    fn segmented<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        title: &'static str,
        current: T,
        options: &[(T, &'static str)],
        set: fn(&mut Self, T),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .gap_1p5()
            .child(div().text_sm().child(title))
            .child(
                h_flex()
                    .gap_0p5()
                    .p_0p5()
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .children(options.iter().enumerate().map(|(ix, (value, label))| {
                        let value = *value;
                        let on = value == current;
                        Button::new(SharedString::from(format!("{id}-{ix}")))
                            .small()
                            .flex_1()
                            .when(on, |b| b.primary())
                            .when(!on, |b| b.ghost())
                            .label(*label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                set(this, value);
                                cx.notify();
                            }))
                    })),
            )
    }

    fn render_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let t = hexa_i18n::t;
        let ports: Vec<Choice> = self
            .ports
            .iter()
            .map(|p| {
                let pick = p.clone();
                (
                    SharedString::from(p.clone()),
                    Rc::new(move |this: &mut Self| this.port = Some(pick.clone())) as Pick,
                )
            })
            .collect();
        let bauds = BAUD_RATES
            .iter()
            .map(|&b| {
                (
                    SharedString::from(b.to_string()),
                    Rc::new(move |this: &mut Self| this.baud = b) as Pick,
                )
            })
            .collect();
        let charsets = std::iter::once("UTF-8")
            .chain(CHARSETS)
            .map(|c| {
                let value = if c == "UTF-8" {
                    String::new()
                } else {
                    c.to_string()
                };
                (
                    SharedString::from(c),
                    Rc::new(move |this: &mut Self| this.charset = value.clone()) as Pick,
                )
            })
            .collect();
        let port_label: SharedString = match &self.port {
            Some(port) => port.clone().into(),
            None => t("No serial ports found", "Tidak ada port serial").into(),
        };
        let charset_label: SharedString = if self.charset.is_empty() {
            "UTF-8".into()
        } else {
            self.charset.clone().into()
        };
        let ready = self.port.is_some();

        div()
            .id("serial-page")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w(rems(30.))
                    .mx_auto()
                    .py_10()
                    .gap_4()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                div()
                                    .size_10()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(theme.radius_lg)
                                    .bg(theme.secondary)
                                    .child(Icon::new(IconName::Usb)),
                            )
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Serial")),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(self.menu_field(
                                "serial-port",
                                t("Serial port", "Port serial"),
                                port_label,
                                ports,
                                cx,
                            )))
                            .child(
                                Button::new("serial-refresh")
                                    .ghost()
                                    .icon(IconName::RotateCcw)
                                    .tooltip(t("Look for ports again", "Cari port lagi"))
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                            ),
                    )
                    .when(self.ports.is_empty(), |this| {
                        this.child(div().text_xs().text_color(theme.muted_foreground).child(t(
                            "Plug in the console cable, then look for ports again.",
                            "Colokkan kabel konsol, lalu cari port lagi.",
                        )))
                    })
                    .child(self.menu_field(
                        "serial-baud",
                        t("Baud rate", "Baud rate"),
                        self.baud.to_string().into(),
                        bauds,
                        cx,
                    ))
                    .child(
                        v_flex()
                            .p_3()
                            .gap_4()
                            .rounded(theme.radius_lg)
                            .bg(theme.secondary)
                            .child(
                                h_flex()
                                    .id("serial-advanced")
                                    .cursor_pointer()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(t("Advanced", "Lanjutan")),
                                    )
                                    .child(
                                        Icon::new(if self.advanced {
                                            IconName::ChevronUp
                                        } else {
                                            IconName::ChevronDown
                                        })
                                        .small(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.advanced = !this.advanced;
                                        cx.notify();
                                    })),
                            )
                            .when(self.advanced, |this| {
                                this.child(self.menu_field(
                                    "serial-charset",
                                    t("Charset", "Set karakter"),
                                    charset_label,
                                    charsets,
                                    cx,
                                ))
                                .child(self.segmented(
                                    "data-bits",
                                    t("Data bits", "Bit data"),
                                    self.data_bits,
                                    &[(8, "8"), (7, "7"), (6, "6"), (5, "5")],
                                    |this, v| this.data_bits = v,
                                    cx,
                                ))
                                .child(self.segmented(
                                    "stop-bits",
                                    t("Stop bits", "Bit stop"),
                                    self.stop_bits,
                                    &[(1, "1"), (2, "2")],
                                    |this, v| this.stop_bits = v,
                                    cx,
                                ))
                                .child(self.segmented(
                                    "flow",
                                    t("Flow control", "Kontrol aliran"),
                                    self.flow,
                                    &[
                                        (FlowControl::None, t("None", "Tidak ada")),
                                        (FlowControl::RtsCts, "RTS/CTS"),
                                        (FlowControl::DsrDtr, "DSR/DTR"),
                                        (FlowControl::XonXoff, "XON/XOFF"),
                                    ],
                                    |this, v| this.flow = v,
                                    cx,
                                ))
                                .child(self.segmented(
                                    "parity",
                                    t("Parity", "Paritas"),
                                    self.parity,
                                    &[
                                        (Parity::None, t("No", "Tidak")),
                                        (Parity::Odd, t("Odd", "Ganjil")),
                                        (Parity::Even, t("Even", "Genap")),
                                    ],
                                    |this, v| this.parity = v,
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        h_flex()
                            .pt_2()
                            .child(
                                Button::new("serial-close")
                                    .label(t("Close", "Tutup"))
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseSerial))),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("serial-connect")
                                    .primary()
                                    .disabled(!ready)
                                    .label(t("Connect", "Konek"))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.connect(window, cx)),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for SerialPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.panel {
            Some(panel) => panel.clone().into_any_element(),
            None => self.render_form(cx),
        }
    }
}
