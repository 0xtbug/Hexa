//! Test fixture: `init` tries to hold 200 MB.

use hexa_plugin_sdk::{Plugin, export_plugin};

struct Hog;

impl Plugin for Hog {
    fn init() -> Result<(), String> {
        let mut held = Vec::new();
        for _ in 0..200 {
            held.push(vec![1u8; 1 << 20]);
        }
        std::hint::black_box(&held);
        Ok(())
    }
}

export_plugin!(Hog);
