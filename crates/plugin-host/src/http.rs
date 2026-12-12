//! `http.fetch` for plugins, run with the system `curl` (Hexa's updater
//! already needs it), one request per thread.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};

use hexa_plugin_runtime::{Fetch, FetchResponse, HTTP_BODY_MAX, HTTP_TIMEOUT_SECS};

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

/// Runs `fetch` with curl and waits for it.
pub fn curl_fetch(fetch: &Fetch) -> Result<FetchResponse, String> {
    let mut command = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    command
        .args(curl_args(fetch))
        .stdin(if fetch.body.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // Keeps a console from flashing up for each request.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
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
        let why = String::from_utf8_lossy(&output.stderr);
        let why = why.trim().trim_start_matches("curl: ");
        return Err(if why.is_empty() {
            "the request failed".to_string()
        } else {
            why.to_string()
        });
    }
    parse_response(&stdout)
}

/// The most of curl's output read: the body cap plus room for headers.
const READ_MAX: u64 = HTTP_BODY_MAX as u64 + 64 * 1024;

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
