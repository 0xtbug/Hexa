//! My Plugin: a status item, and a panel with a button. This file only
//! wires Hexa's events to the logic in `logic.rs`, which plain unit tests
//! cover.

mod logic;

use std::cell::Cell;

use hexa_plugin_sdk::{Level, Plugin, export_plugin, host, ui};

thread_local! {
    static CLICKS: Cell<u32> = const { Cell::new(0) };
}

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        ui::status(0, "My Plugin", Some("Open My Plugin"))?;
        ui::PanelBuilder::new("My Plugin")
            .text("Hexa runs this plugin in a sandbox.")
            .button("greet", "Say hello")
            .show()
    }

    fn on_click(id: String) {
        if id == "greet" {
            let clicks = CLICKS.with(|c| {
                c.set(c.get() + 1);
                c.get()
            });
            host::notify(Level::Success, &logic::greeting(clicks));
        }
    }
}

export_plugin!(MyPlugin);
