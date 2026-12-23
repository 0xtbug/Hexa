use hexa_plugin_sdk::sockets::{self, Data};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

fn connect() -> Result<u32, String> {
    // Keep the id: it names the socket in every call and event.
    sockets::connect("wss://events.example.com/feed")
}

impl Plugin for MyPlugin {
    fn on_socket_opened(socket: u32, result: Result<(), String>) {
        match result {
            Ok(()) => drop(sockets::send(socket, &Data::Text("subscribe".into()))),
            Err(why) => host::log(Level::Error, &why),
        }
    }

    fn on_socket_data(_socket: u32, data: Data) {
        if let Data::Text(text) = data {
            host::log(Level::Info, &text);
        }
    }

    fn on_socket_closed(_socket: u32, _reason: Option<String>) {
        // To connect again, wait a while first: timers::set_timeout.
    }
}
