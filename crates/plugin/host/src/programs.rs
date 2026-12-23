//! Programs plugins run on this PC. Each runs on the session runtime and
//! reports back through a channel the host reads, like the sockets in
//! `sockets.rs`, with the same limits on what may wait.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hexa_plugin_runtime::{OutputStream, PROGRAM_OUTPUT_MAX, ProgramCommand, RemoteOutput};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::process::{Child, Command};
use tokio::sync::{Semaphore, oneshot};

use crate::sockets::{Room, budget, weight};

/// Bytes read from a program at once.
const READ_SIZE: usize = 64 * 1024;
/// How long output is still read after the program ended: something it
/// started may keep the pipe open.
const LINGER: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub enum ProgramNews {
    /// A `run` ended.
    Done(Result<RemoteOutput, String>),
    Output(OutputStream, Vec<u8>, Room),
    /// A started program ended, or couldn't start.
    Exited(Result<Option<i32>, String>),
}

struct Running {
    /// Which start this is, since a restarted plugin counts from 1 again.
    run: u64,
    program: String,
    /// `None` once its input is closed, and for `run`.
    input: Option<tokio::sync::mpsc::UnboundedSender<(Vec<u8>, Room)>>,
    room: Arc<Semaphore>,
    /// Dropped to end the program.
    _alive: oneshot::Sender<()>,
}

type Tagged = ((String, u32), u64, ProgramNews);

/// Every plugin's running programs.
pub struct Programs {
    news: (mpsc::Sender<Tagged>, mpsc::Receiver<Tagged>),
    running: HashMap<(String, u32), Running>,
    runs: u64,
}

impl Default for Programs {
    fn default() -> Self {
        Self {
            news: mpsc::channel(),
            running: HashMap::new(),
            runs: 0,
        }
    }
}

