//! The Plugins page: what is installed, what each plugin may do and costs,
//! and installing, enabling, restarting and removing plugins.

mod browse;
mod detail;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_i18n::{t, tf};
use hexa_theme::ui;

use crate::exec::Capability;
use crate::host::PluginHost;
use crate::host::PluginHostEvent;
use crate::inspector::InspectorView;
use crate::registry::{Installed, Pending};
use crate::worker::Status;
use crate::{Category, Manifest, Permission, key_fingerprint};

/// How often CPU and memory figures refresh while the page shows.
const REFRESH: Duration = Duration::from_secs(2);

/// Where plugin authors start, linked from the empty page.
const AUTHORING_GUIDE: &str = "https://github.com/0xtbug/hexa/blob/main/docs/plugins.md";

/// The two lists of the page.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Installed,
    Catalog,
}

pub struct PluginsView {
    host: Entity<PluginHost>,
    /// Catalog plugins this page is downloading, to install when they
    /// arrive; another window's page leaves them alone.
    waiting: BTreeSet<String>,
    tab: Tab,
    search: Entity<InputState>,
    /// Only this category of the catalog; `None` shows all.
    category: Option<Category>,
    /// The catalog plugin whose page is open.
    detail: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl PluginsView {
    pub fn new(host: Entity<PluginHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("Search the catalog", "Cari di katalog"))
        });
        let subscriptions = vec![
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.observe(&host, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &host,
                window,
                |this, _, event: &PluginHostEvent, window, cx| {
                    if let PluginHostEvent::PackageReady { id, path } = event
                        && this.waiting.remove(id)
                    {
                        this.install(path.clone(), window, cx);
                        // The package was unpacked to staging, or refused.
                        let _ = std::fs::remove_file(path);
                    }
                },
            ),
        ];
        host.update(cx, |host, cx| host.refresh_catalog_if_stale(cx));
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        let tab = if host.read(cx).installed().is_empty() {
            Tab::Catalog
        } else {
            Tab::Installed
        };
        PluginsView {
            host,
            waiting: BTreeSet::new(),
            tab,
            search,
            category: None,
            detail: None,
            _subscriptions: subscriptions,
        }
    }

    fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            // Only macOS offers both in one dialog; elsewhere asking for
            // folders too would hide the files.
            directories: cfg!(target_os = "macos"),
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

    /// Downloads `id` from the catalog; the install dialog opens when it
    /// arrives.
    fn get_from_catalog(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .host
            .update(cx, |host, cx| host.download_from_catalog(&id, cx))
        {
            Ok(()) => {
                self.waiting.insert(id);
            }
            Err(err) => window.push_notification(Notification::error(format!("{err:#}")), cx),
        }
    }

    fn inspect(&self, id: String, name: String, window: &mut Window, cx: &mut App) {
        let host = self.host.clone();
        let view = cx.new(|cx| InspectorView::new(host, id, cx));
        let title: SharedString = tf!("Inspect {}", "Periksa {}", name).into();
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(hexa_theme::solid_background(cx))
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
        let source = if self.host.read(cx).catalog_vouches(&pending) {
            Source::Catalog
        } else {
            match (&pending.author_key, pending.same_author) {
                (Some(key), true) => Source::SameAuthor(key_fingerprint(key)),
                (Some(key), false) => Source::NewAuthor(key_fingerprint(key)),
                (None, _) => Source::Unknown,
            }
        };
        let m = &pending.manifest;
        let installed = self
            .host
            .read(cx)
            .installed()
            .iter()
            .any(|p| p.manifest.id == m.id);
        let title = if installed {
            tf!("Update {} to {}?", "Perbarui {} ke {}?", m.name, m.version)
        } else {
            tf!("Install {}?", "Pasang {}?", m.name)
        };
        let about = install_about(m);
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
            source,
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
            install_about(m),
            asked.clone(),
            Source::AlreadyHere,
            t("Allow and turn on", "Izinkan dan nyalakan"),
            move |window, cx| turn_on(asked.clone(), window, cx),
            || {},
            window,
            cx,
        );
    }

    fn confirm_remove(&self, id: String, name: String, window: &mut Window, cx: &mut App) {
        let host = self.host.clone();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let (host, id) = (host.clone(), id.clone());
            alert
                .bg(hexa_theme::solid_background(cx))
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
        let listed = host
            .catalog()
            .index()
            .is_some_and(|i| i.entry(&id).is_some());
        let m = &plugin.manifest;
        let byline = byline(m);
        let author = plugin.record.author_key.as_deref().map(key_fingerprint);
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
            (
                Permission::SftpRead,
                Capability::SftpRead,
                t("Reads files on:", "Membaca file di:"),
            ),
            (
                Permission::SftpWrite,
                Capability::SftpWrite,
                t("Changes files on:", "Mengubah file di:"),
            ),
            (
                Permission::Forwards,
                Capability::Forwards,
                t("Switches port forwards on:", "Mengatur port forward di:"),
            ),
            (
                Permission::SessionsControl,
                Capability::SessionsControl,
                t(
                    "Opens and closes sessions on:",
                    "Membuka dan menutup sesi di:",
                ),
            ),
            (
                Permission::TerminalIntercept,
                Capability::TerminalIntercept,
                t("Checks lines typed on:", "Memeriksa baris yang diketik di:"),
            ),
        ] {
            let hosts = host.host_grants(&id, capability);
            if plugin.granted().contains(&permission) && !hosts.is_empty() {
                grants.push((capability, heading, hosts));
            }
        }
        let servers = if m.network_ask {
            host.server_grants(&id)
        } else {
            Vec::new()
        };
        let programs = host.program_grants(&id);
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
        let verified = !dev && host.verified(&id);
        let update = (!dev).then(|| host.update_for(&id)).flatten();
        let updating = host.catalog().is_downloading(&id);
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
                                    })
                                    .when(verified, |this| {
                                        this.child(
                                            div()
                                                .px_1p5()
                                                .rounded(theme.radius)
                                                .bg(theme.success)
                                                .text_color(theme.success_foreground)
                                                .text_xs()
                                                .child(t("Verified", "Terverifikasi")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(byline),
                            )
                            .when_some(author, |this, fp| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(tf!("Author key {}", "Kunci pembuat {}", fp)),
                                )
                            }),
                    )
                    .when_some(update, |this, entry| {
                        let id = id.clone();
                        this.child(
                            Button::new(("plugin-update", ix))
                                .small()
                                .primary()
                                .label(tf!("Update to {}", "Perbarui ke {}", entry.version))
                                .disabled(updating)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.get_from_catalog(id.clone(), window, cx);
                                })),
                        )
                    })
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
            .when(!servers.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap_1()
                        .text_xs()
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(t("Reaches:", "Menghubungi:")),
                        )
                        .children(servers.into_iter().map(|grant| {
                            let id = id.clone();
                            h_flex()
                                .gap_2()
                                .child(div().flex_1().child(grant.origin))
                                .child(
                                    Button::new(ElementId::Name(
                                        format!("plugin-revoke-server-{ix}-{}", grant.id).into(),
                                    ))
                                    .xsmall()
                                    .ghost()
                                    .label(t("Revoke", "Cabut"))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.host.update(cx, |host, cx| {
                                                host.revoke_server(&id, grant.id, cx)
                                            });
                                        },
                                    )),
                                )
                        })),
                )
            })
            .when(!programs.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap_1()
                        .text_xs()
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(t("Runs on this PC:", "Menjalankan di PC ini:")),
                        )
                        .children(programs.into_iter().map(|grant| {
                            let id = id.clone();
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(format!("{} ({})", grant.program, grant.path)),
                                )
                                .child(
                                    Button::new(ElementId::Name(
                                        format!("plugin-revoke-program-{ix}-{}", grant.id).into(),
                                    ))
                                    .xsmall()
                                    .ghost()
                                    .label(t("Revoke", "Cabut"))
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            let result = this.host.update(cx, |host, _| {
                                                host.revoke_program(&id, &grant)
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
                        })),
                )
            })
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
                    .when(listed, |this| {
                        this.child(
                            Button::new(("plugin-details", ix))
                                .small()
                                .ghost()
                                .label(t("Details", "Rincian"))
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| this.open_detail(id.clone(), cx)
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

impl PluginsView {
    /// The buttons at the top: which list, and other ways to get a plugin.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let host = self.host.read(cx);
        let plugins_dir = host.plugins_dir();
        let count = host.installed().len();
        let tab = |id: &'static str, label: String, tab: Tab, cx: &mut Context<Self>| {
            Button::new(id)
                .small()
                .ghost()
                .selected(self.tab == tab && self.detail.is_none())
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    this.detail = None;
                    cx.notify();
                }))
        };
        ui::toolbar(cx)
            .child(tab(
                "plugins-installed",
                tf!("Installed ({})", "Terpasang ({})", count),
                Tab::Installed,
                cx,
            ))
            .child(tab(
                "plugins-catalog",
                t("Catalog", "Katalog").to_string(),
                Tab::Catalog,
                cx,
            ))
            .child(div().flex_1())
            .child(
                Button::new("plugin-install")
                    .small()
                    .ghost()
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
            )
            .into_any_element()
    }

    /// The switches above the installed plugins.
    fn render_switches(&self, cx: &mut Context<Self>) -> AnyElement {
        let host = self.host.read(cx);
        let (allowed, customized) = host.customizing();
        let updates = t(
            "Update plugins from the catalog automatically, when Hexa starts",
            "Perbarui plugin dari katalog otomatis, saat Hexa dibuka",
        );
        let look = t(
            "Let plugins change Hexa's look and pages",
            "Izinkan plugin mengubah tampilan dan halaman Hexa",
        );
        v_flex()
            .gap_2()
            .text_sm()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Switch::new("plugin-auto-update")
                            .checked(host.auto_update())
                            .accessibility_label(updates)
                            .on_click(cx.listener(|this, on: &bool, window, cx| {
                                let on = *on;
                                let saved = this
                                    .host
                                    .update(cx, |host, cx| host.set_auto_update(on, cx));
                                if let Err(err) = saved {
                                    window.push_notification(
                                        Notification::error(format!("{err:#}")),
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(updates),
            )
            .when(customized, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Switch::new("plugin-customizing")
                                .checked(allowed)
                                .accessibility_label(look)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    let on = *on;
                                    this.host
                                        .update(cx, |host, cx| host.set_customizing(on, cx));
                                })),
                        )
                        .child(look),
                )
            })
            .into_any_element()
    }

    fn render_installed(&self, cx: &mut Context<Self>) -> AnyElement {
        let plugins: Vec<Installed> = self.host.read(cx).installed().to_vec();
        if plugins.is_empty() {
            return v_flex()
                .gap_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t(
                    "No plugins yet. Install one from the catalog, or from a .hexa-plugin file.",
                    "Belum ada plugin. Pasang dari katalog, atau dari file .hexa-plugin.",
                ))
                .child(
                    h_flex().child(
                        Button::new("plugin-guide")
                            .small()
                            .ghost()
                            .label(t("How to make a plugin", "Cara membuat plugin"))
                            .on_click(|_, _, cx| cx.open_url(AUTHORING_GUIDE)),
                    ),
                )
                .into_any_element();
        }
        let rows: Vec<AnyElement> = plugins
            .iter()
            .enumerate()
            .map(|(ix, p)| self.render_plugin(ix, p, cx))
            .collect();
        v_flex().gap_3().children(rows).into_any_element()
    }
}

