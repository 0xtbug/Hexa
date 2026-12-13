//! A plugin's color schemes, through a real host. One test per binary:
//! schemes are global to the process, and the rig's plugin id is fixed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{ID, OCEAN, themed_rig};
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn schemes_come_with_the_plugin_and_go_with_it(cx: &mut TestAppContext) {
    let rig = themed_rig(cx, true);
    let ocean = hexa_terminal::scheme(OCEAN).expect("the plugin's scheme is listed");
    assert_eq!(ocean.background, 0x002040);

    rig.host
        .update(cx, |host, cx| host.set_enabled(ID, false, cx))
        .unwrap();
    assert!(hexa_terminal::scheme(OCEAN).is_none());

    rig.host
        .update(cx, |host, cx| host.set_enabled(ID, true, cx))
        .unwrap();
    assert!(hexa_terminal::scheme(OCEAN).is_some());

    rig.host.update(cx, |host, cx| host.remove(ID, cx)).unwrap();
    assert!(hexa_terminal::scheme(OCEAN).is_none());
}
