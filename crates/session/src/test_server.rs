//! A tiny SSH server for tests and manual checks: password `hexa` or any
//! public key, and a pretend shell that echoes, answers `whoami` and `size`,
//! asks for the password on `sudo`, and closes on `exit`. It also serves SFTP from a folder, carries local
//! (-L/-D) and remote (-R) port forwards, and answers a few exec commands
//! (see [`exec_answer`]); `shell` as an exec command is the pretend shell.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, Pty};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode, Version,
};
use tokio::net::{TcpListener, TcpStream};

pub const PASSWORD: &str = "hexa";

pub fn random_host_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("generating a host key")
}

/// Serves on `listener` until the returned task is dropped or aborted. SFTP
/// shows `sftp_root` as `/`.
pub fn serve(
    listener: TcpListener,
    host_key: PrivateKey,
    sftp_root: PathBuf,
) -> tokio::task::JoinHandle<()> {
    let config = Arc::new(server::Config {
        auth_rejection_time: std::time::Duration::from_millis(10),
        auth_rejection_time_initial: Some(std::time::Duration::from_millis(0)),
        keys: vec![host_key],
        ..Default::default()
    });
    tokio::spawn(async move {
        let mut server = TestServer {
            sftp_root: Arc::new(sftp_root),
            ..Default::default()
        };
        let _ = server.run_on_socket(config, &listener).await;
    })
}

#[derive(Default)]
struct TestServer {
    user: String,
    line: String,
    /// `sudo` asked for the password: the next line is it, and isn't echoed.
    at_sudo: bool,
    size: (u32, u32),
    sftp_root: Arc<PathBuf>,
    /// Session channels not yet claimed by a shell or the SFTP subsystem.
    channels: HashMap<ChannelId, Channel<Msg>>,
    /// Channels running the pretend shell; only these get echoed.
    shells: std::collections::HashSet<ChannelId>,
}

impl TestServer {
    fn prompt(&self) -> String {
        format!("\x1b[32m{}@hexa-test\x1b[0m:\x1b[34m~\x1b[0m$ ", self.user)
    }
}

impl server::Server for TestServer {
    type Handler = Self;

    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        Self {
            sftp_root: self.sftp_root.clone(),
            ..Default::default()
        }
    }
}

