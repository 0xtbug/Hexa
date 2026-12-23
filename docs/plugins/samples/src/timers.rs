use hexa_plugin_sdk::{Plugin, timers};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        timers::set_interval(30_000);
        Ok(())
    }

    // `id` is what set_interval or set_timeout returned.
    fn on_timer(_id: u32) {
        refresh();
    }
}

fn refresh() {}
