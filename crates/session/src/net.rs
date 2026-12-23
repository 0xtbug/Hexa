//! Getting a byte stream to a server: straight TCP or through a SOCKS5 or
//! HTTP proxy, and the bridge from a forwarded agent channel to the local
//! SSH agent.

use anyhow::{Context as _, Result, anyhow, bail};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyKind {
    Socks5,
    Http,
}

/// A proxy the first hop goes through. No proxy login: Hexa keeps
/// secrets only in the vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
}

impl Proxy {
    /// `socks5://host:port` or `http://host:port`.
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, rest) = if let Some(rest) = text.strip_prefix("socks5://") {
            (ProxyKind::Socks5, rest)
        } else {
            (ProxyKind::Http, text.strip_prefix("http://")?)
        };
        let (host, port) = rest.rsplit_once(':')?;
        let port = port.parse().ok().filter(|p| *p > 0)?;
        (!host.is_empty()).then(|| Self {
            kind,
            host: host.to_string(),
            port,
        })
    }

    pub fn to_url(&self) -> String {
        let scheme = match self.kind {
            ProxyKind::Socks5 => "socks5",
            ProxyKind::Http => "http",
        };
        format!("{scheme}://{}:{}", self.host, self.port)
    }
}

/// A TCP stream to `host:port`, through `proxy` when there is one.
pub async fn dial(host: &str, port: u16, proxy: Option<&Proxy>) -> Result<TcpStream> {
    let Some(proxy) = proxy else {
        return Ok(TcpStream::connect((host, port)).await?);
    };
    let mut stream = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .with_context(|| {
            hexa_i18n::tf!(
                "connecting to the proxy {}:{}",
                "menyambung ke proxy {}:{}",
                proxy.host,
                proxy.port
            )
        })?;
    stream.set_nodelay(true)?;
    match proxy.kind {
        ProxyKind::Socks5 => socks5(&mut stream, host, port).await?,
        ProxyKind::Http => http_connect(&mut stream, host, port).await?,
    }
    Ok(stream)
}

/// RFC 1928, no authentication, the server resolves the name.
async fn socks5(stream: &mut TcpStream, host: &str, port: u16) -> Result<()> {
    stream.write_all(&[5, 1, 0]).await?;
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).await?;
    if reply != [5, 0] {
        bail!(hexa_i18n::t(
            "The SOCKS5 proxy wants a login, which Hexa does not support",
            "Proxy SOCKS5 meminta login, dan Hexa belum mendukungnya"
        ));
    }
    let name = host.as_bytes();
    if name.len() > 255 {
        bail!("host name too long for SOCKS5");
    }
    let mut request = vec![5, 1, 0, 3, name.len() as u8];
    request.extend_from_slice(name);
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).await?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    if head[1] != 0 {
        bail!(hexa_i18n::tf!(
            "The SOCKS5 proxy refused {host}:{port} (code {})",
            "Proxy SOCKS5 menolak {host}:{port} (kode {})",
            head[1]
        ));
    }
    // Skip the bound address the proxy reports.
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => stream.read_u8().await? as usize,
        _ => bail!("SOCKS5 reply has an unknown address type"),
    };
    let mut rest = vec![0u8; skip + 2];
    stream.read_exact(&mut rest).await?;
    Ok(())
}

/// An HTTP `CONNECT` tunnel.
async fn http_connect(stream: &mut TcpStream, host: &str, port: u16) -> Result<()> {
    let request = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut response = Vec::new();
    while !response.ends_with(b"\r\n\r\n") {
        if response.len() > 8192 {
            bail!("the HTTP proxy answer is too long");
        }
        response.push(stream.read_u8().await?);
    }
    let text = String::from_utf8_lossy(&response);
    let status = text.lines().next().unwrap_or_default().to_string();
    match status.split_whitespace().nth(1) {
        Some(code) if code.starts_with('2') => Ok(()),
        _ => Err(anyhow!(hexa_i18n::tf!(
            "The HTTP proxy refused {host}:{port}: {status}",
            "Proxy HTTP menolak {host}:{port}: {status}"
        ))),
    }
}

/// Connects a channel the server opened for agent forwarding to the SSH
/// agent on this computer, and copies bytes both ways until either closes.
pub async fn bridge_agent<S>(mut channel: S) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    #[cfg(windows)]
    let mut agent = {
        let pipe = std::env::var("SSH_AUTH_SOCK")
            .ok()
            .filter(|p| p.starts_with(r"\\.\pipe\"))
            .unwrap_or_else(|| r"\\.\pipe\openssh-ssh-agent".to_string());
        tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&pipe)
            .with_context(|| format!("opening the SSH agent at {pipe}"))?
    };
    #[cfg(unix)]
    let mut agent = {
        let path = std::env::var("SSH_AUTH_SOCK").context("SSH_AUTH_SOCK is not set")?;
        tokio::net::UnixStream::connect(&path)
            .await
            .with_context(|| format!("opening the SSH agent at {path}"))?
    };
    tokio::io::copy_bidirectional(&mut channel, &mut agent).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxies_parse_and_print_back() {
        let p = Proxy::parse("socks5://127.0.0.1:1080").unwrap();
        assert_eq!(p.kind, ProxyKind::Socks5);
        assert_eq!(p.port, 1080);
        assert_eq!(p.to_url(), "socks5://127.0.0.1:1080");
        assert_eq!(
            Proxy::parse("http://proxy:3128").unwrap().kind,
            ProxyKind::Http
        );
        assert!(Proxy::parse("").is_none());
        assert!(Proxy::parse("ftp://x:1").is_none());
        assert!(Proxy::parse("http://:80").is_none());
        assert!(Proxy::parse("http://x:0").is_none());
    }

    #[tokio::test]
    async fn socks5_and_http_handshakes_reach_the_target() {
        use tokio::net::TcpListener;
        // A fake SOCKS5 proxy that checks the request and then says "hello".
        let socks = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_port = socks.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = socks.accept().await.unwrap();
            let mut greet = [0u8; 3];
            s.read_exact(&mut greet).await.unwrap();
            assert_eq!(greet, [5, 1, 0]);
            s.write_all(&[5, 0]).await.unwrap();
            let mut head = [0u8; 5];
            s.read_exact(&mut head).await.unwrap();
            let mut name = vec![0u8; head[4] as usize + 2];
            s.read_exact(&mut name).await.unwrap();
            assert_eq!(&name[..name.len() - 2], b"example.test");
            s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
            s.write_all(b"hello").await.unwrap();
        });
        let proxy = Proxy {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".into(),
            port: socks_port,
        };
        let mut stream = dial("example.test", 22, Some(&proxy)).await.unwrap();
        let mut hello = [0u8; 5];
        stream.read_exact(&mut hello).await.unwrap();
        assert_eq!(&hello, b"hello");

        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_port = http.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = http.accept().await.unwrap();
            let mut buf = vec![0u8; 512];
            let n = s.read(&mut buf).await.unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).starts_with("CONNECT example.test:22 "));
            s.write_all(b"HTTP/1.1 200 Connection established\r\n\r\nhello")
                .await
                .unwrap();
        });
        let proxy = Proxy {
            kind: ProxyKind::Http,
            host: "127.0.0.1".into(),
            port: http_port,
        };
        let mut stream = dial("example.test", 22, Some(&proxy)).await.unwrap();
        let mut hello = [0u8; 5];
        stream.read_exact(&mut hello).await.unwrap();
        assert_eq!(&hello, b"hello");
    }
}
