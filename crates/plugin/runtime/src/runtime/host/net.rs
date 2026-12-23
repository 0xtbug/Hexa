//! `http`, `sockets` and `messages`.

use crate::runtime::bindings::hexa::plugin::{http, messages, sockets};
use crate::runtime::{Effect, Fetch, MESSAGE_MAX, SocketData, State};
use crate::{Permission, SOCKET_DATA_MAX, SOCKETS_MAX, allowed_socket, short};

impl sockets::Host for State {
    fn connect(&mut self, url: String) -> Result<u32, String> {
        self.traced("sockets.connect", short(&url), |this| {
            this.allowed(Permission::Network)?;
            let target = allowed_socket(&url, &this.ctx.network)?;
            if this.sockets.len() >= SOCKETS_MAX {
                return Err(format!("at most {SOCKETS_MAX} sockets at a time"));
            }
            let socket = this.next_request();
            this.sockets.insert(socket);
            this.effects.push(Effect::SocketConnect { socket, target });
            Ok(socket)
        })
    }

    fn send(&mut self, socket: u32, data: sockets::Data) -> Result<(), String> {
        let data = match data {
            sockets::Data::Text(text) => SocketData::Text(text),
            sockets::Data::Binary(bytes) => SocketData::Binary(bytes),
        };
        let detail = format!("socket {socket} ({} bytes)", data.len());
        self.traced("sockets.send", detail, |this| {
            this.allowed(Permission::Network)?;
            if !this.sockets.contains(&socket) {
                return Err("the socket isn't open".into());
            }
            if data.len() > SOCKET_DATA_MAX {
                return Err("one send may carry at most 1 MB".into());
            }
            this.effects.push(Effect::SocketSend { socket, data });
            Ok(())
        })
    }

    fn close(&mut self, socket: u32) {
        self.note("sockets.close", format!("socket {socket}"));
        if self.sockets.remove(&socket) {
            self.effects.push(Effect::SocketClose { socket });
        }
    }
}

impl State {
    pub(super) fn message(
        &mut self,
        name: &str,
        to: Option<String>,
        topic: String,
        data: Vec<u8>,
    ) -> Result<(), String> {
        let detail = format!(
            "{}: {} ({} bytes)",
            to.as_deref().unwrap_or("everyone"),
            short(&topic),
            data.len()
        );
        self.traced(name, detail, |this| {
            this.allowed(Permission::Messages)?;
            if !(1..=64).contains(&topic.chars().count()) {
                return Err("topics are 1 to 64 characters".into());
            }
            if data.len() > MESSAGE_MAX {
                return Err("a message may hold at most 64 KB".into());
            }
            this.effects.push(Effect::Message { to, topic, data });
            Ok(())
        })
    }
}

impl messages::Host for State {
    fn send(&mut self, plugin: String, topic: String, data: Vec<u8>) -> Result<(), String> {
        self.message("messages.send", Some(plugin), topic, data)
    }

    fn publish(&mut self, topic: String, data: Vec<u8>) -> Result<(), String> {
        self.message("messages.publish", None, topic, data)
    }
}

impl http::Host for State {
    fn fetch(&mut self, request: http::Request) -> Result<u32, String> {
        let detail = format!("{} {}", short(&request.method), short(&request.url));
        self.traced("http.fetch", detail, |this| {
            this.allowed(Permission::Network)?;
            let method = request.method.to_ascii_uppercase();
            if !crate::HTTP_METHODS.contains(&method.as_str()) {
                return Err(format!("method {method} is not allowed"));
            }
            let target = crate::allowed_url(&request.url, &this.ctx.network)?;
            if request.body.len() > crate::HTTP_BODY_MAX {
                return Err("a request body may be at most 1 MB".into());
            }
            if request
                .headers
                .iter()
                .any(|(k, v)| k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']))
            {
                return Err("a header name or value has a line break or colon".into());
            }
            let id = this.next_request();
            this.effects.push(Effect::Fetch {
                request: id,
                fetch: Fetch {
                    method,
                    url: request.url,
                    headers: request.headers,
                    body: request.body,
                    origin: (!target.listed).then(|| target.origin()),
                    pin: None,
                },
            });
            Ok(id)
        })
    }
}
