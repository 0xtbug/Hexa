//! Which servers `http.fetch` and `sockets` may reach: the hosts on the
//! manifest's `network` list, and with `network-ask` ones the user approves.

/// Most bytes a request or response body may carry.
pub const HTTP_BODY_MAX: usize = 1024 * 1024;
/// How long a request may take, in seconds.
pub const HTTP_TIMEOUT_SECS: u32 = 30;
/// Requests one plugin may have in flight.
pub const HTTP_IN_FLIGHT: usize = 4;
/// Methods a plugin may use.
pub const HTTP_METHODS: [&str; 6] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];

/// Where a plugin's `http.fetch` may go, from its manifest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkRules {
    /// Names such as `api.github.com` and `*.example.com` (subdomains
    /// only).
    pub hosts: Vec<String>,
    /// `network-ask`: other servers are allowed once the user approves
    /// each one.
    pub ask: bool,
}

/// Where an allowed URL goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// Lowercase; an IPv6 address keeps its brackets.
    pub host: String,
    pub port: u16,
    /// On the manifest's list; otherwise the user has to approve it.
    pub listed: bool,
}

impl Target {
    /// `host:port`, what the user approves.
    pub fn origin(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// Where the URL goes when it is `https://` and either on the list, or
/// (with `ask`) a host name or IP address the user can approve; otherwise
/// why not.
pub fn allowed_url(url: &str, rules: &NetworkRules) -> Result<Target, String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| format!("only https:// URLs are allowed, not {url:?}"))?;
    target(url, rest, Some(443), rules)
}

/// Checks the part of `url` after its scheme. Without a `default_port` the
/// URL has to name one.
fn target(
    url: &str,
    rest: &str,
    default_port: Option<u16>,
    rules: &NetworkRules,
) -> Result<Target, String> {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        let host = authority.rsplit('@').next().unwrap_or_default();
        return Err(format!(
            "{host} is not allowed: URLs can't carry a user name"
        ));
    }
    let (host, port) = split_authority(authority)?;
    let port = port
        .or(default_port)
        .ok_or_else(|| format!("{url:?} has no port"))?;
    let host = host.to_ascii_lowercase();
    if host.is_empty() {
        return Err(format!("{url:?} has no host"));
    }
    let listed = rules
        .hosts
        .iter()
        .any(|entry| match entry.strip_prefix("*.") {
            Some(domain) => host
                .strip_suffix(domain)
                .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
            None => *entry == host,
        });
    if !listed && !(rules.ask && approvable_host(&host)) {
        return Err(format!("{host} is not on this plugin's network list"));
    }
    Ok(Target { host, port, listed })
}

/// Sockets one plugin may have open or opening.
pub const SOCKETS_MAX: usize = 4;
/// Most bytes one `sockets.send` may carry, and one received message.
pub const SOCKET_DATA_MAX: usize = 1024 * 1024;

/// How a socket talks to its server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketKind {
    WebSocket,
    Stream,
}

/// A checked `sockets.connect`.
#[derive(Clone, Debug, PartialEq)]
pub struct SocketTarget {
    pub url: String,
    pub kind: SocketKind,
    pub tls: bool,
    /// Lowercase; an IPv6 address keeps its brackets.
    pub host: String,
    pub port: u16,
    /// On the manifest's list and encrypted; otherwise the user approves it.
    pub listed: bool,
}

impl SocketTarget {
    /// What the user approves: `host:port` for TLS, the same as for
    /// `http.fetch`, and `tcp://host:port` for a plain connection, so
    /// allowing one never allows the other.
    pub fn origin(&self) -> String {
        if self.tls {
            format!("{}:{}", self.host, self.port)
        } else {
            format!("tcp://{}:{}", self.host, self.port)
        }
    }
}

/// Where `sockets.connect` goes, or why it can't. Anyone on the way can
/// read and change a plain connection, so being on the manifest's list
/// isn't enough for one: it always needs `network-ask`.
pub fn allowed_socket(url: &str, rules: &NetworkRules) -> Result<SocketTarget, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("{url:?} is not a URL"))?;
    let (kind, tls, default_port) = match scheme {
        "wss" => (SocketKind::WebSocket, true, Some(443)),
        "ws" => (SocketKind::WebSocket, false, Some(80)),
        "tls" => (SocketKind::Stream, true, None),
        "tcp" => (SocketKind::Stream, false, None),
        _ => return Err("sockets are wss://, ws://, tls:// or tcp://".into()),
    };
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("the URL has a space or line break".into());
    }
    if kind == SocketKind::Stream && rest.contains(['/', '?', '#']) {
        return Err(format!("{scheme}:// takes only a host and a port"));
    }
    if !tls && !rules.ask {
        return Err(format!(
            "{scheme}:// isn't encrypted and needs network-ask in plugin.toml"
        ));
    }
    let target = target(url, rest, default_port, rules)?;
    Ok(SocketTarget {
        url: url.to_string(),
        kind,
        tls,
        listed: tls && target.listed,
        host: target.host,
        port: target.port,
    })
}

