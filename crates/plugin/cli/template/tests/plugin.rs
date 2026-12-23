//! The built plugin in a fake Hexa. Run `cargo hexa build` first.

use hexa_plugin_test::{Harness, wasm_path};

fn plugin() -> Harness {
    Harness::load(wasm_path!()).expect("build the plugin first: cargo hexa build")
}

#[test]
fn shows_its_status_item() {
    let h = plugin();
    assert_eq!(h.status_text(0).as_deref(), Some("My Plugin"));
}

#[test]
fn button_says_hello() {
    let mut h = plugin();
    h.click("greet");
    h.click("greet");
    let said: Vec<String> = h.notifications().into_iter().map(|(_, text)| text).collect();
    assert_eq!(said, ["Hello!", "Hello again (2 times)"]);
}