impl Render for PluginsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toolbar = self.render_toolbar(cx);
        let open = self
            .detail
            .as_ref()
            .and_then(|id| self.host.read(cx).catalog().index()?.entry(id).cloned());
        let problems: Vec<(PathBuf, String)> = self.host.read(cx).problems().to_vec();
        let danger = cx.theme().danger;
        let body = match (open, self.tab) {
            // Its own id, so it doesn't open scrolled down like the list.
            (Some(entry), _) => {
                ui::page_body(ElementId::Name(format!("plugin-page-{}", entry.id).into()))
                    .child(self.render_detail(&entry, cx))
            }
            (None, Tab::Catalog) => {
                ui::page_body("plugins-catalog-page").child(self.render_catalog(cx))
            }
            (None, Tab::Installed) => ui::page_body("plugins-page")
                .child(self.render_switches(cx))
                .child(self.render_installed(cx))
                .when(!problems.is_empty(), |this| {
                    this.child(ui::section(
                        t("Could not load", "Gagal dimuat"),
                        v_flex()
                            .gap_2()
                            .text_xs()
                            .children(problems.into_iter().map(|(dir, reason)| {
                                div()
                                    .text_color(danger)
                                    .child(format!("{}: {reason}", dir.display()))
                            })),
                    ))
                }),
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

/// Where a package in the permission dialog comes from, as far as Hexa can
/// tell.
enum Source {
    /// The catalog's signed index lists this build.
    Catalog,
    /// Signed by the key of the installed version (its fingerprint).
    SameAuthor(String),
    /// Signed by an author key Hexa hasn't seen for this plugin.
    NewAuthor(String),
    /// Unsigned and not in the catalog.
    Unknown,
    /// Turning on a plugin already installed.
    AlreadyHere,
}

/// The byline, the servers and programs the plugin names, and what
/// `network-ask` means when the plugin has it.
fn install_about(m: &Manifest) -> String {
    let mut lines = vec![byline(m)];
    lines.extend(reach_lines(&m.network, &m.programs));
    if m.network_ask {
        lines.push(
            t(
                "It can also ask to reach servers you name, such as one on your network. Hexa asks for each server and shows its certificate, then only connects while the server keeps that certificate. It says so when a connection has no encryption.",
                "Plugin ini juga bisa minta menghubungi server yang kamu sebut, misalnya di jaringanmu. Hexa bertanya untuk tiap server dan menampilkan sertifikatnya, lalu hanya terhubung selama server memakai sertifikat itu. Hexa memberi tahu bila sebuah koneksi tidak terenkripsi.",
            )
            .to_string(),
        );
    }
    lines.join("\n")
}

/// The servers and programs a plugin may use, one line each, if any.
fn reach_lines(network: &[String], programs: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    if !network.is_empty() {
        lines.push(tf!("Reaches: {}", "Menghubungi: {}", network.join(", ")));
    }
    if !programs.is_empty() {
        lines.push(tf!(
            "Runs on this PC: {}",
            "Menjalankan di PC ini: {}",
            programs.join(", ")
        ));
    }
    lines
}

/// The permission dialog: what the plugin asks for, whether the catalog
/// vouches for it (`None` when turning on a plugin already here), and
/// Allow / Cancel.
#[allow(
    clippy::too_many_arguments,
    reason = "one call site per caller, all named"
)]
fn ask_permissions(
    title: String,
    about: String,
    asked: BTreeSet<Permission>,
    source: Source,
    ok_text: &'static str,
    on_allow: impl Fn(&mut Window, &mut App) + 'static,
    on_close: impl Fn() + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let permissions: Vec<(&'static str, Option<&'static str>)> =
        asked.iter().map(|p| (p.describe(), p.warning())).collect();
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
                    "There are no new permissions to allow.",
                    "Tidak ada izin baru yang perlu disetujui.",
                ))
            })
            .when(!permissions.is_empty(), |this| {
                this.child(t("It asks to:", "Plugin ini meminta izin untuk:"))
                    .children(permissions.iter().map(|(p, warning)| match warning {
                        None => div().child(format!("• {p}")),
                        Some(warning) => div()
                            .text_color(theme.danger)
                            .child(format!("• {p}: {warning}")),
                    }))
            })
            .map(|this| match &source {
                Source::Catalog => this.child(div().text_color(theme.success).child(t(
                    "This is the build the Hexa plugins catalog lists, checked against its signature.",
                    "Ini build yang terdaftar di katalog plugin Hexa, sudah dicek dengan tanda tangannya.",
                ))),
                Source::SameAuthor(fp) => this.child(div().text_color(theme.success).child(tf!(
                    "Signed with the same author key as the installed version ({}).",
                    "Ditandatangani dengan kunci pembuat yang sama dengan versi terpasang ({}).",
                    fp
                ))),
                Source::NewAuthor(fp) => this.child(div().text_color(theme.warning).child(tf!(
                    "Signed with the author key {}. Hexa can't tell who holds it, but from now on it only takes updates signed with this key. Only install plugins you trust.",
                    "Ditandatangani dengan kunci pembuat {}. Hexa tidak bisa memastikan pemiliknya, tapi mulai sekarang hanya menerima pembaruan yang ditandatangani kunci ini. Pasang hanya plugin yang kamu percaya.",
                    fp
                ))),
                Source::Unknown => this.child(div().text_color(theme.warning).child(t(
                    "This file isn't from the Hexa plugins catalog, so Hexa can't check who made it. Only install plugins you trust.",
                    "File ini bukan dari katalog plugin Hexa, jadi Hexa tidak bisa memastikan pembuatnya. Pasang hanya plugin yang kamu percaya.",
                ))),
                Source::AlreadyHere => this.child(div().text_color(theme.muted_foreground).child(t(
                    "Only allow what you trust this plugin with.",
                    "Izinkan hanya yang kamu percayakan pada plugin ini.",
                ))),
            });
    alert
        .bg(hexa_theme::solid_background(cx))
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
