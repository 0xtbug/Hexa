//! Host and group editors shown inside dialogs.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::select::{Select, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Icon, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_store::{Group, Host, Store};
use hexa_terminal::SCHEMES;
use hexa_vault::Vault;

use crate::{HOST_COLORS, host_color};

/// One option in a select: a label and the id (or role) it stands for.
#[derive(Clone)]
pub(crate) struct Choice<V: Clone + PartialEq + 'static> {
    title: SharedString,
    value: V,
}

impl<V: Clone + PartialEq + 'static> SelectItem for Choice<V> {
    type Value = V;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &V {
        &self.value
    }
}

/// Encodings older servers and devices use, besides UTF-8.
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

fn select<V: Clone + PartialEq + 'static>(
    choices: Vec<Choice<V>>,
    selected: &V,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SelectState<Vec<Choice<V>>>> {
    let ix = choices
        .iter()
        .position(|c| &c.value == selected)
        .unwrap_or(0);
    cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(ix)), window, cx))
}

fn identity_choices(vault: &Entity<Vault>, none: &str, cx: &App) -> Vec<Choice<Option<i64>>> {
    std::iter::once(Choice {
        title: none.to_string().into(),
        value: None,
    })
    .chain(vault.read(cx).identities().into_iter().map(|i| Choice {
        title: i.name.into(),
        value: Some(i.id),
    }))
    .collect()
}

/// Groups as "parent / child" paths, optionally leaving one out (a group
/// cannot be its own parent).
fn group_choices(groups: &[Group], exclude: Option<i64>) -> Vec<Choice<Option<i64>>> {
    let mut choices = vec![Choice {
        title: hexa_i18n::t("No group", "Tanpa grup").into(),
        value: None,
    }];
    let mut paths: Vec<(String, i64)> = groups
        .iter()
        .filter(|g| Some(g.id) != exclude)
        .map(|g| (group_path(groups, g.id), g.id))
        .collect();
    paths.sort();
    choices.extend(paths.into_iter().map(|(title, id)| Choice {
        title: title.into(),
        value: Some(id),
    }));
    choices
}

pub(crate) fn group_path(groups: &[Group], id: i64) -> String {
    let mut parts = Vec::new();
    let mut next = Some(id);
    while let Some(id) = next {
        let Some(group) = groups.iter().find(|g| g.id == id) else {
            break;
        };
        parts.push(group.name.as_str());
        next = group.parent_id;
        if parts.len() > groups.len() {
            break;
        }
    }
    parts.reverse();
    parts.join(" / ")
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

type IdSelect = Entity<SelectState<Vec<Choice<Option<i64>>>>>;
type TextSelect = Entity<SelectState<Vec<Choice<String>>>>;

/// A titled card of fields, the way Termius groups its host settings.
fn card(title: Option<&'static str>, cx: &App) -> Div {
    let theme = cx.theme();
    let body = v_flex()
        .gap_3()
        .p_3()
        .rounded(theme.radius_lg)
        .bg(theme.background)
        .border_1()
        .border_color(theme.border);
    body.when_some(title, |this, title| {
        this.child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(title),
        )
    })
}

/// An option row: icon and name on the left, its control below.
fn option_row(
    icon: IconName,
    label: &'static str,
    hint: &'static str,
    control: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .gap_1p5()
        .child(
            h_flex()
                .gap_2()
                .child(Icon::new(icon).small().text_color(theme.muted_foreground))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .text_right()
                        .child(hint),
                ),
        )
        .child(control)
}

