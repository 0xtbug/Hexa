//! What a plugin asked for, as data the UI carries out.

use std::path::PathBuf;

use super::{Level, Particles, Sprite};
use crate::{
    FilePick, Highlight, HostEdit, LineAnswer, Look, MenuItem, MenuPlace, NewForward, PageChanges,
    Panel, ProgramCommand, SftpOp, SnippetDraft, SocketTarget, StatusItem, TerminalSource,
};

/// An `http.fetch` request, checked: an allowed https URL, a known method,
/// a body within [`crate::HTTP_BODY_MAX`].
#[derive(Clone, Debug, PartialEq)]
pub struct Fetch {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// `host:port` when the server isn't on the manifest's list and the
    /// user has to approve it (`network-ask`).
    pub origin: Option<String>,
    /// The public key the server must have, as curl's `sha256//` pin; set
    /// by Hexa for a server the user approved.
    pub pin: Option<String>,
}

/// What an `http.fetch` got back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FetchResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A saved host as `hosts.list` gives it: no credentials.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedHostInfo {
    pub id: u64,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
    pub group: Option<String>,
    pub tags: Vec<String>,
}

/// A host a plugin lists in `hosts.sync`, after its fields were cut to the
/// host form's limits.
#[derive(Clone, Debug, PartialEq)]
pub struct HostEntry {
    /// Stable within the group; matches entries between syncs.
    pub key: String,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: Option<String>,
    pub tags: Vec<String>,
}

/// What goes through a socket, either way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketData {
    /// WebSocket only.
    Text(String),
    Binary(Vec<u8>),
}

impl SocketData {
    pub fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Binary(bytes) => bytes.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A picked menu item, and what it was picked on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuPick {
    pub id: String,
    pub place: MenuPlace,
    pub host: Option<u64>,
    pub session: Option<u64>,
    /// For the SFTP menu, what it was picked on.
    pub files: Vec<FilePick>,
}

/// Which stream a program wrote to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// What a `hosts.sync` changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
}

/// A palette command a plugin registered.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSpec {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    /// The suggested shortcut, checked by [`crate::plugin_shortcut`].
    pub shortcut: Option<String>,
}

/// A decorations call, applied by the UI's decoration layer.
#[derive(Clone, Debug, PartialEq)]
pub enum DecorChange {
    StartParticles(Particles),
    Spawn {
        id: u32,
        sprite: Sprite,
        x: f32,
        y: f32,
    },
    Play {
        id: u32,
        frames: Vec<u32>,
        fps: u32,
    },
    MoveTo {
        id: u32,
        x: f32,
        y: f32,
        speed: f32,
    },
    Remove(u32),
    Clear,
}

