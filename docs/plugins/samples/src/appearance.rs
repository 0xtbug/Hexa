use hexa_plugin_sdk::appearance::{self, Look, UiColors};

fn restyle() -> Result<(), String> {
    // What is left out stays as the user has it.
    let dark = UiColors {
        background: Some(0x101418),
        text: Some(0xe6edf3),
        accent: Some(0x4fd1a5),
        accent_text: Some(0x06281d),
        muted_text: None,
        sidebar: None,
        title_bar: None,
        surface: None,
        menu: None,
        border: None,
    };
    appearance::set_look(&Look {
        dark: Some(dark),
        light: None,
        font: None,
        font_size: None,
        radius: Some(10.0),
        terminal_font: None,
        terminal_font_size: None,
        terminal_scheme: None,
    })?;
    appearance::set_icons(&[("server".into(), "assets/server.svg".into())])
}