pub(crate) struct HostForm {
    store: Rc<Store>,
    vault: Entity<Vault>,
    host: Host,
    label: Entity<InputState>,
    address: Entity<InputState>,
    port: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    /// The box a new tag is typed into; the tags themselves are chips.
    tags: Entity<InputState>,
    tag_list: Vec<String>,
    /// Tags other hosts use, offered while typing.
    known_tags: Vec<String>,
    env: Entity<TextareaState>,
    identity: IdSelect,
    group: IdSelect,
    jump: IdSelect,
    snippet: IdSelect,
    color: TextSelect,
    backspace: TextSelect,
    scheme: TextSelect,
    charset: TextSelect,
    /// `telnet` or empty for SSH.
    protocol: String,
    agent_forwarding: bool,
    proxy_kind: TextSelect,
    proxy_host: Entity<InputState>,
    proxy_port: Entity<InputState>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl HostForm {
    pub fn new(
        store: Rc<Store>,
        vault: &Entity<Vault>,
        host: Host,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let groups = store.groups().unwrap_or_default();
        let text = |value: &str, placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.to_string();
            let placeholder = placeholder.to_string();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let label = text(
            &host.label,
            hexa_i18n::t("e.g. prod-api", "mis. prod-api"),
            window,
            cx,
        );
        let address = text(
            &host.address,
            hexa_i18n::t("IP or hostname", "IP atau nama host"),
            window,
            cx,
        );
        let port = text(&host.port.to_string(), "22", window, cx);
        let username = text(
            host.username.as_deref().unwrap_or(""),
            hexa_i18n::t("Username", "Nama pengguna"),
            window,
            cx,
        );
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(hexa_i18n::t("Password", "Password"))
        });
        let tags = text("", hexa_i18n::t("Tags", "Tag"), window, cx);
        // Enter or a comma turns the typed text into a chip.
        let tag_events = cx.subscribe_in(
            &tags,
            window,
            |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let text = input.read(cx).value().to_string();
                    this.add_tags(&text, window, cx);
                }
                InputEvent::Change if input.read(cx).value().contains(',') => {
                    let text = input.read(cx).value().to_string();
                    this.add_tags(&text, window, cx);
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        let mut known_tags: Vec<String> = store
            .hosts()
            .unwrap_or_default()
            .into_iter()
            .flat_map(|h| h.tags)
            .collect();
        known_tags.sort_by_key(|t| t.to_lowercase());
        known_tags.dedup();
        let tag_list = host.tags.clone();
        let env_text = host
            .env
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("\n");
        let env = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("LANG=en_US.UTF-8")
                .default_value(env_text)
        });
        let identity = select(
            identity_choices(
                vault,
                hexa_i18n::t("No key or identity", "Tanpa kunci atau identitas"),
                cx,
            ),
            &host.identity_id,
            window,
            cx,
        );
        let group = select(group_choices(&groups, None), &host.group_id, window, cx);
        let jump_choices = std::iter::once(Choice {
            title: hexa_i18n::t("Connect directly", "Hubungkan langsung").into(),
            value: None,
        })
        .chain(
            store
                .hosts()
                .unwrap_or_default()
                .into_iter()
                .filter(|h| h.id != host.id || host.id == 0)
                .map(|h| Choice {
                    title: format!("{} ({})", h.label, h.address).into(),
                    value: Some(h.id),
                }),
        )
        .collect();
        let jump = select(jump_choices, &host.jump_host_id, window, cx);
        let snippet_choices = std::iter::once(Choice {
            title: hexa_i18n::t("None", "Tidak ada").into(),
            value: None,
        })
        .chain(
            store
                .snippets()
                .unwrap_or_default()
                .into_iter()
                .map(|s| Choice {
                    title: s.name.into(),
                    value: Some(s.id),
                }),
        )
        .collect();
        let snippet = select(snippet_choices, &host.startup_snippet_id, window, cx);
        let text_choices = |items: Vec<(String, String)>| -> Vec<Choice<String>> {
            items
                .into_iter()
                .map(|(title, value)| Choice {
                    title: title.into(),
                    value,
                })
                .collect()
        };
        let color = select(
            text_choices(
                HOST_COLORS
                    .iter()
                    .map(|(role, en, id)| (hexa_i18n::t(en, id).to_string(), role.to_string()))
                    .collect(),
            ),
            &host.color,
            window,
            cx,
        );
        let backspace = select(
            text_choices(vec![
                (
                    hexa_i18n::t("Default (DEL)", "Default (DEL)").into(),
                    String::new(),
                ),
                ("Control-H".into(), "ctrl-h".into()),
            ]),
            &host.backspace,
            window,
            cx,
        );
        let scheme = select(
            text_choices(
                std::iter::once((
                    hexa_i18n::t("Follow the app", "Ikuti aplikasi").to_string(),
                    String::new(),
                ))
                .chain(
                    SCHEMES
                        .iter()
                        .map(|s| (s.name.to_string(), s.name.to_string())),
                )
                .collect(),
            ),
            &host.scheme,
            window,
            cx,
        );
        let charset = select(
            text_choices(
                std::iter::once(("UTF-8".to_string(), String::new()))
                    .chain(CHARSETS.iter().map(|c| (c.to_string(), c.to_string())))
                    .collect(),
            ),
            &host.charset,
            window,
            cx,
        );
        let proxy = hexa_session::Proxy::parse(&host.proxy);
        let proxy_kind = select(
            text_choices(vec![
                (
                    hexa_i18n::t("No proxy", "Tanpa proxy").to_string(),
                    String::new(),
                ),
                ("SOCKS5".into(), "socks5".into()),
                ("HTTP CONNECT".into(), "http".into()),
            ]),
            &match proxy.as_ref().map(|p| p.kind) {
                Some(hexa_session::ProxyKind::Socks5) => "socks5".to_string(),
                Some(hexa_session::ProxyKind::Http) => "http".to_string(),
                None => String::new(),
            },
            window,
            cx,
        );
        let proxy_host = text(
            proxy.as_ref().map(|p| p.host.as_str()).unwrap_or(""),
            hexa_i18n::t("Proxy host", "Host proxy"),
            window,
            cx,
        );
        let proxy_port = text(
            &proxy
                .as_ref()
                .map(|p| p.port.to_string())
                .unwrap_or_default(),
            "1080",
            window,
            cx,
        );
        Self {
            protocol: host.protocol.clone(),
            agent_forwarding: host.agent_forwarding,
            proxy_kind,
            proxy_host,
            proxy_port,
            store,
            vault: vault.clone(),
            host,
            label,
            address,
            port,
            username,
            password,
            tag_list,
            known_tags,
            tags,
            env,
            identity,
            group,
            jump,
            snippet,
            color,
            backspace,
            scheme,
            charset,
            error: None,
            _subscriptions: vec![tag_events],
        }
    }

    /// Adds the comma-separated tags in `text` as chips and empties the box.
    fn add_tags(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        for tag in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            if !self.tag_list.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                self.tag_list.push(tag.to_string());
            }
        }
        self.tags
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn remove_tag(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.tag_list.len() {
            self.tag_list.remove(ix);
            cx.notify();
        }
    }

    /// The chips, the box for a new one, and the tags other hosts use that
    /// match what is typed.
    fn render_tags(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let typed = self.tags.read(cx).value().trim().to_lowercase();
        let focused = self.tags.read(cx).focus_handle(cx).is_focused(window);
        let suggestions: Vec<String> = self
            .known_tags
            .iter()
            .filter(|t| {
                !self
                    .tag_list
                    .iter()
                    .any(|have| have.eq_ignore_ascii_case(t))
            })
            .filter(|t| t.to_lowercase().contains(&typed))
            .take(6)
            .cloned()
            .collect();
        let open = (focused || !typed.is_empty()) && !suggestions.is_empty();
        v_flex()
            .gap_2()
            .when(!self.tag_list.is_empty(), |this| {
                this.child(h_flex().flex_wrap().gap_1().children(
                    self.tag_list.iter().enumerate().map(|(ix, tag)| {
                        h_flex()
                            .gap_1()
                            .pl_2()
                            .rounded(theme.radius)
                            .bg(theme.secondary)
                            .text_xs()
                            .items_center()
                            .child(tag.clone())
                            .child(
                                Button::new(("remove-tag", ix))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .accessibility_label(hexa_i18n::tf!(
                                        "Remove {tag}",
                                        "Hapus {tag}"
                                    ))
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.remove_tag(ix, cx)),
                                    ),
                            )
                    }),
                ))
            })
            .child(
                Input::new(&self.tags).prefix(
                    Icon::new(IconName::Tags)
                        .small()
                        .text_color(theme.muted_foreground),
                ),
            )
            .when(open, |this| {
                this.child(
                    v_flex()
                        .p_1()
                        .rounded(theme.radius)
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .children(suggestions.into_iter().enumerate().map(|(ix, tag)| {
                            h_flex()
                                .id(("tag-suggestion", ix))
                                .gap_2()
                                .px_2()
                                .py_1()
                                .rounded(theme.radius)
                                .text_sm()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.accent))
                                .child(
                                    Icon::new(IconName::Tags)
                                        .xsmall()
                                        .text_color(theme.muted_foreground),
                                )
                                .child(tag.clone())
                                // On press, before the box loses focus and the list goes.
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        this.add_tags(&tag, window, cx)
                                    }),
                                )
                        })),
                )
            })
            .into_any_element()
    }

    pub fn first_field(&self, cx: &App) -> FocusHandle {
        self.address.read(cx).focus_handle(cx)
    }

    /// Switches between SSH and Telnet, moving the port along when it is
    /// still the other protocol's default.
    fn set_protocol(&mut self, protocol: &str, window: &mut Window, cx: &mut Context<Self>) {
        let port = self.port.read(cx).value().trim().to_string();
        let swap = match protocol {
            "telnet" if port == "22" || port.is_empty() => Some("23"),
            "" if port == "23" || port.is_empty() => Some("22"),
            _ => None,
        };
        if let Some(port) = swap {
            self.port
                .update(cx, |state, cx| state.set_value(port, window, cx));
        }
        self.protocol = protocol.to_string();
        cx.notify();
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Saves and returns the host, or shows what is wrong.
    pub fn submit(&mut self, cx: &mut Context<Self>) -> Option<Host> {
        let value =
            |input: &Entity<InputState>, cx: &App| input.read(cx).value().trim().to_string();
        let mut host = self.host.clone();
        host.address = value(&self.address, cx);
        host.label = value(&self.label, cx);
        if host.label.is_empty() {
            host.label = host.address.clone();
        }
        let port = value(&self.port, cx);
        let username = value(&self.username, cx);
        host.username = (!username.is_empty()).then_some(username);
        // Chips, plus anything still in the box.
        host.tags = self.tag_list.clone();
        for tag in value(&self.tags, cx)
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            if !host.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                host.tags.push(tag.to_string());
            }
        }
        host.env = self
            .env
            .read(cx)
            .value()
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .filter(|(k, _)| !k.is_empty())
            .collect();
        host.identity_id = self.identity.read(cx).selected_value().cloned().flatten();
        host.group_id = self.group.read(cx).selected_value().cloned().flatten();
        host.jump_host_id = self.jump.read(cx).selected_value().cloned().flatten();
        host.startup_snippet_id = self.snippet.read(cx).selected_value().cloned().flatten();
        let text = |select: &TextSelect, cx: &App| {
            select
                .read(cx)
                .selected_value()
                .cloned()
                .unwrap_or_default()
        };
        host.color = text(&self.color, cx);
        host.backspace = text(&self.backspace, cx);
        host.scheme = text(&self.scheme, cx);
        host.charset = text(&self.charset, cx);
        host.protocol = self.protocol.clone();
        host.agent_forwarding = self.agent_forwarding;
        let proxy_kind = text(&self.proxy_kind, cx);
        let proxy_host = value(&self.proxy_host, cx);
        let proxy_port = value(&self.proxy_port, cx);
        host.proxy = if proxy_kind.is_empty() {
            String::new()
        } else {
            format!("{proxy_kind}://{proxy_host}:{proxy_port}")
        };
        let password = self.password.read(cx).value().to_string();

        let error = if host.address.is_empty() {
            Some(hexa_i18n::t("Address is required", "Alamat wajib diisi"))
        } else if host.address.contains(char::is_whitespace) {
            Some(hexa_i18n::t(
                "Address cannot contain spaces",
                "Alamat tidak boleh berisi spasi",
            ))
        } else if !host.proxy.is_empty() && hexa_session::Proxy::parse(&host.proxy).is_none() {
            Some(hexa_i18n::t(
                "The proxy needs a host and a port (1–65535)",
                "Proxy perlu host dan port (1–65535)",
            ))
        } else if host.id != 0 && host.jump_host_id == Some(host.id) {
            Some(hexa_i18n::t(
                "A host cannot chain through itself",
                "Host tidak bisa melompat lewat dirinya sendiri",
            ))
        } else if !password.is_empty() && !self.vault.read(cx).is_unlocked() {
            Some(hexa_i18n::t(
                "Unlock the vault to save a password",
                "Buka Vault dulu untuk menyimpan password",
            ))
        } else {
            match port.parse::<u16>() {
                Ok(p) if p > 0 => {
                    host.port = p;
                    None
                }
                _ => Some(hexa_i18n::t(
                    "Port must be 1–65535",
                    "Port harus angka 1–65535",
                )),
            }
        };
        if let Some(error) = error {
            self.error = Some(error.into());
            cx.notify();
            return None;
        }
        // A typed password becomes a vault identity the host logs in with.
        if !password.is_empty() {
            let name = hexa_i18n::tf!("{} password", "Password {}", host.label);
            let user = host.username.clone();
            match self
                .vault
                .update(cx, |v, cx| v.add_password(&name, user, &password, cx))
            {
                Ok(id) => host.identity_id = Some(id),
                Err(err) => {
                    self.error = Some(err.to_string().into());
                    cx.notify();
                    return None;
                }
            }
        }
        if let Err(err) = self.store.save_host(&mut host) {
            self.error =
                Some(hexa_i18n::tf!("Could not save: {err}", "Gagal menyimpan: {err}").into());
            cx.notify();
            return None;
        }
        self.host = host.clone();
        Some(host)
    }
}

