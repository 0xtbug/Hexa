//! `http.fetch` for plugins, run with the system `curl` (Hexa's updater
//! already needs it), one request per thread.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};

use hexa_plugin_runtime::{Fetch, FetchResponse, HTTP_BODY_MAX, HTTP_TIMEOUT_SECS};

use crate::cert::{Probe, probe_from_certs};

/// The arguments for one request. `-q` first keeps a user's `.curlrc`
/// (proxies, redirects) out of it; `--proto =https` and no `-L` keep it on
/// the URL the plugin was allowed.
pub fn curl_args(fetch: &Fetch) -> Vec<String> {
    let mut args: Vec<String> = [
        "-q",
        "-sS",
        "--proto",
        "=https",
        "--max-time",
        &HTTP_TIMEOUT_SECS.to_string(),
        "-D",
        "-",
        "-o",
        "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(pin) = &fetch.pin {
        // A server the user approved: its own (often self-signed)
        // certificate is fine as long as the key is the one pinned, which
        // curl checks even with -k.
        args.extend(["-k".into(), "--pinnedpubkey".into(), pin.clone()]);
    }
    if fetch.method == "HEAD" {
        args.push("--head".into());
    } else {
        args.extend(["-X".into(), fetch.method.clone()]);
    }
    for (name, value) in &fetch.headers {
        args.extend(["-H".into(), format!("{name}: {value}")]);
    }
    if !fetch.body.is_empty() {
        args.extend(["--data-binary".into(), "@-".into()]);
    }
    args.push(fetch.url.clone());
    args
}

/// Splits curl's output (headers, a blank line, then the body) into a
/// response. `1xx` blocks such as "100 Continue" come first and are
/// skipped. The body is cut at [`HTTP_BODY_MAX`].
pub fn parse_response(raw: &[u8]) -> Result<FetchResponse, String> {
    let mut rest = raw;
    loop {
        let end = rest
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or("the server sent no complete header")?;
        let head = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 4..];
        let mut lines = head.lines();
        let status: u16 = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .ok_or("the server sent no status")?;
        if (100..200).contains(&status) {
            continue;
        }
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        let body = rest[..rest.len().min(HTTP_BODY_MAX)].to_vec();
        return Ok(FetchResponse {
            status,
            headers,
            body,
        });
    }
}

/// curl, with no console window on Windows.
fn curl() -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // Keeps a console from flashing up for each request.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = Command::new("curl.exe");
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    Command::new("curl")
}

/// What a failed request tells the plugin, from curl's stderr.
pub fn curl_error(fetch: &Fetch, stderr: &str) -> String {
    let why = stderr.trim().trim_start_matches("curl: ");
    if fetch.pin.is_some() && why.contains("pinned public key") {
        let origin = fetch.origin.as_deref().unwrap_or("the server");
        return format!(
            "the certificate of {origin} changed since it was allowed; if that was expected, remove the server on the Plugins page and allow it again"
        );
    }
    if why.is_empty() {
        "the request failed".to_string()
    } else {
        why.to_string()
    }
}

/// The arguments that read `origin`'s certificate and nothing else.
pub fn probe_args(origin: &str) -> Vec<String> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    [
        "-q",
        "-sS",
        "-k",
        "--proto",
        "=https",
        "--max-time",
        "10",
        "-o",
        null,
        "-w",
        "%{certs}",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([format!("https://{origin}/")])
    .collect()
}

/// Reads the certificate of `origin` (`host:port`) for the user to
/// approve.
pub fn curl_probe(origin: &str) -> Result<Probe, String> {
    let output = curl()
        .args(probe_args(origin))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl is needed for network requests: {e}"))?;
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr);
        let why = why.trim().trim_start_matches("curl: ");
        return Err(format!("couldn't reach {origin}: {why}"));
    }
    probe_from_certs(&String::from_utf8_lossy(&output.stdout))
}