/// Something a plugin asked the host to do, collected during a call.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Notify(Level, String),
    Command(CommandSpec),
    /// Store (or with `None`, remove) a value; the UI persists it.
    KvSet(String, Option<Vec<u8>>),
    Decor(DecorChange),
    /// Set (or with `None`, remove) the status item in a slot (0 to 2).
    Status(u8, Option<StatusItem>),
    /// Set (or with `None`, remove) the plugin's panel with this id.
    Panel(String, Option<Panel>),
    /// Ask yes or no; answered with `Event::Confirmed(id, …)`.
    Confirm {
        id: u32,
        title: String,
        text: String,
    },
    /// Ask for a line of text; answered with `Event::Prompted(id, …)`.
    Prompt {
        id: u32,
        title: String,
        label: String,
        default: String,
    },
    /// Run a command on an SSH session; answered with `Event::ExecDone`
    /// (see [`exec_done_event`]).
    Exec {
        request: u32,
        session: u64,
        command: String,
        timeout_ms: u32,
    },
    /// Start sending a session's output; answered with `watch-done` (see
    /// [`watch_done_event`]) once the user approved the host.
    Watch {
        request: u32,
        session: u64,
    },
    Unwatch {
        session: u64,
    },
    /// Type the session's login password if a prompt is showing; answered
    /// with `password-sent`. Names the session only: the plugin never holds
    /// the password.
    SendPassword {
        request: u32,
        session: u64,
    },
    /// Make the plugin's group `group` hold exactly `entries`; answered
    /// with `synced`.
    SyncHosts {
        request: u32,
        group: String,
        via: Option<u64>,
        entries: Vec<HostEntry>,
    },
    /// Set every window's backdrop, saved as the user's setting. `opacity`
    /// is already checked and raised to [`crate::MIN_OPACITY`].
    SetBackdrop {
        backdrop: crate::Backdrop,
        opacity: f32,
    },
    /// Type `text` into a session once the host is approved; answered with
    /// `input-sent`.
    SendInput {
        request: u32,
        session: u64,
        text: String,
    },
    /// List saved hosts; answered with `hosts-listed`.
    ListHosts {
        request: u32,
    },
    /// Send an HTTP request; answered with `http-done`.
    Fetch {
        request: u32,
        fetch: Fetch,
    },
    /// Show the open dialog; answered with `file-picked`.
    PickOpen {
        request: u32,
        title: String,
    },
    /// Show the save dialog for `data`; answered with `file-saved`.
    PickSave {
        request: u32,
        name: String,
        data: Vec<u8>,
    },
    /// Ask the user for a saved host's password; answered with
    /// `credential`.
    RequestPassword {
        request: u32,
        host: u64,
        reason: String,
    },
    /// Work on files of the session's server once the host is approved;
    /// answered with [`sftp_event`].
    Sftp {
        request: u32,
        session: u64,
        op: SftpOp,
    },
    /// List the forwarding rules; answered with `forwards-listed`.
    ListForwards {
        request: u32,
    },
    /// Start or stop a saved rule once its host is approved; answered with
    /// `forward-done`.
    SwitchForward {
        request: u32,
        rule: u64,
        on: bool,
    },
    /// Save a rule if the user confirms it; answered with
    /// `forward-created`.
    CreateForward {
        request: u32,
        rule: NewForward,
    },
    /// List snippets; answered with `snippets-listed`.
    ListSnippets {
        request: u32,
    },
    /// Answered with `snippet-saved`.
    SaveSnippet {
        request: u32,
        draft: SnippetDraft,
    },
    /// Answered with `snippet-removed`.
    RemoveSnippet {
        request: u32,
        id: u64,
    },
    /// Set (or with `None`, remove) the plugin's tab with this id.
    Tab(String, Option<Panel>),
    /// Show the tab and bring it to the front.
    OpenTab(String),
    /// Replaces the plugin's menu items and toolbar buttons.
    Menu(Vec<MenuItem>),
    /// Replaces what the plugin marks in terminals.
    Highlights(Vec<Highlight>),
    /// Open a terminal on a saved host once it is approved; answered with
    /// `session-open-done`.
    OpenSession {
        request: u32,
        host: u64,
    },
    /// Answered with `session-close-done`.
    CloseSession {
        request: u32,
        session: u64,
    },
    /// Change a saved host if the user says yes; answered with
    /// `host-edited`.
    EditHost {
        request: u32,
        edit: HostEdit,
    },
    /// Connect; answered with `socket-opened`.
    SocketConnect {
        socket: u32,
        target: SocketTarget,
    },
    SocketSend {
        socket: u32,
        data: SocketData,
    },
    SocketClose {
        socket: u32,
    },
    /// To one plugin, or with `None` to all of them.
    Message {
        to: Option<String>,
        topic: String,
        data: Vec<u8>,
    },
    /// See the user's lines on this session before they are sent, once the
    /// host is approved; answered with `intercept-done`.
    Intercept {
        request: u32,
        session: u64,
    },
    StopIntercept {
        session: u64,
    },
    /// What to do with the line asked about as `id`.
    AnswerLine {
        id: u32,
        answer: LineAnswer,
    },
    /// Show (or with `None`, remove) a completion after the cursor.
    Suggest {
        session: u64,
        text: Option<String>,
    },
    /// Run a program to its end; answered with `program-done`.
    RunProgram {
        id: u32,
        command: ProgramCommand,
        input: Vec<u8>,
        timeout_ms: u32,
    },
    /// Start a program that keeps running; ends with `program-exited`.
    StartProgram {
        id: u32,
        command: ProgramCommand,
    },
    ProgramWrite {
        id: u32,
        data: Vec<u8>,
    },
    ProgramCloseInput {
        id: u32,
    },
    ProgramStop {
        id: u32,
    },
    /// Open a terminal tab; answered with `terminal-opened`.
    OpenTerminal {
        request: u32,
        title: String,
        source: TerminalSource,
    },
    TerminalWrite {
        session: u64,
        data: Vec<u8>,
    },
    TerminalFinish {
        session: u64,
        message: Option<String>,
    },
    ClipboardWrite(String),
    /// Answered with `clipboard-read`.
    ClipboardRead {
        request: u32,
    },
    /// Restyle Hexa, or with `None` go back.
    Look(Option<Box<Look>>),
    /// Replaces the plugin's icons: Lucide names and SVG files.
    Icons(Vec<(String, PathBuf)>),
    /// Replaces what the plugin changes about the pages.
    Pages(PageChanges),
    /// Show the SFTP tab's folders again.
    ReloadFiles,
}
