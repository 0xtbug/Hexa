//! A test plugin. Every event is echoed as an info notification
//! (`{event:?}`); some clicks call a host API and notify its result, so
//! tests can drive each API through `on-event`.

use hexa_plugin_sdk::{
    Event, Level, Plugin, appearance, export_plugin, files, host, http, secrets, hosts, local, remote, sessions, terminal, timers,
    ui,
};

fn entry(key: &str, label: &str, address: &str) -> hosts::Entry {
    hosts::Entry {
        key: key.into(),
        label: label.into(),
        address: address.into(),
        port: 22,
        username: None,
        tags: vec!["lab".into()],
    }
}

struct Fixture;

fn say(text: String) {
    host::notify(Level::Info, &text);
}

impl Plugin for Fixture {
    fn init() -> Result<(), String> {
        timers::set_interval(250);
        Ok(())
    }

    fn run_command(_id: String) -> Result<(), String> {
        Ok(())
    }

    fn on_any_event(event: &Event) {
        say(format!("{event:?}"));
    }

    fn on_click(id: String) {
        match id.as_str() {
            "local" => say(format!("local {:?}", local::stats())),
            "sessions" => say(format!("sessions {:?}", sessions::active())),
            "status" => {
                let item = ui::StatusItem {
                    text: "hello".into(),
                    tooltip: None,
                    opens_panel: Some("main".into()),
                };
                say(format!("status {:?}", ui::set_status(0, Some(&item))));
            }
            "slot3" => say(format!("slot3 {:?}", ui::set_status(3, None))),
            "panel" => {
                let widgets = vec![ui::Widget::Stat(("cpu".into(), "1%".into()))];
                say(format!("panel {:?}", ui::set_panel("main", "Test", &widgets)));
            }
            id if id.starts_with("panel-id:") => {
                let panel = &id["panel-id:".len()..];
                say(format!("panel-id {:?}", ui::set_panel(panel, panel, &[])));
            }
            id if id.starts_with("panel-clear:") => {
                ui::clear_panel(&id["panel-clear:".len()..]);
                say("panel-clear".into());
            }
            id if id.starts_with("rows:") => {
                let n: usize = id["rows:".len()..].parse().unwrap_or(0);
                let rows = (0..n)
                    .map(|i| ui::Row {
                        id: format!("row-{i}"),
                        title: format!("Row {i}"),
                        detail: (i == 0).then(|| "first".to_string()),
                        trailing: Some(format!("{i} GB")),
                    })
                    .collect();
                let widgets = vec![ui::Widget::Rows(rows)];
                say(format!("rows {:?}", ui::set_panel("main", "Rows", &widgets)));
            }
            id if id.starts_with("image:") => {
                let mut parts = id["image:".len()..].rsplitn(3, ':');
                let height = parts.next().and_then(|h| h.parse().ok()).unwrap_or(0);
                let width = parts.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                let path = parts.next().unwrap_or("").to_string();
                let widgets = vec![ui::Widget::Image(ui::Image {
                    path,
                    width,
                    height,
                })];
                say(format!("image {:?}", ui::set_panel("main", "Image", &widgets)));
            }
            "confirm" => say(format!("confirm {}", ui::confirm("Sure?", "Really?"))),
            "sync" => {
                let entries = vec![
                    entry("a", "alpha", "10.0.0.1"),
                    entry("b", &"x".repeat(300), "10.0.0.2"),
                ];
                say(format!("sync {:?}", hosts::sync("Lab", Some(5), &entries)));
            }
            "hosts-list" => say(format!("hosts-list {:?}", hosts::list())),
            "pick-open" => say(format!("pick-open {:?}", files::pick_open("Pick one"))),
            "pick-save" => say(format!("pick-save {:?}", files::pick_save("out.txt", b"hello"))),
            "big-input" => {
                let text = "x".repeat(64 * 1024 + 1);
                say(format!("input {:?}", terminal::send_input(5, &text)));
            }
            "sync-blank-key" => {
                let entries = vec![entry(" ", "blank", "10.0.0.3")];
                say(format!("sync {:?}", hosts::sync("Lab", None, &entries)));
            }
            other => {
                let number = |prefix: &str| other.strip_prefix(prefix).and_then(|n| n.parse().ok());
                if let Some(session) = number("watch:") {
                    say(format!("watch {:?}", terminal::watch(session)));
                } else if let Some(session) = number("unwatch:") {
                    terminal::unwatch(session);
                } else if let Some(session) = number("password:") {
                    say(format!("password {:?}", terminal::send_password(session)));
                } else if let Some(n) = number("sync-many:") {
                    let entries: Vec<_> = (0..n)
                        .map(|i| entry(&i.to_string(), "h", "10.0.0.9"))
                        .collect();
                    say(format!("sync {:?}", hosts::sync("Lab", None, &entries)));
                }
                // "backdrop:<kind>:<opacity>"
                else if let Some(rest) = other.strip_prefix("backdrop:")
                    && let Some((kind, opacity)) = rest.split_once(':')
                {
                    use appearance::Backdrop;
                    let kind = match kind {
                        "opaque" => Backdrop::Opaque,
                        "transparent" => Backdrop::Transparent,
                        "blurred" => Backdrop::Blurred,
                        "mica" => Backdrop::Mica,
                        _ => Backdrop::MicaAlt,
                    };
                    let opacity = opacity.parse().unwrap_or(f32::NAN);
                    say(format!("backdrop {:?}", appearance::set_backdrop(kind, opacity)));
                }
                // "input:<session>:<text>"
                else if let Some(rest) = other.strip_prefix("input:")
                    && let Some((session, text)) = rest.split_once(':')
                {
                    let session = session.parse().unwrap_or(0);
                    say(format!("input {:?}", terminal::send_input(session, text)));
                }
                // "fetch:<method>:<url>"
                else if let Some(rest) = other.strip_prefix("fetch:")
                    && let Some((method, url)) = rest.split_once(':')
                {
                    let body = if method == "BIG" {
                        vec![0u8; 1024 * 1024 + 1]
                    } else {
                        b"ping".to_vec()
                    };
                    let request = http::Request {
                        method: if method == "BIG" { "POST".into() } else { method.into() },
                        url: url.into(),
                        headers: vec![("Accept".into(), "application/json".into())],
                        body,
                    };
                    say(format!("fetch {:?}", http::fetch(&request)));
                }
                // "file-write:<path>:<text>", "file-read:<path>", "file-list:<dir>",
                // "file-remove:<path>", "file-big:<path>"
                else if let Some(rest) = other.strip_prefix("file-write:")
                    && let Some((path, text)) = rest.rsplit_once(':')
                {
                    say(format!("file-write {:?}", files::write(path, text.as_bytes())));
                } else if let Some(path) = other.strip_prefix("file-read:") {
                    let read = files::read(path).map(|d| String::from_utf8_lossy(&d).into_owned());
                    say(format!("file-read {read:?}"));
                } else if let Some(dir) = other.strip_prefix("file-list:") {
                    say(format!("file-list {:?}", files::list(dir)));
                } else if let Some(path) = other.strip_prefix("file-remove:") {
                    say(format!("file-remove {:?}", files::remove(path)));
                } else if let Some(path) = other.strip_prefix("file-big:") {
                    let data = vec![0u8; 8 * 1024 * 1024 + 1];
                    say(format!("file-write {:?}", files::write(path, &data)));
                }
                // "secret:<host>:<reason>"
                else if let Some(rest) = other.strip_prefix("secret:")
                    && let Some((host, reason)) = rest.split_once(':')
                {
                    let host = host.parse().unwrap_or(0);
                    say(format!("secret {:?}", secrets::request_password(host, reason)));
                }
                // "exec:<session>:<command>"
                else if let Some(rest) = other.strip_prefix("exec:")
                    && let Some((session, command)) = rest.split_once(':')
                {
                    let session = session.parse().unwrap_or(0);
                    say(format!("exec {:?}", remote::exec(session, command, 5000)));
                }
            }
        }
    }
}

export_plugin!(Fixture);
