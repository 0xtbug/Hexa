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

/// The URL's host when it is `https://` and on `allowed`; otherwise why
/// not. `allowed` holds names such as `api.github.com` and
/// `*.example.com` (subdomains only).
pub fn allowed_url(url: &str, allowed: &[String]) -> Result<String, String> {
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
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => host,
        Some(_) => return Err(format!("{authority:?} has a bad port")),
        None => authority,
    }
    .to_ascii_lowercase();
    if host.is_empty() {
        return Err(format!("{url:?} has no host"));
    }
    let listed = allowed.iter().any(|entry| match entry.strip_prefix("*.") {
        Some(domain) => host
            .strip_suffix(domain)
            .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
        None => *entry == host,
    });
    if listed {
        Ok(host)
    } else {
        Err(format!("{host} is not on this plugin's network list"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<String> {
        vec!["api.github.com".into(), "*.example.com".into()]
    }

    #[test]
    fn listed_hosts_pass() {
        assert_eq!(
            allowed_url("https://api.github.com/repos", &list()).unwrap(),
            "api.github.com"
        );
        assert_eq!(
            allowed_url("https://API.GitHub.com:443?x", &list()).unwrap(),
            "api.github.com"
        );
        assert_eq!(
            allowed_url("https://a.b.example.com", &list()).unwrap(),
            "a.b.example.com"
        );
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
        ] {
            assert!(allowed_url(url, &list()).is_err(), "{url}");
        }
    }
}
