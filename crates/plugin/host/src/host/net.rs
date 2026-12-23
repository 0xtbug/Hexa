//! `http.fetch`, and the servers the user approves for a plugin.

use anyhow::Result;
use gpui_kit::*;
use hexa_plugin_runtime::{
    Fetch, FetchResponse, HTTP_IN_FLIGHT, Level, SocketTarget, append_line, http_done_event,
};
use hexa_store::NetGrant;

use super::event::PluginHostEvent;
use super::{PluginHost, programs};
use crate::cert::Probe;
use crate::http::{Fetcher, Prober};

/// What a request to a server the user denied gets.
pub(super) fn denied(origin: &str) -> String {
    format!("the user denied access to {origin}")
}

/// A call waiting for the user to answer for its server.
pub(super) enum Waiting {
    Fetch(u32, Fetch),
    Socket(u32, SocketTarget),
}

/// A finished `http.fetch`: plugin id, request id, result.
pub(super) type FetchResult = (String, u32, Result<FetchResponse, String>);

/// A plugin, and a server (`host:port`) the user hasn't answered for yet.
pub(super) type ServerKey = (String, String);

pub(super) type ProbeResult = (ServerKey, Result<Probe, String>);

impl PluginHost {
    /// Replaces how `http.fetch` runs, for tests.
    pub fn set_fetcher(&mut self, fetcher: Fetcher) {
        self.fetcher = fetcher;
    }

    pub(super) fn spawn_fetch(&mut self, plugin_id: &str, request: u32, mut fetch: Fetch) {
        let in_flight = self.fetching.entry(plugin_id.to_string()).or_default();
        if *in_flight >= HTTP_IN_FLIGHT {
            self.send_event(
                plugin_id,
                http_done_event(
                    request,
                    Err(format!("at most {HTTP_IN_FLIGHT} requests at a time")),
                ),
            );
            return;
        }
        // Counted from here, waiting for the user included, until it ends.
        *in_flight += 1;
        let Some(origin) = fetch.origin.clone() else {
            return self.run_fetch(plugin_id, request, fetch);
        };
        let key = (plugin_id.to_string(), origin.clone());
        if self.server_denied.contains(&key) {
            return self.fetch_failed(plugin_id, request, &denied(&origin));
        }
        // The grants are sealed: with the vault locked, no server is known.
        if !self.store.can_read_sealed() {
            return self.fetch_failed(plugin_id, request, "the vault is locked");
        }
        if let Some(pin) = self.pin_of(plugin_id, &origin) {
            fetch.pin = Some(pin);
            return self.run_fetch(plugin_id, request, fetch);
        }
        if !self.wait_for_server(&key, Waiting::Fetch(request, fetch)) {
            return;
        }
        let prober = self.prober.clone();
        let done = self.probe_done.0.clone();
        std::thread::spawn(move || {
            let result = prober(&key.1);
            let _ = done.send((key, result));
        });
    }

    /// The key pinned when the user allowed the server.
    pub(super) fn pin_of(&self, plugin_id: &str, origin: &str) -> Option<String> {
        self.server_grants(plugin_id)
            .into_iter()
            .find(|g| g.origin == origin)
            .map(|g| g.pin)
    }

    /// Holds a call until the user answers for its server. True for the
    /// first one, whose caller has the server looked at.
    pub(super) fn wait_for_server(&mut self, key: &ServerKey, call: Waiting) -> bool {
        if let Some(waiting) = self.server_waiting.get_mut(key) {
            waiting.push(call);
            return false;
        }
        self.server_waiting.insert(key.clone(), vec![call]);
        append_line(
            &self.registry.log_path(&key.0),
            &format!("network: asking about {}", key.1),
        );
        true
    }

    /// The plugin closed a socket that still waits for the user.
    pub(super) fn drop_waiting_socket(&mut self, plugin_id: &str, socket: u32) {
        for ((plugin, _), calls) in &mut self.server_waiting {
            if plugin == plugin_id {
                calls.retain(|c| !matches!(c, Waiting::Socket(id, _) if *id == socket));
            }
        }
    }

