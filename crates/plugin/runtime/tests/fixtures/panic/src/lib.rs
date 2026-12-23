//! Test fixture: every command panics.

use hexa_plugin_sdk::{Plugin, export_plugin};

struct Panics;

impl Plugin for Panics {
    fn run_command(id: String) -> Result<(), String> {
        panic!("boom in {id}");
    }
}

export_plugin!(Panics);
