//! Host import from PuTTY sessions and CSV files (PRD H-4). Both turn into
//! [`ImportedHost`]s; the view saves them and skips labels that exist.

/// One host read from an import source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportedHost {
    pub label: String,
    pub address: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    /// A top-level group to put the host in, created when missing.
    pub group: Option<String>,
    pub tags: Vec<String>,
}

// PuTTY

/// Reads the saved PuTTY sessions of the current user from the registry.
#[cfg(windows)]
pub fn putty_sessions() -> anyhow::Result<Vec<ImportedHost>> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\SimonTatham\PuTTY\Sessions", "/s"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !output.status.success() {
        // `reg` fails when the key is missing: PuTTY never saved a session.
        return Ok(Vec::new());
    }
    Ok(parse_putty_reg(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(not(windows))]
pub fn putty_sessions() -> anyhow::Result<Vec<ImportedHost>> {
    anyhow::bail!(hexa_i18n::t(
        "PuTTY sessions can only be imported on Windows",
        "Sesi PuTTY hanya bisa diimpor di Windows"
    ))
}

/// Parses `reg query ...\PuTTY\Sessions /s` output. Sessions that are not
/// SSH, have no host name, or are PuTTY's own defaults are skipped.
pub fn parse_putty_reg(text: &str) -> Vec<ImportedHost> {
    struct Session {
        name: String,
        host_name: String,
        port: Option<u16>,
        user: String,
        protocol: String,
    }
    let mut sessions: Vec<Session> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if line.starts_with("HKEY_") {
            if let Some((_, name)) = line.split_once(r"\Sessions\") {
                sessions.push(Session {
                    name: percent_decode(name),
                    host_name: String::new(),
                    port: None,
                    user: String::new(),
                    protocol: "ssh".into(),
                });
            }
            continue;
        }
        let Some(session) = sessions.last_mut() else {
            continue;
        };
        // `    Name    REG_TYPE    value` (the value may be missing).
        let mut parts = line.trim_start().splitn(3, "    ");
        let (Some(key), Some(kind)) = (parts.next(), parts.next()) else {
            continue;
        };
        let value = parts.next().unwrap_or("").trim();
        match key {
            "HostName" => session.host_name = value.to_string(),
            "UserName" => session.user = value.to_string(),
            "Protocol" => session.protocol = value.to_ascii_lowercase(),
            "PortNumber" if kind == "REG_DWORD" => {
                session.port = u32::from_str_radix(value.trim_start_matches("0x"), 16)
                    .ok()
                    .and_then(|p| u16::try_from(p).ok());
            }
            _ => {}
        }
    }

    sessions
        .into_iter()
        .filter(|s| s.name != "Default Settings" && s.protocol == "ssh" && !s.host_name.is_empty())
        .map(|s| {
            // PuTTY accepts `user@host` in the host field.
            let (user, address) = match s.host_name.split_once('@') {
                Some((user, host)) => (user.to_string(), host.to_string()),
                None => (s.user, s.host_name),
            };
            ImportedHost {
                label: s.name,
                address,
                port: s.port,
                username: Some(user).filter(|u| !u.is_empty()),
                ..Default::default()
            }
        })
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// CSV

/// Parses a host list. With a header row, columns are found by name
/// (`label`/`name`, `address`/`host`/`hostname`, `port`, `username`/`user`,
/// `group`, `tags`); without one the order is label, address, port,
/// username, group, tags. Separator is `,` or `;`, whichever the first
/// line uses more.
pub fn parse_csv(text: &str) -> Result<Vec<ImportedHost>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let first_line = text.lines().next().unwrap_or("");
    let separator = if first_line.matches(';').count() > first_line.matches(',').count() {
        ';'
    } else {
        ','
    };
    let mut rows = csv_rows(text, separator).into_iter();
    let Some(first) = rows.next() else {
        return Ok(Vec::new());
    };

    let header = |names: &[&str], row: &[String]| {
        row.iter()
            .position(|cell| names.contains(&cell.trim().to_ascii_lowercase().as_str()))
    };
    let address_col = header(&["address", "host", "hostname", "alamat"], &first);
    let (columns, data): (Columns, Vec<Vec<String>>) = match address_col {
        Some(address) => (
            Columns {
                label: header(&["label", "name", "nama"], &first),
                address,
                port: header(&["port"], &first),
                username: header(&["username", "user"], &first),
                group: header(&["group", "grup"], &first),
                tags: header(&["tags", "tag"], &first),
            },
            rows.collect(),
        ),
        None => (
            Columns {
                label: Some(0),
                address: 1,
                port: Some(2),
                username: Some(3),
                group: Some(4),
                tags: Some(5),
            },
            std::iter::once(first).chain(rows).collect(),
        ),
    };

    let mut hosts = Vec::new();
    for (ix, row) in data.iter().enumerate() {
        if row.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let cell = |col: Option<usize>| {
            col.and_then(|c| row.get(c))
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let line = ix + if address_col.is_some() { 2 } else { 1 };
        let Some(address) = cell(Some(columns.address)) else {
            return Err(hexa_i18n::tf!(
                "Line {line}: address is empty",
                "Baris {line}: alamat kosong"
            ));
        };
        let port = match cell(columns.port) {
            Some(port) => Some(port.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| {
                hexa_i18n::tf!(
                    "Line {line}: port \"{port}\" is not valid",
                    "Baris {line}: port \"{port}\" tidak valid"
                )
            })?),
            None => None,
        };
        hosts.push(ImportedHost {
            label: cell(columns.label).unwrap_or_else(|| address.clone()),
            address,
            port,
            username: cell(columns.username),
            group: cell(columns.group),
            tags: cell(columns.tags)
                .map(|t| {
                    t.split([',', ' '])
                        .filter(|t| !t.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    Ok(hosts)
}

struct Columns {
    label: Option<usize>,
    address: usize,
    port: Option<usize>,
    username: Option<usize>,
    group: Option<usize>,
    tags: Option<usize>,
}

/// RFC 4180-ish: quoted cells may hold the separator, newlines and `""`.
fn csv_rows(text: &str, separator: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    cell.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                c => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if cell.is_empty() => quoted = true,
            c if c == separator => row.push(std::mem::take(&mut cell)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = "\r
HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Default%20Settings\r
    HostName    REG_SZ    \r
    Protocol    REG_SZ    ssh\r
\r
HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\prod%20api\r
    HostName    REG_SZ    10.0.1.12\r
    PortNumber    REG_DWORD    0x8ae\r
    UserName    REG_SZ    deploy\r
    Protocol    REG_SZ    ssh\r
\r
HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\router\r
    HostName    REG_SZ    admin@192.168.1.1\r
    PortNumber    REG_DWORD    0x16\r
    Protocol    REG_SZ    ssh\r
\r
HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\serial\r
    HostName    REG_SZ    COM3\r
    Protocol    REG_SZ    serial\r
";

    #[test]
    fn reads_putty_ssh_sessions() {
        assert_eq!(
            parse_putty_reg(REG),
            vec![
                ImportedHost {
                    label: "prod api".into(),
                    address: "10.0.1.12".into(),
                    port: Some(2222),
                    username: Some("deploy".into()),
                    ..Default::default()
                },
                ImportedHost {
                    label: "router".into(),
                    address: "192.168.1.1".into(),
                    port: Some(22),
                    username: Some("admin".into()),
                    ..Default::default()
                },
            ]
        );
    }

    #[test]
    fn reads_csv_with_header_in_any_order() {
        let text = "\u{feff}Host,Name,User,Port,Group,Tags\r\n\
                    10.0.0.5,db-01,postgres,5022,Database,\"prod, db\"\r\n\
                    \r\n\
                    web.example.com,,,,,\r\n";
        assert_eq!(
            parse_csv(text).unwrap(),
            vec![
                ImportedHost {
                    label: "db-01".into(),
                    address: "10.0.0.5".into(),
                    port: Some(5022),
                    username: Some("postgres".into()),
                    group: Some("Database".into()),
                    tags: vec!["prod".into(), "db".into()],
                },
                ImportedHost {
                    label: "web.example.com".into(),
                    address: "web.example.com".into(),
                    ..Default::default()
                },
            ]
        );
    }

    #[test]
    fn reads_csv_without_header_and_with_semicolons() {
        let text = "api;\"api;1.internal\";22;root\n";
        let hosts = parse_csv(text).unwrap();
        assert_eq!(hosts[0].label, "api");
        assert_eq!(hosts[0].address, "api;1.internal");
        assert_eq!(hosts[0].username.as_deref(), Some("root"));
    }

    #[test]
    fn rejects_bad_csv_rows_with_their_line() {
        assert_eq!(
            parse_csv("label,address,port\nx,host,99999\n"),
            Err("Line 2: port \"99999\" is not valid".into())
        );
        assert_eq!(
            parse_csv("label,address\nx,\n"),
            Err("Line 2: address is empty".into())
        );
    }
}
