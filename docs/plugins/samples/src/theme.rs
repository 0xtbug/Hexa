use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::theme::Colors;
use hexa_plugin_sdk::ui::{Color, PanelBuilder};

struct MyPlugin;

impl Plugin for MyPlugin {
    // `Color::Accent` and the others follow the theme by themselves. This
    // is for a color you work out.
    fn on_theme_changed(colors: Colors) {
        let mark = if colors.dark { 0xffd166 } else { 0x8a5a00 };
        let _ = PanelBuilder::new("My plugin")
            .colored("Marked", Color::Rgb(mark))
            .show();
    }
}