impl Render for HostForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tile_color = host_color(&self.host.color, &theme).unwrap_or(theme.primary);
        let tags = self.render_tags(window, cx);
        let t = hexa_i18n::t;
        let telnet = self.protocol == "telnet";
        let proxy_on = self
            .proxy_kind
            .read(cx)
            .selected_value()
            .is_some_and(|k| !k.is_empty());
        v_flex()
            .gap_4()
            .child(
                card(Some(t("Address", "Alamat")), cx).child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        // The OS found on the last connect, like Termius.
                        .child(if self.host.os.is_empty() {
                            div()
                                .size_9()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(theme.radius)
                                .bg(tile_color)
                                .text_color(theme.primary_foreground)
                                .child(Icon::new(IconName::Server))
                        } else {
                            hexa_theme::os::host_tile(&self.host.os, rems(2.25), cx)
                        })
                        .child(div().flex_1().child(Input::new(&self.address))),
                ),
            )
            .child(
                card(Some(t("General", "Umum")), cx)
                    .child(Input::new(&self.label).prefix(Icon::new(IconName::Pencil).small().text_color(theme.muted_foreground)))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .size_8()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(theme.radius)
                                    .bg(theme.secondary)
                                    .text_color(theme.muted_foreground)
                                    .child(Icon::new(IconName::Folder).small()),
                            )
                            .child(div().flex_1().min_w_0().child(Select::new(&self.group).title_prefix(t("Group: ", "Grup: ")))),
                    )
                    .child(tags)
                    .child(
                        h_flex()
                            .gap_3()
                            .child(field(t("Color", "Warna"), Select::new(&self.color), cx))
                            .child(field("Backspace", Select::new(&self.backspace), cx)),
                    ),
            )
            .child(
                card(Some(t("Connection", "Koneksi")), cx)
                    .child(
                        h_flex()
                            .gap_1()
                            .p_0p5()
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .children([("", "SSH"), ("telnet", "Telnet")].map(|(value, name)| {
                                let on = self.protocol == value;
                                Button::new(SharedString::from(format!("protocol-{name}")))
                                    .small()
                                    .flex_1()
                                    .when(on, |b| b.primary())
                                    .when(!on, |b| b.ghost())
                                    .label(name)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_protocol(value, window, cx)
                                    }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .child(if telnet { t("Telnet on", "Telnet di") } else { t("SSH on", "SSH di") })
                            .child(div().w(rems(5.)).child(Input::new(&self.port)))
                            .child("port"),
                    )
                    .when(telnet, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(t(
                                    "Telnet sends everything, passwords too, unencrypted. Use it only for devices that have no SSH.",
                                    "Telnet mengirim semuanya, termasuk password, tanpa enkripsi. Pakai hanya untuk perangkat tanpa SSH.",
                                )),
                        )
                    })
                    .when(!telnet, |this| this.child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(t("Credentials", "Kredensial")),
                    )
                    .child(Input::new(&self.username))
                    .child(Input::new(&self.password).mask_toggle())
                    .child(field(t("Key or identity", "Kunci atau identitas"), Select::new(&self.identity), cx))),
            )
            .child(
                card(Some(t("Options", "Opsi")), cx)
                    .child(option_row(
                        IconName::Code,
                        t("Startup snippet", "Snippet awal"),
                        t("runs after login", "jalan setelah login"),
                        Select::new(&self.snippet),
                        cx,
                    ))
                    .when(!telnet, |this| {
                        this.child(option_row(
                            IconName::Link,
                            t("Host chaining", "Rantai host"),
                            t("jump through a host", "lompat lewat host"),
                            Select::new(&self.jump),
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(Icon::new(IconName::KeyRound).small().text_color(theme.muted_foreground))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t("Agent forwarding", "Agent forwarding")))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(t(
                                                    "The server can use keys from the SSH agent on this computer. Only for servers you trust.",
                                                    "Server bisa memakai key dari SSH agent di komputer ini. Hanya untuk server yang dipercaya.",
                                                )),
                                        ),
                                )
                                .child(
                                    Switch::new("agent-forwarding")
                                        .checked(self.agent_forwarding)
                                        .accessibility_label(t("Agent forwarding", "Agent forwarding"))
                                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                                            this.agent_forwarding = *on;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(option_row(
                        IconName::Globe,
                        "Proxy",
                        t("first hop only", "hop pertama saja"),
                        v_flex()
                            .gap_2()
                            .child(Select::new(&self.proxy_kind))
                            .when(proxy_on, |this| {
                                this.child(
                                    h_flex()
                                        .gap_2()
                                        .child(div().flex_1().child(Input::new(&self.proxy_host)))
                                        .child(div().w(rems(5.)).child(Input::new(&self.proxy_port))),
                                )
                            }),
                        cx,
                    ))
                    .when(!telnet, |this| {
                        this.child(option_row(
                            IconName::Braces,
                            t("Environment variables", "Variabel lingkungan"),
                            t("NAME=value per line", "NAMA=nilai per baris"),
                            Textarea::new(&self.env).h(rems(5.)),
                            cx,
                        ))
                    })
                    .child(option_row(
                        IconName::Palette,
                        t("Terminal theme", "Tema terminal"),
                        "",
                        Select::new(&self.scheme),
                        cx,
                    ))
                    .child(option_row(
                        IconName::Globe,
                        t("Charset", "Set karakter"),
                        t("For servers that do not speak UTF-8", "Untuk server yang tidak memakai UTF-8"),
                        Select::new(&self.charset),
                        cx,
                    )),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(theme.danger).child(error))
            })
    }
}

