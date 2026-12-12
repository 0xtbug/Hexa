//! The Plugins page: what is installed, what each plugin may do and costs,
//! and installing, enabling, restarting and removing plugins.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_i18n::{t, tf};
use hexa_theme::ui;

use crate::exec::Capability;
use crate::host::PluginHost;
use crate::inspector::InspectorView;
use crate::registry::{Installed, Pending};
use crate::worker::Status;
use crate::{Manifest, Permission, Risk};

/// How often CPU and memory figures refresh while the page shows.
const REFRESH: Duration = Duration::from_secs(2);

/// Where plugin authors start, linked from the empty page.
const AUTHORING_GUIDE: &str = "https://github.com/0xtbug/hexa/blob/main/docs/plugins.md";

pub struct PluginsView {
    host: Entity<PluginHost>,
    _subscription: Subscription,
}

impl PluginsView {
    pub fn new(host: Entity<PluginHost>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&host, |_, _, cx| cx.notify());
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        PluginsView {
            host,
            _subscription: subscription,
        }
    }

    fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(t("Install", "Pasang").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            _ = this.update_in(cx, |this, window, cx| this.install(path, window, cx));
        })
        .detach();
    }

    /// Loads a plugin from its source folder (development mode), then turns
    /// it on, asking for its permissions.
    fn pick_dev_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("Load", "Muat").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            _ = this.update_in(cx, |this, window, cx| {
                let loaded = this.host.update(cx, |host, cx| host.load_dev(&folder, cx));
                let plugin = loaded.map(|id| {
                    this.host
                        .read(cx)
                        .installed()
                        .iter()
                        .find(|p| p.manifest.id == id)
                        .cloned()
                });
                match plugin {
                    Ok(Some(plugin)) => this.enable(&plugin, window, cx),
                    Ok(None) => {}
                    Err(err) => {
                        window.push_notification(Notification::error(format!("{err:#}")), cx);
                    }
                }
            });
        })
        .detach();
    }

    fn inspect(&self, id: String, name: String, window: &mut Window, cx: &mut App) {
        let host = self.host.clone();
        let view = cx.new(|cx| InspectorView::new(host, id, cx));
        let title: SharedString = tf!("Inspect {}", "Periksa {}", name).into();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(title.clone())
                .width(px(760.))
                .child(view.clone())
        });
    }

    fn install(&mut self, source: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let pending = match self.host.read(cx).prepare_install(&source) {
            Ok(pending) => pending,
            Err(err) => {
                window.push_notification(Notification::error(format!("{err:#}")), cx);
                return;
            }
        };
        let m = &pending.manifest;
        let title = tf!("Install {}?", "Pasang {}?", m.name);
        let about = byline(m);
        let asked = pending.needs_approval.clone();
        // The dialog's callbacks may run more than once; the first OK takes
        // the pending install, and closing discards whatever is left.
        let slot = Rc::new(RefCell::new(Some(pending)));
        let close_slot = slot.clone();
        let host = self.host.clone();
        ask_permissions(
            title,
            about,
            asked.clone(),
            t("Allow and install", "Izinkan dan pasang"),
            move |window, cx| {
                let Some(pending) = slot.borrow_mut().take() else {
                    return;
                };
                let result = host.update(cx, |host, cx| {
                    host.commit_install(pending, asked.clone(), cx)
                });
                if let Err(err) = result {
                    window.push_notification(Notification::error(format!("{err:#}")), cx);
                }
            },
            move || {
                if let Some(pending) = close_slot.borrow_mut().take() {
                    Pending::discard(pending);
                }
            },
            window,
            cx,
        );
    }

    /// Turns a plugin on, first asking for permissions it wants but the
    /// user hasn't approved (a plugin copied into the folder by hand).
    fn enable(&mut self, plugin: &Installed, window: &mut Window, cx: &mut Context<Self>) {
        let id = plugin.manifest.id.clone();
        let asked = self.host.read(cx).ungranted(&id);
        let host = self.host.clone();
        let turn_on = move |approved: BTreeSet<Permission>, window: &mut Window, cx: &mut App| {
            let result = host.update(cx, |host, cx| {
                host.grant(&id, approved, cx)?;
                host.set_enabled(&id, true, cx)
            });
            if let Err(err) = result {
                window.push_notification(Notification::error(format!("{err:#}")), cx);
            }
        };
        if asked.is_empty() {
            turn_on(asked, window, cx);
            return;
        }
        let m = &plugin.manifest;
        ask_permissions(
            tf!("Turn on {}?", "Nyalakan {}?", m.name),
            byline(m),
            asked.clone(),
            t("Allow and turn on", "Izinkan dan nyalakan"),
            move |window, cx| turn_on(asked.clone(), window, cx),
            || {},
            window,
            cx,
        );
    }

    fn confirm_remove(&self, id: String, name: String, window: &mut Window, cx: &mut App) {
        let host = self.host.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (host, id) = (host.clone(), id.clone());
            alert
                .title(tf!("Remove {}?", "Hapus {}?", name))
                .description(t(
                    "The plugin and everything it stored are removed from this device.",
                    "Plugin dan semua data yang disimpannya dihapus dari perangkat ini.",
                ))
                .confirm()
                .cancel_text(t("Cancel", "Batal"))
                .ok_text(t("Remove", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    if let Err(err) = host.update(cx, |host, cx| host.remove(&id, cx)) {
                        window.push_notification(Notification::error(format!("{err:#}")), cx);
                    }
                    true
                })
        });
    }

    fn render_plugin(&self, ix: usize, plugin: &Installed, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let host = self.host.read(cx);
        let id = plugin.manifest.id.clone();
        let status = host.status(&id);
        let stats = host.stats(&id);
        let log_path = host.log_path(&id);
        let enabled = plugin.record.enabled;
        let m = &plugin.manifest;
        let byline = byline(m);
        let permissions: Vec<&'static str> =
            plugin.granted().iter().map(|p| p.describe()).collect();
        let mut grants = Vec::new();
        for (permission, capability, heading) in [
            (
                Permission::RemoteExec,
                Capability::RemoteExec,
                t("Runs commands on:", "Menjalankan perintah di:"),
            ),
            (
                Permission::TerminalRead,
                Capability::TerminalRead,
                t("Reads terminal on:", "Membaca terminal di:"),
            ),
            (
                Permission::TerminalWrite,
                Capability::TerminalWrite,
                t("Types into terminals on:", "Mengetik ke terminal di:"),
            ),
        ] {
            let hosts = host.host_grants(&id, capability);
            if plugin.granted().contains(&permission) && !hosts.is_empty() {
                grants.push((capability, heading, hosts));
            }
        }
        let state_line = match (&status, stats) {
            (None, _) => t("Off", "Mati").to_string(),
            (Some(Status::Starting), _) => t("Starting…", "Memulai…").to_string(),
            (Some(Status::Crashed(reason)), _) => {
                tf!("Stopped: {}", "Berhenti: {}", reason)
            }
            (Some(Status::Stopped), _) => t("Stopped", "Berhenti").to_string(),
            (Some(Status::Running), Some(stats)) => tf!(
                "Running · CPU {} ms · memory {:.1} MB",
                "Berjalan · CPU {} ms · memori {:.1} MB",
                stats.cpu.as_millis(),
                stats.memory as f64 / (1024.0 * 1024.0)
            ),
            (Some(Status::Running), None) => t("Running", "Berjalan").to_string(),
        };
        let crashed = matches!(status, Some(Status::Crashed(_)));
        let dev = plugin.dev;
        let name = m.name.clone();

        v_flex()
            .id(("plugin", ix))
            .gap_2()
            .p_3()
            .rounded(theme.radius_lg)
            .bg(theme.secondary)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(m.name.clone()),
                                    )
                                    .when(dev, |this| {
                                        this.child(
                                            div()
                                                .px_1p5()
                                                .rounded(theme.radius)
                                                .bg(theme.warning)
                                                .text_color(theme.warning_foreground)
                                                .text_xs()
                                                .child("dev"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(byline),
                            ),
                    )
                    .child(
                        Switch::new(("plugin-enabled", ix))
                            .checked(enabled)
                            .on_click(cx.listener({
                                let (id, plugin) = (id.clone(), plugin.clone());
                                move |this, on: &bool, window, cx| {
                                    if *on {
                                        this.enable(&plugin, window, cx);
                                        return;
                                    }
                                    let result = this
                                        .host
                                        .update(cx, |host, cx| host.set_enabled(&id, false, cx));
                                    if let Err(err) = result {
                                        window.push_notification(
                                            Notification::error(format!("{err:#}")),
                                            cx,
                                        );
                                    }
                                }
                            })),
                    ),
            )
            .when(!m.description.is_empty(), |this| {
                this.child(div().text_sm().child(m.description.clone()))
            })
            .when(!permissions.is_empty(), |this| {
                this.child(
                    v_flex()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .children(permissions.iter().map(|p| div().child(format!("• {p}")))),
                )
            })
            .children(grants.into_iter().map(|(capability, heading, hosts)| {
                v_flex()
                    .gap_1()
                    .text_xs()
                    .child(div().text_color(theme.muted_foreground).child(heading))
                    .children(hosts.into_iter().map(|(host_id, label)| {
                        let id = id.clone();
                        h_flex().gap_2().child(div().flex_1().child(label)).child(
                            Button::new(ElementId::Name(
                                format!("plugin-revoke-{ix}-{}-{host_id}", capability.as_str())
                                    .into(),
                            ))
                            .xsmall()
                            .ghost()
                            .label(t("Revoke", "Cabut"))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let result = this.host.update(cx, |host, _| {
                                        host.revoke_host(&id, capability, host_id)
                                    });
                                    if let Err(err) = result {
                                        window.push_notification(
                                            Notification::error(format!("{err:#}")),
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    }))
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(if crashed {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(state_line),
            )
            .child(
                h_flex()
                    .gap_2()
                    .when(crashed, |this| {
                        this.child(
                            Button::new(("plugin-restart", ix))
                                .small()
                                .label(t("Restart", "Mulai ulang"))
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.host.update(cx, |host, cx| host.restart(&id, cx));
                                    }
                                })),
                        )
                    })
                    .child(
                        Button::new(("plugin-inspect", ix))
                            .small()
                            .ghost()
                            .label(t("Inspect", "Periksa"))
                            .on_click(cx.listener({
                                let (id, name) = (id.clone(), name.clone());
                                move |this, _, window, cx| {
                                    this.inspect(id.clone(), name.clone(), window, cx)
                                }
                            })),
                    )
                    .child(
                        Button::new(("plugin-log", ix))
                            .small()
                            .ghost()
                            .label(t("Open log", "Buka log"))
                            .on_click(move |_, _, cx| cx.open_with_system(&log_path)),
                    )
                    .child(
                        Button::new(("plugin-remove", ix))
                            .small()
                            .ghost()
                            .label(if dev {
                                t("Unload", "Lepas")
                            } else {
                                t("Remove", "Hapus")
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !dev {
                                    this.confirm_remove(id.clone(), name.clone(), window, cx);
                                    return;
                                }
                                // Unloading leaves the folder alone, so it needs no asking.
                                let result = this.host.update(cx, |host, cx| host.remove(&id, cx));
                                if let Err(err) = result {
                                    window.push_notification(
                                        Notification::error(format!("{err:#}")),
                                        cx,
                                    );
                                }
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl Render for PluginsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.host.read(cx);
        let plugins: Vec<Installed> = host.installed().to_vec();
        let problems: Vec<(PathBuf, String)> = host.problems().to_vec();
        let plugins_dir = host.plugins_dir();
        let theme = cx.theme().clone();

        let toolbar = ui::toolbar(cx)
            .child(
                Button::new("plugin-install")
                    .small()
                    .primary()
                    .icon(IconName::Plus)
                    .label(t("Install from file…", "Pasang dari file…"))
                    .on_click(cx.listener(|this, _, window, cx| this.pick_file(window, cx))),
            )
            .child(
                Button::new("plugin-dev")
                    .small()
                    .ghost()
                    .icon(IconName::Folder)
                    .label(t(
                        "Load from folder (development)…",
                        "Muat dari folder (development)…",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.pick_dev_folder(window, cx))),
            )
            .child(
                Button::new("plugin-folder")
                    .small()
                    .ghost()
                    .icon(IconName::FolderOpen)
                    .label(t("Open plugins folder", "Buka folder plugin"))
                    .on_click(move |_, _, cx| {
                        let _ = std::fs::create_dir_all(&plugins_dir);
                        cx.open_with_system(&plugins_dir);
                    }),
            );

        let body = if plugins.is_empty() && problems.is_empty() {
            v_flex()
                .flex_1()
                .child(ui::empty_state(
                    IconName::Puzzle,
                    t("No plugins yet", "Belum ada plugin"),
                    t(
                        "Install a .hexa-plugin file, or read how to make one.",
                        "Pasang file .hexa-plugin, atau baca cara membuatnya.",
                    ),
                    cx,
                ))
                .child(
                    h_flex().justify_center().pb_6().child(
                        Button::new("plugin-guide")
                            .small()
                            .ghost()
                            .label(t("How to make a plugin", "Cara membuat plugin"))
                            .on_click(|_, _, cx| cx.open_url(AUTHORING_GUIDE)),
                    ),
                )
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = plugins
                .iter()
                .enumerate()
                .map(|(ix, p)| self.render_plugin(ix, p, cx))
                .collect();
            ui::page_body("plugins-page")
                .child(ui::section(
                    t("Installed", "Terpasang"),
                    v_flex().gap_3().children(rows),
                ))
                .when(!problems.is_empty(), |this| {
                    this.child(ui::section(
                        t("Could not load", "Gagal dimuat"),
                        v_flex()
                            .gap_2()
                            .text_xs()
                            .children(problems.into_iter().map(|(dir, reason)| {
                                div()
                                    .text_color(theme.danger)
                                    .child(format!("{}: {reason}", dir.display()))
                            })),
                    ))
                })
                .into_any_element()
        };

        v_flex().size_full().child(toolbar).child(body)
    }
}

/// "version · id · author" under a plugin's name.
fn byline(m: &Manifest) -> String {
    match &m.author {
        Some(author) => format!("{} · {} · {author}", m.version, m.id),
        None => format!("{} · {}", m.version, m.id),
    }
}

/// The permission dialog: what the plugin asks for, a warning that Hexa
/// can't verify the author, and Allow / Cancel.
#[allow(
    clippy::too_many_arguments,
    reason = "one call site per caller, all named"
)]
fn ask_permissions(
    title: String,
    about: String,
    asked: BTreeSet<Permission>,
    ok_text: &'static str,
    on_allow: impl Fn(&mut Window, &mut App) + 'static,
    on_close: impl Fn() + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let permissions: Vec<(&'static str, Risk)> =
        asked.iter().map(|p| (p.describe(), p.risk())).collect();
    let on_allow = Rc::new(on_allow);
    let on_close = Rc::new(on_close);
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (on_allow, on_close) = (on_allow.clone(), on_close.clone());
        let theme = cx.theme();
        let body = v_flex()
            .gap_2()
            .text_sm()
            .child(div().text_color(theme.muted_foreground).child(about.clone()))
            .when(permissions.is_empty(), |this| {
                this.child(t(
                    "It asks for no permissions.",
                    "Plugin ini tidak meminta izin apa pun.",
                ))
            })
            .when(!permissions.is_empty(), |this| {
                this.child(t("It asks to:", "Plugin ini meminta izin untuk:"))
                    .children(permissions.iter().map(|(p, risk)| match risk {
                        Risk::Normal => div().child(format!("• {p}")),
                        Risk::High => div().text_color(theme.danger).child(format!(
                            "• {p}: {}",
                            t(
                                "can run any command on servers you approve",
                                "bisa menjalankan perintah apa pun di server yang kamu setujui",
                            )
                        )),
                    }))
            })
            .child(div().text_color(theme.muted_foreground).child(t(
                "Hexa can't verify who made this plugin. Only install plugins you trust.",
                "Hexa tidak bisa memastikan siapa pembuat plugin ini. Pasang hanya plugin yang kamu percaya.",
            )));
        alert
            .title(title.clone())
            .description(body)
            .confirm()
            .cancel_text(t("Cancel", "Batal"))
            .ok_text(ok_text)
            .on_ok(move |_, window, cx| {
                on_allow(window, cx);
                true
            })
            .on_close(move |_, _, _| on_close())
    });
}
