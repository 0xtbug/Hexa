//! A 0.2 test plugin for the harness: every 2 s it reads the active SSH
//! server's `/proc/stat` (or this PC's stats on a local session) and shows a
//! status item and a one-row panel.

use std::cell::RefCell;

use hexa_plugin_sdk::requests::Pending;
use hexa_plugin_sdk::sessions::Kind;
use hexa_plugin_sdk::{
    Level, Plugin, export_plugin, host, local, remote, sessions, timers, ui,
};

thread_local! {
    static ASKED: RefCell<Pending<()>> = RefCell::new(Pending::default());
}

struct MiniMonitor;

fn show(text: &str) {
    let _ = ui::status(0, text, None);
    let _ = ui::PanelBuilder::new("Mini monitor").stat("now", text).show();
}

impl Plugin for MiniMonitor {
    fn init() -> Result<(), String> {
        timers::set_interval(2000);
        Ok(())
    }

    fn on_timer(_id: u32) {
        match sessions::active() {
            Some(session) if session.kind == Kind::Ssh => {
                match remote::exec(session.id, "cat /proc/stat", 5000) {
                    Ok(request) => ASKED.with(|a| a.borrow_mut().insert(request, ())),
                    Err(err) => host::notify(Level::Error, &err),
                }
            }
            _ => match local::stats() {
                Ok(usage) => show(&format!("local {}", usage.cores)),
                Err(err) => host::notify(Level::Error, &err),
            },
        }
    }

    fn on_exec_done(request: u32, result: Result<remote::Output, String>) {
        if ASKED.with(|a| a.borrow_mut().take(request)).is_none() {
            return;
        }
        match result {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout);
                let first = text.lines().next().unwrap_or("");
                show(&format!("cpu {}", first.len()));
            }
            Err(err) => host::notify(Level::Error, &err),
        }
    }
}

export_plugin!(MiniMonitor);
