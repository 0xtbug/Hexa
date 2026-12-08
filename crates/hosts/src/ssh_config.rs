//! A small `~/.ssh/config` reader for importing hosts (PRD H-4).
//!
//! Only what a host entry needs is read: `Host`, `HostName`, `User`, `Port`,
//! `IdentityFile`. Wildcard patterns (`Host *`, `Host *.prod`) describe rules,
//! not hosts, so they are skipped.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigHost {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
}

impl ConfigHost {
    pub fn address(&self) -> &str {
        self.host_name.as_deref().unwrap_or(&self.alias)
    }
}

pub fn parse(text: &str) -> Vec<ConfigHost> {
    let mut hosts: Vec<ConfigHost> = Vec::new();
    // Indices of the hosts the current `Host` line opened.
    let mut current: Vec<usize> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (k, v.trim_start_matches([' ', '\t', '=']).trim()),
            None => continue,
        };
        let value = value.trim_matches('"');
        match key.to_ascii_lowercase().as_str() {
            "host" => {
                current.clear();
                for alias in value.split_whitespace() {
                    if alias.contains(['*', '?', '!']) {
                        continue;
                    }
                    current.push(hosts.len());
                    hosts.push(ConfigHost {
                        alias: alias.to_string(),
                        ..Default::default()
                    });
                }
            }
            "match" => current.clear(),
            key => {
                for &ix in &current {
                    let host = &mut hosts[ix];
                    // First value wins, as in OpenSSH.
                    match key {
                        "hostname" if host.host_name.is_none() => {
                            host.host_name = Some(value.to_string())
                        }
                        "user" if host.user.is_none() => host.user = Some(value.to_string()),
                        "port" if host.port.is_none() => host.port = value.parse().ok(),
                        "identityfile" if host.identity_file.is_none() => {
                            host.identity_file = Some(value.to_string())
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    hosts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_hosts_and_skips_patterns() {
        let hosts = parse(
            "# comment\n\
             Host *\n  ServerAliveInterval 30\n\n\
             Host prod-api api\n  HostName 10.0.1.12\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/id_ed25519\n\
             Host bastion\n  HostName=bastion.example.com\n  User \"ops\"\n",
        );
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[0].alias, "prod-api");
        assert_eq!(hosts[0].address(), "10.0.1.12");
        assert_eq!(hosts[0].port, Some(2222));
        assert_eq!(hosts[1].alias, "api");
        assert_eq!(hosts[1].user.as_deref(), Some("deploy"));
        assert_eq!(hosts[2].address(), "bastion.example.com");
        assert_eq!(hosts[2].user.as_deref(), Some("ops"));
    }

    #[test]
    fn first_value_wins_and_match_blocks_are_ignored() {
        let hosts = parse("Host a\n  User first\n  User second\nMatch host a\n  User third\n");
        assert_eq!(hosts[0].user.as_deref(), Some("first"));
    }

    #[test]
    fn alias_is_the_address_without_hostname() {
        let hosts = parse("Host db.internal\n  Port 22\n");
        assert_eq!(hosts[0].address(), "db.internal");
    }
}