/// Pipes a channel to a TCP stream until either side closes.
fn pipe(channel: Channel<Msg>, stream: TcpStream) {
    tokio::spawn(async move {
        let mut channel = channel.into_stream();
        let mut stream = stream;
        let _ = tokio::io::copy_bidirectional(&mut channel, &mut stream).await;
    });
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if password == PASSWORD {
            self.user = user.to_string();
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        _: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.user = user.to_string();
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        match TcpStream::connect((host, port as u16)).await {
            Ok(stream) => {
                reply.accept().await;
                pipe(channel, stream);
            }
            Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        let Ok(listener) = TcpListener::bind((address, *port as u16)).await else {
            return Ok(false);
        };
        let bound = listener.local_addr().map(|a| a.port() as u32).unwrap_or(0);
        *port = bound;
        let handle = session.handle();
        let address = address.to_string();
        tokio::spawn(async move {
            while let Ok((stream, peer)) = listener.accept().await {
                let Ok(channel) = handle
                    .channel_open_forwarded_tcpip(
                        address.clone(),
                        bound,
                        peer.ip().to_string(),
                        peer.port() as u32,
                    )
                    .await
                else {
                    break;
                };
                pipe(channel, stream);
            }
        });
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.size = (cols, rows);
        session.channel_success(channel)?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.size = (cols, rows);
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // The shell is driven through `data`; the channel object still gets
        // a copy of everything, so keep reading it or the session stalls.
        self.shells.insert(channel);
        if let Some(mut unread) = self.channels.remove(&channel) {
            tokio::spawn(async move { while unread.wait().await.is_some() {} });
        }
        session.channel_success(channel)?;
        let banner = format!(
            "Hexa test server. Perintah: whoami, size, sudo, exit.\r\n{}",
            self.prompt()
        );
        session.data(channel, banner.into_bytes())?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Some(mut unread) = self.channels.remove(&channel) {
            tokio::spawn(async move { while unread.wait().await.is_some() {} });
        }
        session.channel_success(channel)?;
        // The pretend shell again, as `docker exec -it … sh` would give.
        if data == b"shell" || data.starts_with(b"docker exec -it ") {
            self.shells.insert(channel);
            let prompt = self.prompt();
            session.data(channel, prompt.into_bytes())?;
            return Ok(());
        }
        let answer = exec_answer(&String::from_utf8_lossy(data));
        let handle = session.handle();
        // The handle respects the channel window, so large output streams
        // out instead of overrunning the client.
        tokio::spawn(async move {
            if let Some(delay) = answer.delay {
                tokio::time::sleep(delay).await;
            }
            if !answer.stdout.is_empty() {
                let _ = handle.data(channel, answer.stdout).await;
            }
            if !answer.stderr.is_empty() {
                let _ = handle.extended_data(channel, 1, answer.stderr).await;
            }
            let _ = handle.exit_status_request(channel, answer.code).await;
            let _ = handle.eof(channel).await;
            let _ = handle.close(channel).await;
        });
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match (name, self.channels.remove(&channel_id)) {
            ("sftp", Some(channel)) => {
                session.channel_success(channel_id)?;
                let handler = SftpFs::new(self.sftp_root.as_ref().clone());
                tokio::spawn(russh_sftp::server::run(channel.into_stream(), handler));
            }
            _ => session.channel_failure(channel_id)?,
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.shells.contains(&channel) {
            return Ok(());
        }
        let mut out = String::new();
        for ch in String::from_utf8_lossy(data).chars() {
            match ch {
                '\r' | '\n' => {
                    out.push_str("\r\n");
                    let line = std::mem::take(&mut self.line);
                    if std::mem::take(&mut self.at_sudo) {
                        let right = line == PASSWORD;
                        out.push_str(if right {
                            "root\r\n"
                        } else {
                            "sudo: 1 incorrect password attempt\r\n"
                        });
                        out.push_str(&self.prompt());
                        continue;
                    }
                    match line.trim() {
                        "" => {}
                        "exit" => {
                            session.data(channel, out.into_bytes())?;
                            session.exit_status_request(channel, 0)?;
                            session.eof(channel)?;
                            session.close(channel)?;
                            return Ok(());
                        }
                        "whoami" => out.push_str(&format!("{}\r\n", self.user)),
                        "size" => out.push_str(&format!("{}x{}\r\n", self.size.0, self.size.1)),
                        "sudo" => {
                            self.at_sudo = true;
                            out.push_str(&format!("[sudo] password for {}: ", self.user));
                            continue;
                        }
                        other => out.push_str(&format!("perintah tidak dikenal: {other}\r\n")),
                    }
                    out.push_str(&self.prompt());
                }
                '\x7f' | '\x08' => {
                    if self.line.pop().is_some() && !self.at_sudo {
                        out.push_str("\x08 \x08");
                    }
                }
                // Ctrl+U clears the line, as in a real shell.
                '\x15' => {
                    let typed = std::mem::take(&mut self.line).chars().count();
                    if !self.at_sudo {
                        out.push_str(&"\x08 \x08".repeat(typed));
                    }
                }
                '\x03' => {
                    self.line.clear();
                    self.at_sudo = false;
                    out.push_str("^C\r\n");
                    out.push_str(&self.prompt());
                }
                c if !c.is_control() => {
                    self.line.push(c);
                    if !self.at_sudo {
                        out.push(c);
                    }
                }
                _ => {}
            }
        }
        session.data(channel, out.into_bytes())?;
        Ok(())
    }
}

/// What the test server prints for an exec command.
pub struct ExecAnswer {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: u32,
    /// Wait this long before answering.
    pub delay: Option<std::time::Duration>,
}

/// Canned Linux output for `cat /proc/stat ...; df -kP /`.
pub const PROC_OUTPUT: &str = include_str!("test_server/proc.txt");

/// The exec commands the test server knows:
///
/// - `echo <text>`: `<text>` and a newline, exit 0.
/// - `exit <n>`: exit n.
/// - `printf-bytes <n>`: n bytes of 0xFF, exit 0.
/// - `stderr <text>`: `<text>` on stderr, exit 1.
/// - `cat /proc/stat ...`: [`PROC_OUTPUT`], exit 0.
/// - `docker ps ...`: two containers, as the format of the Containers
///   plugin prints them.
/// - `sleep <ms>`: waits, then exit 0.
/// - anything else: `unknown command` on stderr, exit 127.
pub fn exec_answer(command: &str) -> ExecAnswer {
    let answer = |stdout: Vec<u8>, stderr: &str, code| ExecAnswer {
        stdout,
        stderr: stderr.as_bytes().to_vec(),
        code,
        delay: None,
    };
    let (word, rest) = command.split_once(' ').unwrap_or((command, ""));
    match word {
        "echo" => answer(format!("{rest}\n").into_bytes(), "", 0),
        "exit" => answer(Vec::new(), "", rest.trim().parse().unwrap_or(1)),
        "printf-bytes" => answer(vec![0xFF; rest.trim().parse().unwrap_or(0)], "", 0),
        "stderr" => answer(Vec::new(), rest, 1),
        "cat" if rest.starts_with("/proc/stat") => answer(PROC_OUTPUT.as_bytes().to_vec(), "", 0),
        "docker" if rest.starts_with("ps") => answer(
            b"4f1c22aa90be\tshop-web\tnginx:1.29\tUp 3 days\n\
              9b07d31e5c44\tshop-db\tpostgres:18\tUp 3 days\n"
                .to_vec(),
            "",
            0,
        ),
        "sleep" => ExecAnswer {
            delay: Some(std::time::Duration::from_millis(
                rest.trim().parse().unwrap_or(0),
            )),
            ..answer(Vec::new(), "", 0)
        },
        _ => answer(Vec::new(), "unknown command", 127),
    }
}

enum OpenHandle {
    Dir(Option<Vec<File>>),
    File(std::fs::File),
}

/// SFTP over a real folder, shown to the client as `/`.
struct SftpFs {
    root: PathBuf,
    handles: HashMap<String, OpenHandle>,
    next: u64,
}

impl SftpFs {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            handles: HashMap::new(),
            next: 0,
        }
    }

    /// `/a/../b` → `/b`; never climbs above `/`.
    fn normalize(path: &str) -> String {
        let mut parts: Vec<&str> = Vec::new();
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                part => parts.push(part),
            }
        }
        format!("/{}", parts.join("/"))
    }

    fn local(&self, path: &str) -> PathBuf {
        let normalized = Self::normalize(path);
        let mut local = self.root.clone();
        for component in Path::new(normalized.trim_start_matches('/')).components() {
            if let Component::Normal(part) = component {
                local.push(part);
            }
        }
        local
    }

    fn add(&mut self, handle: OpenHandle) -> String {
        self.next += 1;
        let id = self.next.to_string();
        self.handles.insert(id.clone(), handle);
        id
    }

    fn key(handle: &SftpHandle) -> String {
        String::from_utf8_lossy(handle.as_bytes()).into_owned()
    }

    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".into(),
            language_tag: "en-US".into(),
        }
    }
}

