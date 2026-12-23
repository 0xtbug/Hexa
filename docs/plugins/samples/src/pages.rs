use hexa_plugin_sdk::pages::{self, NewPage, Page, PageChange};
use hexa_plugin_sdk::ui::PanelBuilder;

fn change_pages() -> Result<(), String> {
    // A page shows one of the plugin's tabs, so set the tab first.
    PanelBuilder::new("Dashboard")
        .id("dashboard")
        .text("Hello")
        .show_as_tab()?;
    let logs = PageChange {
        page: Page::Logs,
        hidden: true,
        title: None,
        icon: None,
        replaced_by: None,
    };
    let dashboard = NewPage {
        tab: "dashboard".into(),
        title: "Dashboard".into(),
        icon: "layout-dashboard".into(),
    };
    pages::customize(&[logs], &[dashboard])
}
