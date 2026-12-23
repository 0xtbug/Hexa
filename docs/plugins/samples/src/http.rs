use hexa_plugin_sdk::http::{self, Request, Response};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// "api.github.com" is in `network` in plugin.toml.
fn latest_release() -> Result<(), String> {
    http::fetch(&Request {
        method: "GET".into(),
        url: "https://api.github.com/repos/0xtbug/Hexa/releases/latest".into(),
        headers: vec![("user-agent".into(), "my-hexa-plugin".into())],
        body: Vec::new(),
    })
    .map(drop)
}

impl Plugin for MyPlugin {
    fn on_http_done(_request: u32, result: Result<Response, String>) {
        match result {
            Ok(r) if r.status == 200 => host::log(Level::Info, "got it"),
            Ok(r) => host::log(Level::Warning, &format!("status {}", r.status)),
            Err(why) => host::log(Level::Error, &why),
        }
    }
}
