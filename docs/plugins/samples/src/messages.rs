use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::messages::{self, Message};

struct MyPlugin;

fn tell_everyone() -> Result<(), String> {
    messages::publish("deploy.done", b"web-1")
}

impl Plugin for MyPlugin {
    fn on_message(message: Message) {
        // Hexa fills in the sender, so it can be trusted.
        if message.sender == "com.example.deploy" && message.topic == "ping" {
            let _ = messages::send(&message.sender, "pong", b"");
        }
    }
}