/// The user's home folder, where programs run unless told otherwise.
fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn spawn(path: &Path, command: &ProgramCommand) -> Result<Child, String> {
    let mut process = Command::new(path);
    process
        .args(&command.args)
        .envs(command.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(folder) = command.cwd.as_ref().map(PathBuf::from).or_else(home) {
        if !folder.is_dir() {
            return Err(format!("there is no folder {}", folder.display()));
        }
        process.current_dir(folder);
    }
    #[cfg(windows)]
    {
        // Keeps a console from flashing up.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    // Its own group, so that `end_tree` reaches what it starts.
    #[cfg(unix)]
    process.process_group(0);
    process
        .spawn()
        .map_err(|e| format!("couldn't start {}: {e}", command.program))
}

/// Ends a program and what it started. The caller still holds the child, so
/// its id can't belong to another program by now.
async fn end_tree(id: Option<u32>) {
    let Some(id) = id else { return };
    #[cfg(windows)]
    let mut end = {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut end = Command::new(PathBuf::from(root).join("System32\\taskkill.exe"));
        end.args(["/T", "/F", "/PID", &id.to_string()]);
        end.creation_flags(CREATE_NO_WINDOW);
        end
    };
    #[cfg(not(windows))]
    let mut end = {
        let mut end = Command::new("kill");
        end.args(["-KILL", "--", &format!("-{id}")]);
        end
    };
    end.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The program itself also ends when its `Child` is dropped.
    if let Err(err) = end.status().await {
        eprintln!("hexa: ending a plugin's program: {err}");
    }
}

impl Programs {
    fn add(
        &mut self,
        plugin_id: &str,
        id: u32,
        program: &str,
        input: Option<tokio::sync::mpsc::UnboundedSender<(Vec<u8>, Room)>>,
    ) -> (
        oneshot::Receiver<()>,
        impl Fn(ProgramNews) + Send + Sync + use<>,
    ) {
        self.runs += 1;
        let run = self.runs;
        let key = (plugin_id.to_string(), id);
        let (alive, stopped) = oneshot::channel();
        self.running.insert(
            key.clone(),
            Running {
                run,
                program: program.to_string(),
                input,
                room: budget(),
                _alive: alive,
            },
        );
        let news = self.news.0.clone();
        let tell = move |what| {
            // Fails only when the host is gone, and then nobody listens.
            let _ = news.send((key.clone(), run, what));
        };
        (stopped, tell)
    }

    /// Runs a program to its end.
    pub fn run(
        &mut self,
        plugin_id: &str,
        id: u32,
        path: PathBuf,
        command: ProgramCommand,
        input: Vec<u8>,
        timeout: Duration,
    ) {
        let (stopped, tell) = self.add(plugin_id, id, &command.program, None);
        hexa_session::runtime().spawn(async move {
            let child = match spawn(&path, &command) {
                Ok(child) => child,
                Err(why) => return tell(ProgramNews::Done(Err(why))),
            };
            let id = child.id();
            let work = collect(child, input);
            tokio::pin!(work);
            let why = tokio::select! {
                result = &mut work => return tell(ProgramNews::Done(result)),
                () = tokio::time::sleep(timeout) => {
                    format!("stopped after {} ms", timeout.as_millis())
                }
                _ = stopped => "stopped".to_string(),
            };
            end_tree(id).await;
            tell(ProgramNews::Done(Err(why)));
        });
    }

    /// Starts a program that keeps running.
    pub fn start(&mut self, plugin_id: &str, id: u32, path: PathBuf, command: ProgramCommand) {
        let (input, waiting) = tokio::sync::mpsc::unbounded_channel();
        let (stopped, tell) = self.add(plugin_id, id, &command.program, Some(input));
        hexa_session::runtime().spawn(async move {
            let child = match spawn(&path, &command) {
                Ok(child) => child,
                Err(why) => return tell(ProgramNews::Exited(Err(why))),
            };
            let id = child.id();
            let work = attend(child, waiting, &tell);
            tokio::pin!(work);
            tokio::select! {
                result = &mut work => tell(ProgramNews::Exited(result)),
                _ = stopped => end_tree(id).await,
            }
        });
    }

    /// Queues input. Returns why the program had to be given up, if it was.
    pub fn write(&mut self, plugin_id: &str, id: u32, data: Vec<u8>) -> Option<String> {
        let key = (plugin_id.to_string(), id);
        let running = self.running.get(&key)?;
        let input = running.input.as_ref()?;
        let Ok(room) = running
            .room
            .clone()
            .try_acquire_many_owned(weight(data.len()))
        else {
            self.running.remove(&key);
            return Some("the program reads too slowly: over 4 MB was waiting".into());
        };
        // Fails only once the program ended, which is reported by itself.
        let _ = input.send((data, Arc::new(room)));
        None
    }

    pub fn close_input(&mut self, plugin_id: &str, id: u32) {
        if let Some(running) = self.running.get_mut(&(plugin_id.to_string(), id)) {
            running.input = None;
        }
    }

    /// Ends the program and what it started; true if it was running. Nothing more is reported
    /// about it, so the caller tells the plugin.
    pub fn stop(&mut self, plugin_id: &str, id: u32) -> bool {
        self.running.remove(&(plugin_id.to_string(), id)).is_some()
    }

    /// The plugin's running programs with this name, and whether each is a
    /// `run`.
    pub fn running(&self, plugin_id: &str, program: Option<&str>) -> Vec<(u32, bool)> {
        self.running
            .iter()
            .filter(|((p, _), r)| p == plugin_id && program.is_none_or(|name| r.program == name))
            .map(|((_, id), r)| (*id, r.input.is_none()))
            .collect()
    }

    pub fn forget_plugin(&mut self, plugin_id: &str) {
        self.running.retain(|(p, _), _| p != plugin_id);
    }

    /// Whether anything runs, so its output is worth looking for often.
    pub fn busy(&self) -> bool {
        !self.running.is_empty()
    }

    /// What happened since the last call, for programs still wanted.
    pub fn take_news(&mut self) -> Vec<(String, u32, ProgramNews)> {
        let mut found = Vec::new();
        for (key, run, news) in self.news.1.try_iter() {
            if self.running.get(&key).is_none_or(|r| r.run != run) {
                continue;
            }
            if !matches!(news, ProgramNews::Output(..)) {
                self.running.remove(&key);
            }
            found.push((key.0, key.1, news));
        }
        found
    }
}

/// Reads to the end, keeping the first [`PROGRAM_OUTPUT_MAX`] bytes.
async fn keep(mut stream: impl AsyncRead + Unpin, kept: &Mutex<Vec<u8>>) {
    let mut buffer = vec![0; READ_SIZE];
    while let Ok(n) = stream.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        let room = PROGRAM_OUTPUT_MAX.saturating_sub(kept.len());
        kept.extend_from_slice(&buffer[..n.min(room)]);
    }
}

async fn collect(mut child: Child, input: Vec<u8>) -> Result<RemoteOutput, String> {
    let stdin = child.stdin.take();
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (out, err) = (Mutex::default(), Mutex::default());
    let feed = async {
        if let Some(mut stdin) = stdin {
            // A program may end without reading its input.
            let _ = stdin.write_all(&input).await;
            let _ = stdin.shutdown().await;
        }
    };
    let mut read = Box::pin(async {
        tokio::join!(
            async {
                if let Some(stream) = stdout {
                    keep(stream, &out).await;
                }
            },
            async {
                if let Some(stream) = stderr {
                    keep(stream, &err).await;
                }
            },
        );
    });
    tokio::pin!(feed);
    let (mut reading, mut feeding) = (true, true);
    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            () = read.as_mut(), if reading => reading = false,
            () = &mut feed, if feeding => feeding = false,
        }
    }
    .map_err(|e| e.to_string())?;
    if reading {
        let _ = tokio::time::timeout(LINGER, read.as_mut()).await;
    }
    drop(read);
    let take = |kept: Mutex<Vec<u8>>| kept.into_inner().unwrap_or_else(PoisonError::into_inner);
    Ok(RemoteOutput {
        exit_code: status.code().map(|code| code as u32),
        stdout: take(out),
        stderr: take(err),
    })
}