/// Runs `fetch` with curl and waits for it.
pub fn curl_fetch(fetch: &Fetch) -> Result<FetchResponse, String> {
    let mut command = curl();
    command
        .args(curl_args(fetch))
        .stdin(if fetch.body.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("curl is needed for network requests: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&fetch.body)
            .map_err(|e| format!("sending the body: {e}"))?;
    }
    // Reads no more than a full answer can be, so a huge response can't
    // fill memory; past that, curl is stopped and the body cut.
    let mut stdout = Vec::new();
    if let Some(out) = child.stdout.take() {
        out.take(READ_MAX)
            .read_to_end(&mut stdout)
            .map_err(|e| format!("reading the response: {e}"))?;
    }
    let cut = stdout.len() as u64 >= READ_MAX;
    if cut {
        let _ = child.kill();
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("waiting for curl: {e}"))?;
    if cut {
        return parse_response(&stdout);
    }
    if !output.status.success() {
        return Err(curl_error(fetch, &String::from_utf8_lossy(&output.stderr)));
    }
    parse_response(&stdout)
}

/// The most of curl's output read: the body cap plus room for headers.
const READ_MAX: u64 = HTTP_BODY_MAX as u64 + 64 * 1024;

/// Reads a server's certificate; [`curl_probe`] in Hexa, a fake in tests.
pub type Prober = std::sync::Arc<dyn Fn(&str) -> Result<Probe, String> + Send + Sync>;

/// Runs one `http.fetch`; [`curl_fetch`] in Hexa, a fake in tests.
pub type Fetcher = std::sync::Arc<dyn Fn(&Fetch) -> Result<FetchResponse, String> + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch(method: &str, body: &[u8]) -> Fetch {
        Fetch {
            method: method.into(),
            url: "https://api.example.com/x".into(),
            headers: vec![("Accept".into(), "application/json".into())],
            body: body.to_vec(),
            origin: None,
            pin: None,
        }
    }

    #[test]
    fn args_stay_on_the_url() {
        let args = curl_args(&fetch("POST", b"{}"));
        assert_eq!(args[0], "-q");
        assert!(args.windows(2).any(|w| w == ["--proto", "=https"]));
        assert!(args.windows(2).any(|w| w == ["-X", "POST"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["-H", "Accept: application/json"])
        );
        assert!(args.windows(2).any(|w| w == ["--data-binary", "@-"]));
        assert!(!args.iter().any(|a| a == "-L" || a == "--location"));
        assert_eq!(args.last().unwrap(), "https://api.example.com/x");
        let head = curl_args(&fetch("HEAD", b""));
        assert!(head.contains(&"--head".to_string()));
        assert!(!head.contains(&"--data-binary".to_string()));
    }

    #[test]
    fn a_pinned_request_skips_ca_checks_but_keeps_the_pin() {
        let plain = curl_args(&fetch("GET", b""));
        assert!(!plain.iter().any(|a| a == "-k" || a == "--pinnedpubkey"));
        let pinned = curl_args(&Fetch {
            origin: Some("192.168.1.10:8006".into()),
            pin: Some("sha256//abc=".into()),
            ..fetch("GET", b"")
        });
        assert!(pinned.contains(&"-k".to_string()));
        assert!(
            pinned
                .windows(2)
                .any(|w| w == ["--pinnedpubkey", "sha256//abc="])
        );
    }

    #[test]
    fn a_changed_key_says_what_to_do() {
        let pinned = Fetch {
            origin: Some("192.168.1.10:8006".into()),
            pin: Some("sha256//abc=".into()),
            ..fetch("GET", b"")
        };
        let why = curl_error(
            &pinned,
            "curl: (90) SSL: public key does not match pinned public key\n",
        );
        assert!(why.contains("192.168.1.10:8006"), "{why}");
        assert!(why.contains("Plugins page"), "{why}");
        assert_eq!(
            curl_error(&fetch("GET", b""), "curl: (6) Could not resolve host\n"),
            "(6) Could not resolve host"
        );
        assert_eq!(curl_error(&fetch("GET", b""), ""), "the request failed");
    }

    #[test]
    fn a_probe_only_reads_the_certificate() {
        let args = probe_args("192.168.1.10:8006");
        assert!(args.contains(&"-k".to_string()));
        assert!(args.windows(2).any(|w| w == ["-w", "%{certs}"]));
        assert!(args.windows(2).any(|w| w == ["--proto", "=https"]));
        assert!(args.windows(2).any(|w| w == ["--max-time", "10"]));
        assert!(!args.iter().any(|a| a == "-L" || a == "-X"));
        assert_eq!(args.last().unwrap(), "https://192.168.1.10:8006/");
    }

    /// Needs the network: `cargo test -p hexa-plugin-host live_probe -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn live_probe() {
        let probe = curl_probe("example.com:443").unwrap();
        assert!(probe.pin.starts_with("sha256//"), "{probe:?}");
        let fetch = Fetch {
            url: "https://example.com/".into(),
            origin: Some("example.com:443".into()),
            pin: Some(probe.pin.clone()),
            ..fetch("GET", b"")
        };
        assert_eq!(curl_fetch(&fetch).unwrap().status, 200);
        let wrong = Fetch {
            pin: Some("sha256//AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
            ..fetch
        };
        let why = curl_fetch(&wrong).unwrap_err();
        assert!(why.contains("changed"), "{why}");
    }

    #[test]
    fn parses_status_headers_and_body() {
        let raw = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/2 404 \r\nContent-Type: text/plain\r\nX-A: b:c\r\n\r\nnope";
        let r = parse_response(raw).unwrap();
        assert_eq!(r.status, 404);
        assert_eq!(
            r.headers,
            [
                ("content-type".to_string(), "text/plain".to_string()),
                ("x-a".to_string(), "b:c".to_string())
            ]
        );
        assert_eq!(r.body, b"nope");
        assert!(parse_response(b"garbage").is_err());
    }

    #[test]
    fn redirects_come_back_as_they_are() {
        let raw = b"HTTP/1.1 302 Found\r\nLocation: https://evil.org/\r\n\r\n";
        let r = parse_response(raw).unwrap();
        assert_eq!(r.status, 302);
        assert!(r.body.is_empty());
    }

    /// Needs the network: `cargo test -p hexa-plugin-host live_fetch -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn live_fetch() {
        let mut f = fetch("GET", b"");
        f.url = "https://example.com/".into();
        let r = curl_fetch(&f).unwrap();
        assert_eq!(r.status, 200);
        assert!(String::from_utf8_lossy(&r.body).contains("Example Domain"));
        f.url = "http://example.com/".into();
        assert!(curl_fetch(&f).is_err());
    }
}
