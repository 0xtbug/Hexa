use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::ui::{self, ButtonStyle, MenuPick, MenuPlace, PanelBuilder, menu_item};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        // Clicking the status item opens the panel "main".
        ui::status(0, "3 jobs", Some("Running jobs"))?;
        ui::set_menu(&[menu_item(MenuPlace::Host, "check", "Check this host")])?;
        PanelBuilder::new("Jobs")
            .stat("Running", "3")
            .bar("Done", "42%", 0.42)
            .row(|r| {
                r.button("refresh", "Refresh").styled_button(
                    "stop",
                    "Stop all",
                    ButtonStyle::Danger,
                    Some("square"),
                )
            })
            .show()
    }

    fn on_click(id: String) {
        if id == "stop" {
            // The answer arrives in on_confirmed, with the id this returns.
            ui::confirm("Stop all jobs?", "They can't be continued.");
        }
    }

    fn on_confirmed(_id: u32, yes: bool) {
        if yes { /* stop them */ }
    }

    fn on_menu_picked(pick: MenuPick) {
        if let Some(_host) = pick.host { /* check it */ }
    }
}