/// Passes a stream on as it comes, no faster than the plugin takes it.
async fn pass(
    stream: Option<impl AsyncRead + Unpin>,
    which: OutputStream,
    room: &Arc<Semaphore>,
    tell: &impl Fn(ProgramNews),
) {
    let Some(mut stream) = stream else { return };
    let mut buffer = vec![0; READ_SIZE];
    while let Ok(n) = stream.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        if let Ok(permit) = room.clone().acquire_many_owned(weight(n)).await {
            let data = buffer[..n].to_vec();
            tell(ProgramNews::Output(which, data, Arc::new(permit)));
        }
    }
}

async fn attend(
    mut child: Child,
    mut waiting: tokio::sync::mpsc::UnboundedReceiver<(Vec<u8>, Room)>,
    tell: &impl Fn(ProgramNews),
) -> Result<Option<i32>, String> {
    let stdin = child.stdin.take();
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let room = budget();
    let write = async {
        let Some(mut stdin) = stdin else { return };
        while let Some((data, _room)) = waiting.recv().await {
            if stdin.write_all(&data).await.is_err() || stdin.flush().await.is_err() {
                return;
            }
        }
        let _ = stdin.shutdown().await;
    };
    let read = async {
        tokio::join!(
            pass(stdout, OutputStream::Stdout, &room, tell),
            pass(stderr, OutputStream::Stderr, &room, tell),
        );
    };
    tokio::pin!(write);
    tokio::pin!(read);
    let (mut writing, mut reading) = (true, true);
    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            () = &mut write, if writing => writing = false,
            () = &mut read, if reading => reading = false,
        }
    }
    .map_err(|e| e.to_string())?;
    if reading {
        let _ = tokio::time::timeout(LINGER, read).await;
    }
    Ok(status.code())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shell every system has, to run a line in.
    fn shell(line: &str) -> (PathBuf, ProgramCommand) {
        let (name, flag) = if cfg!(windows) {
            ("cmd", "/c")
        } else {
            ("sh", "-c")
        };
        let path = std::env::var_os("PATH").unwrap();
        (
            hexa_plugin_runtime::find_program(name, &path).unwrap(),
            ProgramCommand {
                program: name.into(),
                args: vec![flag.into(), line.into()],
                env: vec![("HEXA_TEST".into(), "yes".into())],
                ..Default::default()
            },
        )
    }

    fn next(programs: &mut Programs) -> Vec<(String, u32, ProgramNews)> {
        for _ in 0..1000 {
            let news = programs.take_news();
            if !news.is_empty() {
                return news;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no news");
    }

    fn run(line: &str, input: &[u8], timeout: u64) -> Result<RemoteOutput, String> {
        let (path, command) = shell(line);
        let mut programs = Programs::default();
        let timeout = Duration::from_millis(timeout);
        programs.run("p", 1, path, command, input.to_vec(), timeout);
        match next(&mut programs).remove(0).2 {
            ProgramNews::Done(result) => result,
            other => panic!("{other:?}"),
        }
    }

    /// VS Code's `code` and npm's tools are batch files.
    #[cfg(windows)]
    #[test]
    fn a_batch_file_gets_its_arguments_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool.cmd"), "@echo [%1] [%2]\r\n").unwrap();
        let path = hexa_plugin_runtime::find_program("tool", dir.path().as_os_str()).unwrap();
        let mut programs = Programs::default();
        let command = ProgramCommand {
            program: "tool".into(),
            args: vec!["a b & echo no".into(), "%PATH%".into()],
            ..Default::default()
        };
        programs.run("p", 1, path, command, Vec::new(), Duration::from_secs(20));
        let ProgramNews::Done(Ok(output)) = next(&mut programs).remove(0).2 else {
            panic!("it didn't run");
        };
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        let said = said.trim().replace('"', "");
        assert_eq!(said, "[a b & echo no] [%PATH%]");
    }

    #[test]
    fn a_run_gives_its_output_and_exit_code() {
        let test = if cfg!(windows) {
            "%HEXA_TEST%"
        } else {
            "$HEXA_TEST"
        };
        let line = format!("echo {test} && echo no 1>&2 && exit 3");
        let output = run(&line, b"", 20_000).unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "yes");
        assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), "no");
        assert_eq!(output.exit_code, Some(3));
    }

    #[test]
    fn input_reaches_the_program_and_output_is_cut() {
        let input = format!("line{}\n", " more".repeat(50)).repeat(8000);
        let copy = if cfg!(windows) { "findstr line" } else { "cat" };
        let output = run(copy, input.as_bytes(), 9_000).unwrap();
        assert_eq!(output.stdout.len(), PROGRAM_OUTPUT_MAX);
        assert!(output.stdout.starts_with(b"line"));
    }

    const SLEEP: &str = if cfg!(windows) {
        "ping -n 30 127.0.0.1 >nul"
    } else {
        "exec sleep 30"
    };

    #[test]
    fn a_run_stops_at_its_timeout() {
        let started = std::time::Instant::now();
        assert!(run(SLEEP, b"", 300).unwrap_err().contains("300 ms"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// The file grows while the program's own child runs.
    #[test]
    fn stopping_a_program_ends_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ticks");
        // `cmd` doesn't undo the quotes Rust puts around an argument with
        // spaces, so the loop is in a file.
        let ticks = "@for /l %%i in (1,1,30) do @(echo x>>ticks & ping -n 2 127.0.0.1 >nul)";
        std::fs::write(dir.path().join("ticks.cmd"), ticks).unwrap();
        let line = if cfg!(windows) {
            "cmd /c .\\ticks.cmd"
        } else {
            "sh -c 'for i in $(seq 30); do echo x >> ticks; sleep 1; done'; true"
        };
        let (path, mut command) = shell(line);
        command.cwd = Some(dir.path().display().to_string());
        let mut programs = Programs::default();
        programs.start("p", 1, path, command);
        let size = || std::fs::metadata(&file).map_or(0, |m| m.len());
        for _ in 0..500 {
            if size() > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(size() > 0, "it never ran");
        programs.stop("p", 1);
        std::thread::sleep(Duration::from_millis(1500));
        let then = size();
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(size(), then, "it still runs");
    }

    #[test]
    fn a_missing_folder_is_said() {
        let (path, mut command) = shell("exit 0");
        command.cwd = Some(
            if cfg!(windows) {
                "C:\\no\\such"
            } else {
                "/no/such"
            }
            .into(),
        );
        let mut programs = Programs::default();
        programs.start("p", 1, path, command);
        let (_, _, news) = next(&mut programs).remove(0);
        assert!(
            matches!(&news, ProgramNews::Exited(Err(why)) if why.contains("no folder")),
            "{news:?}"
        );
    }

    #[test]
    fn a_started_program_talks_both_ways() {
        let (path, mut command) = shell("");
        // The shell itself reads commands from its input.
        command.args = if cfg!(windows) {
            vec!["/q".into()]
        } else {
            Vec::new()
        };
        let mut programs = Programs::default();
        programs.start("p", 1, path, command);
        assert_eq!(
            programs.write("p", 1, b"echo hi-there\nexit 4\n".to_vec()),
            None
        );
        let mut said = String::new();
        let code = 'end: loop {
            for (_, _, news) in next(&mut programs) {
                match news {
                    ProgramNews::Output(_, data, _) => {
                        said.push_str(&String::from_utf8_lossy(&data))
                    }
                    ProgramNews::Exited(result) => break 'end result.unwrap(),
                    other => panic!("{other:?}"),
                }
            }
        };
        assert!(said.contains("hi-there"), "{said}");
        assert_eq!(code, Some(4));
        assert!(!programs.busy());
    }

    #[test]
    fn a_stopped_program_says_nothing_more() {
        let (path, command) = shell(SLEEP);
        let mut programs = Programs::default();
        programs.start("p", 1, path, command);
        assert_eq!(programs.running("p", None), [(1, false)]);
        assert!(programs.stop("p", 1));
        assert!(!programs.stop("p", 1));
        std::thread::sleep(Duration::from_millis(200));
        assert!(programs.take_news().is_empty());
    }
}
