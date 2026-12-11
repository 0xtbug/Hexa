//! Test fixture: `init` never returns.

use hexa_plugin_sdk::{Plugin, export_plugin};

struct Spin;

impl Plugin for Spin {
    fn init() -> Result<(), String> {
        let mut n: u64 = 0;
        loop {
            n = std::hint::black_box(n.wrapping_add(1));
        }
    }
}

export_plugin!(Spin);
