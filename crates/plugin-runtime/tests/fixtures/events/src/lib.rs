//! A test plugin. Every event is echoed as an info notification
//! (`{event:?}`); some clicks call a host API and notify its result, so
//! tests can drive each API through `on-event`.

use hexa_plugin_sdk::{
    Event, Level, Plugin, appearance, export_plugin, host, hosts, local, remote, sessions, terminal, timers,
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
                    opens_panel: true,
                };
                say(format!("status {:?}", ui::set_status(0, Some(&item))));
            }
            "slot3" => say(format!("slot3 {:?}", ui::set_status(3, None))),
            "panel" => {
                let widgets = vec![ui::Widget::Stat(("cpu".into(), "1%".into()))];
                say(format!("panel {:?}", ui::set_panel("Test", &widgets)));
            }
            "confirm" => say(format!("confirm {}", ui::confirm("Sure?", "Really?"))),
            "sync" => {
                let entries = vec![
                    entry("a", "alpha", "10.0.0.1"),
                    entry("b", &"x".repeat(300), "10.0.0.2"),
                ];
                say(format!("sync {:?}", hosts::sync("Lab", Some(5), &entries)));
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