fn io_code(error: std::io::Error) -> StatusCode {
    match error.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

impl russh_sftp::server::Handler for SftpFs {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        Ok(Name {
            id,
            files: vec![File::dummy(Self::normalize(&path))],
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let meta = std::fs::metadata(self.local(&path)).map_err(io_code)?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&meta),
        })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.stat(id, path).await
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        match self.handles.get(&Self::key(&handle)) {
            Some(OpenHandle::File(file)) => Ok(Attrs {
                id,
                attrs: FileAttributes::from(&file.metadata().map_err(io_code)?),
            }),
            _ => Err(StatusCode::Failure),
        }
    }

    async fn setstat(
        &mut self,
        id: u32,
        _: SftpString,
        _: FileAttributes,
    ) -> Result<Status, Self::Error> {
        Ok(Self::ok(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        _: SftpHandle,
        _: FileAttributes,
    ) -> Result<Status, Self::Error> {
        Ok(Self::ok(id))
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(self.local(&path)).map_err(io_code)? {
            let entry = entry.map_err(io_code)?;
            if let Ok(meta) = entry.metadata() {
                files.push(File::new(
                    entry.file_name().to_string_lossy().into_owned(),
                    FileAttributes::from(&meta),
                ));
            }
        }
        let handle = self.add(OpenHandle::Dir(Some(files)));
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        match self.handles.get_mut(&Self::key(&handle)) {
            Some(OpenHandle::Dir(files)) => match files.take() {
                Some(files) => Ok(Name { id, files }),
                None => Err(StatusCode::Eof),
            },
            _ => Err(StatusCode::Failure),
        }
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let file = std::fs::OpenOptions::new()
            .read(flags.contains(OpenFlags::READ))
            .write(flags.contains(OpenFlags::WRITE))
            .append(flags.contains(OpenFlags::APPEND))
            .create(flags.contains(OpenFlags::CREATE))
            .truncate(flags.contains(OpenFlags::TRUNCATE))
            .open(self.local(&filename))
            .map_err(io_code)?;
        let handle = self.add(OpenHandle::File(file));
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let Some(OpenHandle::File(file)) = self.handles.get_mut(&Self::key(&handle)) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_code)?;
        let mut data = vec![0; len as usize];
        let read = file.read(&mut data).map_err(io_code)?;
        if read == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(read);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let Some(OpenHandle::File(file)) = self.handles.get_mut(&Self::key(&handle)) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_code)?;
        file.write_all(&data).map_err(io_code)?;
        Ok(Self::ok(id))
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.handles.remove(&Self::key(&handle));
        Ok(Self::ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _: FileAttributes,
    ) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.local(&path)).map_err(io_code)?;
        Ok(Self::ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.local(&path)).map_err(io_code)?;
        Ok(Self::ok(id))
    }

    async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_file(self.local(&path)).map_err(io_code)?;
        Ok(Self::ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        old: SftpString,
        new: SftpString,
    ) -> Result<Status, Self::Error> {
        std::fs::rename(self.local(&old), self.local(&new)).map_err(io_code)?;
        Ok(Self::ok(id))
    }
}