/// `host[:port]` or `[v6][:port]`.
fn split_authority(authority: &str) -> Result<(&str, Option<u16>), String> {
    let bad_port = || format!("{authority:?} has a bad port");
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let end = v6
            .find(']')
            .ok_or_else(|| format!("{authority:?} has no closing ]"))?;
        let after = &v6[end + 1..];
        let port = match after.strip_prefix(':') {
            Some(port) => Some(port),
            None if after.is_empty() => None,
            None => return Err(bad_port()),
        };
        (&authority[..end + 2], port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let port = match port {
        None => None,
        Some(p) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            Some(p.parse().map_err(|_| bad_port())?)
        }
        Some(_) => return Err(bad_port()),
    };
    Ok((host, port))
}

/// A server the user could approve: a host name (one label is enough, as
/// on a LAN), an IPv4 address, or an IPv6 address in brackets.
fn approvable_host(host: &str) -> bool {
    if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return v6.parse::<std::net::Ipv6Addr>().is_ok();
    }
    host.len() <= 253
        && host.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> NetworkRules {
        NetworkRules {
            hosts: vec!["api.github.com".into(), "*.example.com".into()],
            ask: false,
        }
    }

    fn ask() -> NetworkRules {
        NetworkRules {
            ask: true,
            ..list()
        }
    }

    fn host(url: &str, rules: &NetworkRules) -> String {
        allowed_url(url, rules).unwrap().host
    }

    #[test]
    fn listed_hosts_pass() {
        assert_eq!(
            host("https://api.github.com/repos", &list()),
            "api.github.com"
        );
        assert_eq!(
            host("https://API.GitHub.com:443?x", &list()),
            "api.github.com"
        );
        assert_eq!(host("https://a.b.example.com", &list()), "a.b.example.com");
        let target = allowed_url("https://api.github.com/x", &ask()).unwrap();
        assert!(target.listed, "a listed host needs no approval");
    }

    #[test]
    fn others_fail() {
        for url in [
            "http://api.github.com/",
            "https://example.com/",
            "https://badexample.com/",
            "https://api.github.com.evil.org/",
            "https://api.github.com@evil.org/",
            "https://api.github.com:x/",
            "https:///path",
            "ftp://api.github.com",
            "https://192.168.1.10:8006/",
        ] {
            assert!(allowed_url(url, &list()).is_err(), "{url}");
        }
    }

    #[test]
    fn with_ask_other_servers_need_approval() {
        let target = allowed_url("https://192.168.1.10:8006/api2/json", &ask()).unwrap();
        assert_eq!(
            (target.host.as_str(), target.port, target.listed),
            ("192.168.1.10", 8006, false)
        );
        assert_eq!(target.origin(), "192.168.1.10:8006");
        let target = allowed_url("https://PVE.lan/api2", &ask()).unwrap();
        assert_eq!(target.origin(), "pve.lan:443");
        let target = allowed_url("https://pve:8006", &ask()).unwrap();
        assert_eq!(target.origin(), "pve:8006");
        let target = allowed_url("https://[fd00::1]:8006/x", &ask()).unwrap();
        assert_eq!(target.origin(), "[fd00::1]:8006");
    }

    #[test]
    fn sockets_follow_the_same_list() {
        let wss = allowed_socket("wss://api.github.com/feed", &list()).unwrap();
        assert!(wss.listed && wss.tls);
        assert_eq!((wss.kind, wss.port), (SocketKind::WebSocket, 443));
        assert_eq!(wss.origin(), "api.github.com:443");
        assert!(allowed_socket("wss://evil.org/", &list()).is_err());
        assert!(allowed_socket("tls://api.github.com", &list()).is_err());
        assert!(allowed_socket("tls://api.github.com:993/x", &list()).is_err());
        assert!(allowed_socket("https://api.github.com", &list()).is_err());
        assert!(allowed_socket("wss://api.github.com/a b", &list()).is_err());
    }

    #[test]
    fn plain_sockets_always_need_approval() {
        assert!(allowed_socket("tcp://api.github.com:80", &list()).is_err());
        let tcp = allowed_socket("tcp://api.github.com:80", &ask()).unwrap();
        assert!(!tcp.listed, "even a listed host");
        assert_eq!(tcp.origin(), "tcp://api.github.com:80");
        let tls = allowed_socket("tls://api.github.com:80", &ask()).unwrap();
        assert_ne!(tcp.origin(), tls.origin());
        let ws = allowed_socket("ws://192.168.1.4/x", &ask()).unwrap();
        assert_eq!(ws.origin(), "tcp://192.168.1.4:80");
    }

    #[test]
    fn with_ask_bad_hosts_still_fail() {
        for url in [
            "http://192.168.1.10:8006/",
            "https://user@192.168.1.10/",
            "https://pve_1.lan/",
            "https://[fd00::zz]/",
            "https://[fd00::1/",
            "https://pve:99999/",
            "https://pve:/",
            "https://-pve/",
        ] {
            assert!(allowed_url(url, &ask()).is_err(), "{url}");
        }
    }
}
