//! A plugin's backdrop request reaches the app, through a real host.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::themed_rig;
use gpui_kit::TestAppContext;
use hexa_plugin_host::{Backdrop, PluginHostEvent};

#[gpui_kit::test]
fn backdrop_reaches_the_app(cx: &mut TestAppContext) {
    let rig = themed_rig(cx, true);
    rig.click(cx, "backdrop:mica:0.7");
    let event = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::SetBackdrop { .. }));
    let PluginHostEvent::SetBackdrop {
        plugin_name,
        backdrop,
        opacity,
    } = event
    else {
        unreachable!()
    };
    assert_eq!(plugin_name, "Events");
    assert_eq!(backdrop, Backdrop::Mica);
    assert_eq!(opacity, 0.7);
}