    /// Runs an allowed request on its own thread.
    pub(super) fn run_fetch(&self, plugin_id: &str, request: u32, fetch: Fetch) {
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("http: {} {}", fetch.method, fetch.url),
        );
        let fetcher = self.fetcher.clone();
        let done = self.fetch_done.0.clone();
        let plugin_id = plugin_id.to_string();
        std::thread::spawn(move || {
            let result = fetcher(&fetch);
            let _ = done.send((plugin_id, request, result));
        });
    }

    /// Ends a counted request that never ran.
    pub(super) fn fetch_failed(&mut self, plugin_id: &str, request: u32, why: &str) {
        if let Some(n) = self.fetching.get_mut(plugin_id) {
            *n = n.saturating_sub(1);
        }
        self.send_event(plugin_id, http_done_event(request, Err(why.to_string())));
    }

    pub(super) fn fail_waiting(&mut self, key: &ServerKey, why: &str) {
        for call in self.server_waiting.remove(key).unwrap_or_default() {
            match call {
                Waiting::Fetch(request, _) => self.fetch_failed(&key.0, request, why),
                Waiting::Socket(socket, _) => self.socket_failed(&key.0, socket, why.to_string()),
            }
        }
    }

    /// The user's answer for a server a plugin asked to reach: allowing
    /// pins its key and runs the waiting requests; denying fails them and
    /// later ones until the plugin restarts.
    pub fn answer_server(&mut self, plugin_id: &str, origin: &str, allow: bool) {
        let key = (plugin_id.to_string(), origin.to_string());
        let Some(probe) = self.server_asking.remove(&key) else {
            return;
        };
        if !allow {
            self.server_denied.insert(key.clone());
            append_line(
                &self.registry.log_path(plugin_id),
                &format!("network: the user denied {origin}"),
            );
            return self.fail_waiting(&key, &denied(origin));
        }
        if let Err(err) = self.store.grant_net(plugin_id, origin, &probe.pin) {
            return self.fail_waiting(&key, &format!("couldn't save the server: {err:#}"));
        }
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("network: the user allowed {origin} ({})", probe.fingerprint),
        );
        for call in self.server_waiting.remove(&key).unwrap_or_default() {
            let pin = Some(probe.pin.clone());
            match call {
                Waiting::Fetch(request, mut fetch) => {
                    fetch.pin = pin;
                    self.run_fetch(plugin_id, request, fetch);
                }
                Waiting::Socket(socket, target) => self.run_socket(plugin_id, socket, target, pin),
            }
        }
    }

    /// Servers the user allowed the plugin to reach, for the Plugins page.
    pub fn server_grants(&self, plugin_id: &str) -> Vec<NetGrant> {
        let mut grants = self.store.net_grants(plugin_id).unwrap_or_default();
        grants.retain(|g| !g.origin.starts_with(programs::GRANT_PREFIX));
        grants
    }

    /// Takes back a server; sockets open to it close at once.
    pub fn revoke_server(&mut self, plugin_id: &str, grant: i64, cx: &mut Context<Self>) {
        let grants = self.server_grants(plugin_id);
        if let Some(grant) = grants.into_iter().find(|g| g.id == grant) {
            self.close_sockets_to(plugin_id, &grant.origin);
        }
        if let Err(err) = self.store.revoke_net(plugin_id, grant) {
            cx.emit(PluginHostEvent::Notify(Level::Error, format!("{err:#}")));
        }
        cx.notify();
    }

    /// Drops what the plugin was waiting for or was refused, when it stops.
    pub(super) fn forget_servers(&mut self, plugin_id: &str) {
        self.server_waiting.retain(|(p, _), _| p != plugin_id);
        self.server_asking.retain(|(p, _), _| p != plugin_id);
        self.server_denied.retain(|(p, _)| p != plugin_id);
        self.servers.forget_plugin(plugin_id);
    }

    /// Replaces how certificates are read; tests use a fake.
    pub fn set_prober(&mut self, prober: Prober) {
        self.prober = prober;
    }
}
