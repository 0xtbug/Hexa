use hexa_plugin_sdk::forwards::{self, Kind, NewRule, Rule, State};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// The user confirms the rule before it is saved.
fn forward_database(host: u64) -> Result<(), String> {
    forwards::create(&NewRule {
        host_id: host,
        label: "Database".into(),
        kind: Kind::Local,
        bind_address: "127.0.0.1".into(),
        bind_port: 5432,
        target_host: "localhost".into(),
        target_port: 5432,
    })
    .map(drop)
}

impl Plugin for MyPlugin {
    fn on_forward_created(_request: u32, result: Result<u64, String>) {
        if let Ok(rule) = result {
            // Needs an open session to that host.
            let _ = forwards::start(rule);
        }
    }

    fn on_forwards_listed(_request: u32, result: Result<Vec<Rule>, String>) {
        let rules = result.unwrap_or_default();
        let on = rules
            .iter()
            .filter(|r| matches!(r.state, State::Listening(_)));
        host::log(Level::Info, &format!("{} rules are on", on.count()));
    }
}
