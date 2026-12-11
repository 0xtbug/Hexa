//! A 0.2 test plugin whose click handler never returns, to prove the event
//! budget stops it.

use hexa_plugin_sdk::{Plugin, export_plugin};

struct Spin;

impl Plugin for Spin {
    fn on_click(_id: String) {
        let mut n = 0u64;
        loop {
            n = std::hint::black_box(n.wrapping_add(1));
        }
    }
}

export_plugin!(Spin);
