//! The dialogs plugins need: their own questions, and Hexa's before a plugin
//! may do something.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_plugin_host::{Approval, Capability, GrantKey, PluginHost, SessionKind};
use hexa_store::ForwardRule;

/// Answers once: by a button, or as "no" when the dialog closes otherwise.
#[derive(Clone, Default)]
pub(in crate::workspace) struct Once(Rc<Cell<bool>>);

impl Once {
    /// True the first time only.
    pub(in crate::workspace) fn take(&self) -> bool {
        !self.0.replace(true)
    }
}

#[allow(clippy::too_many_arguments, reason = "one dialog's inputs")]
pub(super) fn confirm(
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
pub(super) fn prompt(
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
pub(super) fn approve_host(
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
    // What is said below is about typing and reading, not opening or closing.
    let kind = match capability {
        Capability::SessionsControl => SessionKind::Ssh,
        _ => kind,
    };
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
        SessionKind::Plugin => Some(hexa_i18n::t(
            "This terminal belongs to another plugin.",
            "Terminal ini milik plugin lain.",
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
        Capability::TerminalIntercept => (
            hexa_i18n::tf!(
                "Let {plugin} check what you type on {server}?",
                "Izinkan {plugin} memeriksa yang Anda ketik di {server}?"
            )
            .into(),
            hexa_i18n::t(
                "It sees every line you type there and can change it, hold it back or suggest the rest before it is sent. Passwords the server hides aren't shown to it.",
                "Plugin melihat setiap baris yang Anda ketik di sana dan bisa mengubah, menahan, atau melengkapinya sebelum dikirim. Password yang disembunyikan server tidak terlihat olehnya.",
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
        Capability::SessionsControl => (
            hexa_i18n::tf!(
                "Let {plugin} open and close sessions on {server}?",
                "Izinkan {plugin} membuka dan menutup sesi di {server}?"
            )
            .into(),
            hexa_i18n::t(
                "Opening one logs in with the host's saved login. Closing one ends whatever runs in it.",
                "Membuka sesi berarti login dengan login tersimpan host itu. Menutup sesi menghentikan apa pun yang berjalan di dalamnya.",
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
    let lines = std::iter::once(warning).chain(place);
    // A quick connection has no saved host to remember.
    let can_save = matches!(key, GrantKey::Host(_));
    ask_approval(
        title,
        lines.map(SharedString::from).collect(),
        can_save,
        answer,
        window,
        cx,
    );
}

/// Gets the answer to an approval dialog.
pub(super) type OnAnswer = Rc<dyn Fn(Approval, &mut App)>;

/// The dialog with Deny, Allow this time and, when it can be remembered,
/// Allow always. Closing it denies.
pub(super) fn ask_approval(
    title: SharedString,
    warnings: Vec<SharedString>,
    can_save: bool,
    answer: OnAnswer,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let danger = cx.theme().danger;
        let button = |id: &'static str, label: &'static str, approval: Approval| {
            let answer = answer.clone();
            Button::new(id).label(label).on_click(move |_, window, cx| {
                answer(approval, cx);
                window.close_dialog(cx);
            })
        };
        let close = answer.clone();
        dialog
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .children(
                warnings
                    .iter()
                    .map(|line| div().text_sm().text_color(danger).child(line.clone())),
            )
            .on_close(move |_, _, cx| close(Approval::Deny, cx))
            .footer(
                DialogFooter::new()
                    .child(button(
                        "plugin-exec-deny",
                        hexa_i18n::t("Deny", "Tolak"),
                        Approval::Deny,
                    ))
                    .child(button(
                        "plugin-exec-once",
                        hexa_i18n::t("Allow this time", "Izinkan kali ini"),
                        Approval::Once,
                    ))
                    .when(can_save, |footer| {
                        let always = hexa_i18n::t("Allow always", "Selalu izinkan");
                        footer
                            .child(button("plugin-exec-always", always, Approval::Always).primary())
                    }),
            )
    });
}

/// Asks whether a plugin may run a program on this PC.
pub(super) fn approve_program(
    host: WeakEntity<PluginHost>,
    plugin_id: String,
    plugin_name: &str,
    program: String,
    path: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let title = hexa_i18n::tf!(
        "Let {} run {} on this PC?",
        "Izinkan {} menjalankan {} di PC ini?",
        plugin_name,
        program
    );
    let warnings = vec![
        hexa_i18n::t(
            "It runs outside the plugin's sandbox, with your rights: with the options it chooses, it can read, change and delete your files. Allow this only for a plugin you trust. Every start is written to the plugin's log.",
            "Program berjalan di luar sandbox plugin, dengan hak akses Anda: dengan opsi yang dipilih plugin, program ini bisa membaca, mengubah, dan menghapus file Anda. Izinkan hanya untuk plugin yang Anda percaya. Setiap kali dijalankan dicatat di log plugin.",
        )
        .into(),
        path.to_string().into(),
    ];
    let once = Once::default();
    let answer = Rc::new(move |approval: Approval, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, cx| {
                host.answer_program(&plugin_id, &program, approval, cx)
            });
        }
    });
    ask_approval(title.into(), warnings, true, answer, window, cx);
}

/// Shows a rule a plugin suggests, and saves it only on Allow.
#[allow(clippy::too_many_arguments, reason = "one dialog's inputs")]
pub(super) fn confirm_forward(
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
pub(super) fn approve_server(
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
    let plain = fingerprint.is_empty();
    let text: SharedString = if plain {
        hexa_i18n::t(
            "This connection is not encrypted: anyone on the network in between can read and change what the plugin sends and gets, and Hexa can't tell whether it is the right server. Allow it only on a network you trust. Remove it on the Plugins page to stop.",
            "Koneksi ini tidak terenkripsi: siapa pun di jaringan antaranya bisa membaca dan mengubah data yang dikirim dan diterima plugin, dan Hexa tidak bisa memastikan servernya benar. Izinkan hanya di jaringan yang Anda percaya. Hapus di halaman Plugins untuk menghentikannya.",
        )
        .into()
    } else {
        hexa_i18n::tf!(
        "Hexa hasn't seen this server before. Its certificate fingerprint (SHA-256) is:\n{}\nCompare it with the one the server shows (on Proxmox: the node's System → Certificates). If you allow it, Hexa only connects while the server keeps this certificate. Remove it on the Plugins page to stop.",
        "Hexa belum pernah melihat server ini. Sidik jari sertifikatnya (SHA-256):\n{}\nBandingkan dengan yang ditampilkan server (di Proxmox: System → Certificates pada node). Bila diizinkan, Hexa hanya terhubung selama server memakai sertifikat ini. Hapus di halaman Plugins untuk menghentikannya.",
        fingerprint
    )
        .into()
    };
    let once = Once::default();
    let answer = Rc::new(move |allow: bool, cx: &mut App| {
        if once.take() {
            let _ = host.update(cx, |host, _| host.answer_server(&plugin_id, &origin, allow));
        }
    });
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
        let text = div()
            .when(plain, |d| d.text_color(cx.theme().danger))
            .child(text.clone());
        alert
            .bg(hexa_theme::solid_background(cx))
            .title(title.clone())
            .description(text)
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
pub(super) fn pick_open(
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
pub(super) fn pick_save(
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
pub(super) fn dirs_home() -> std::path::PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
}
