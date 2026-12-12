//! Which URLs `http.fetch` may reach: HTTPS to a host on the manifest's
//! `network` list.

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
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        let host = authority.rsplit('@').next().unwrap_or_default();
        return Err(format!(
            "{host} is not allowed: URLs can't carry a user name"
        ));
    }
    let (host, port) = split_authority(authority)?;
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

/// `host[:port]` or `[v6][:port]`, with 443 when no port is given.
fn split_authority(authority: &str) -> Result<(&str, u16), String> {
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
        None => 443,
        Some(p) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            p.parse().map_err(|_| bad_port())?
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