pub(crate) struct GroupForm {
    store: Rc<Store>,
    group: Group,
    name: Entity<InputState>,
    parent: IdSelect,
    username: Entity<InputState>,
    identity: IdSelect,
    error: Option<SharedString>,
}

impl GroupForm {
    pub fn new(
        store: Rc<Store>,
        vault: &Entity<Vault>,
        group: Group,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let groups = store.groups().unwrap_or_default();
        let name_value = group.name.clone();
        let user_value = group.default_username.clone().unwrap_or_default();
        let exclude = (group.id != 0).then_some(group.id);
        Self {
            name: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hexa_i18n::t("e.g. Production", "mis. Production"))
                    .default_value(name_value)
            }),
            parent: select(
                group_choices(&groups, exclude),
                &group.parent_id,
                window,
                cx,
            ),
            username: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hexa_i18n::t("Optional", "Opsional"))
                    .default_value(user_value)
            }),
            identity: select(
                identity_choices(
                    vault,
                    hexa_i18n::t("No default identity", "Tanpa identitas default"),
                    cx,
                ),
                &group.default_identity_id,
                window,
                cx,
            ),
            store,
            group,
            error: None,
        }
    }

    pub fn first_field(&self, cx: &App) -> FocusHandle {
        self.name.read(cx).focus_handle(cx)
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) -> bool {
        let mut group = self.group.clone();
        group.name = self.name.read(cx).value().trim().to_string();
        let username = self.username.read(cx).value().trim().to_string();
        group.default_username = (!username.is_empty()).then_some(username);
        group.parent_id = self.parent.read(cx).selected_value().cloned().flatten();
        group.default_identity_id = self.identity.read(cx).selected_value().cloned().flatten();
        if group.name.is_empty() {
            self.error =
                Some(hexa_i18n::t("Group name is required", "Nama grup wajib diisi").into());
            cx.notify();
            return false;
        }
        if let Err(err) = self.store.save_group(&mut group) {
            self.error =
                Some(hexa_i18n::tf!("Could not save: {err}", "Gagal menyimpan: {err}").into());
            cx.notify();
            return false;
        }
        true
    }
}

impl Render for GroupForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(field(
                hexa_i18n::t("Name", "Nama"),
                Input::new(&self.name),
                cx,
            ))
            .child(field(
                hexa_i18n::t("Parent group", "Di dalam grup"),
                Select::new(&self.parent),
                cx,
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(hexa_i18n::t(
                        "Hosts in this group use this login unless they set their own.",
                        "Host di grup ini memakai login berikut kalau tidak mengisi sendiri.",
                    )),
            )
            .child(field(
                hexa_i18n::t("Default username", "Username default"),
                Input::new(&self.username),
                cx,
            ))
            .child(field(
                hexa_i18n::t("Default identity", "Identitas default"),
                Select::new(&self.identity),
                cx,
            ))
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
    }
}
