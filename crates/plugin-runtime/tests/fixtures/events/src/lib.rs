//! A 0.2 test plugin. Every event is echoed as an info notification
//! (`{event:?}`); some clicks call a host API and notify its result, so
//! tests can drive each API through `on-event`.

wit_bindgen::generate!({
    path: "../../../wit/v0.2",
    world: "plugin",
});

use hexa::plugin::types::Level;
use hexa::plugin::{host, local, remote, sessions, timers, ui};

struct Fixture;

fn say(text: String) {
    host::notify(Level::Info, &text);
}

impl Guest for Fixture {
    fn init() -> Result<(), String> {
        timers::set_interval(250);
        Ok(())
    }

    fn run_command(_id: String) -> Result<(), String> {
        Ok(())
    }

    fn tick(_state: WorldState) {}

    fn on_event(event: Event) {
        say(format!("{event:?}"));
        let Event::Click(id) = event else {
            return;
        };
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
            other => {
                // "exec:<session>:<command>"
                if let Some(rest) = other.strip_prefix("exec:")
                    && let Some((session, command)) = rest.split_once(':')
                {
                    let session = session.parse().unwrap_or(0);
                    say(format!("exec {:?}", remote::exec(session, command, 5000)));
                }
            }
        }
    }
}

export!(Fixture);
