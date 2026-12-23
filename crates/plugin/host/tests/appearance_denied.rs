//! A plugin whose `appearance` permission the user didn't approve adds no
//! color schemes. Its own binary: schemes are global to the process.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{OCEAN, themed_rig};
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn schemes_need_the_appearance_permission(cx: &mut TestAppContext) {
    let _rig = themed_rig(cx, false);
    assert!(hexa_terminal::scheme(OCEAN).is_none());
}
