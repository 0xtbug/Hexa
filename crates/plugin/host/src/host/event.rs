//! What the plugin host asks of the window.

use std::path::PathBuf;

use hexa_plugin_runtime::{Backdrop, HostEdit, Level, LineAnswer, SessionKind, SyncSummary};
use hexa_store::ForwardRule;

use super::{HostField, TerminalStart};
use crate::exec::{Capability, GrantKey};

/// What the host tells the window.
#[derive(Clone, Debug)]
pub enum PluginHostEvent {
    /// Show a notification.
    Notify(Level, String),
    /// Ask the user yes or no; answer with [`super::PluginHost::answer_confirm`].
    Confirm {
        plugin_id: String,
        plugin_name: String,
        id: u32,
        title: String,
        text: String,
    },
    /// Ask the user for a line of text; answer with
    /// [`super::PluginHost::answer_prompt`].
    Prompt {
        plugin_id: String,
        plugin_name: String,
        id: u32,
        title: String,
        label: String,
        default: String,
    },
    /// Ask whether the plugin may use `capability` on a server; answer
    /// with [`super::PluginHost::answer_host`].
    ApproveHost {
        plugin_id: String,
        plugin_name: String,
        host_label: String,
        key: GrantKey,
        capability: Capability,
        /// What the session is: a local shell or serial port gets its own
        /// warning, and only "once".
        kind: SessionKind,
    },
    /// A plugin with `network-ask` wants a server the user hasn't answered
    /// for; answer with [`super::PluginHost::answer_server`].
    ApproveServer {
        plugin_id: String,
        plugin_name: String,
        /// `host:port`.
        origin: String,
        /// The SHA-256 of the server's certificate, `AB:CD:…`; empty for a
        /// connection without encryption, whose origin starts with
        /// `tcp://`.
        fingerprint: String,
    },
    /// Type the session's login password at its prompt; answer with
    /// [`super::PluginHost::answer_password`]. Only sent for a watched session.
    SendPassword {
        plugin_id: String,
        request: u32,
        session: u64,
    },
    /// A plugin's `hosts.sync` changed the host list: tell the user and
    /// show the new hosts. The host already answered the plugin.
    HostsSynced {
        plugin_name: String,
        summary: SyncSummary,
    },
    /// A plugin set the window backdrop: save it as the user's setting and
    /// apply it to every window. `opacity` is already checked.
    SetBackdrop {
        plugin_name: String,
        backdrop: Backdrop,
        opacity: f32,
    },
    /// Type `text` into the session; answer with
    /// [`super::PluginHost::answer_input`]. Sent once the user allowed the host.
    SendInput {
        plugin_id: String,
        request: u32,
        session: u64,
        text: String,
    },
    /// Show the open dialog; answer with [`super::PluginHost::answer_pick_open`].
    PickOpen {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        title: String,
    },
    /// Show the save dialog for `data`; answer with
    /// [`super::PluginHost::answer_pick_save`].
    PickSave {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        name: String,
        data: Vec<u8>,
    },
    /// The catalog package for `id` was downloaded and checked; the
    /// Plugins page that asked for it installs it from `path`.
    PackageReady { id: String, path: PathBuf },
    /// Ask the user whether the plugin may have this saved host's
    /// password; answer with [`super::PluginHost::answer_credential`].
    RequestPassword {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        host_id: i64,
        host_label: String,
        reason: String,
    },
    /// Start or stop a saved rule. The window that can do it takes the
    /// request with [`super::PluginHost::take_switch`] and answers with
    /// [`super::PluginHost::answer_switch`]; if none does, the host answers.
    SwitchForward {
        plugin_id: String,
        request: u32,
        rule: ForwardRule,
        on: bool,
    },
    /// A plugin asked how the forwards are doing: every window reports its
    /// own with [`super::PluginHost::report_forwards`] while it handles this.
    ReportForwards,
    /// A plugin added, changed or removed snippets: show them.
    SnippetsChanged,
    /// Ask the user whether to save a rule a plugin suggests; answer with
    /// [`super::PluginHost::answer_new_forward`].
    ConfirmForward {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        host_label: String,
        rule: ForwardRule,
    },
    /// Show one of the plugin's tabs in the window in front.
    OpenTab { plugin_id: String, tab: String },
    /// Open a terminal on a saved host. The window that does it takes the
    /// request with [`super::PluginHost::take_open`] and answers with
    /// [`super::PluginHost::answer_open`].
    OpenSession {
        plugin_id: String,
        request: u32,
        host_id: i64,
    },
    /// Close this session; the plugin already has its answer.
    CloseSession { session: u64 },
    /// Ask the user about a change to a saved host; answer with
    /// [`super::PluginHost::answer_host_edit`].
    ConfirmHostEdit {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        host_label: String,
        edit: HostEdit,
        /// What changes; empty when the host is deleted.
        fields: Vec<HostField>,
        /// The host's saved login would go to another server.
        sends_login: bool,
    },
    /// A plugin changed the saved hosts: show them as they are now.
    HostsChanged,
    /// Ask whether the plugin may run this program; answer with
    /// [`super::PluginHost::answer_program`].
    ApproveProgram {
        plugin_id: String,
        plugin_name: String,
        program: String,
        /// The file that would run.
        path: String,
    },
    /// Open a terminal tab. The window that does it takes the request with
    /// [`super::PluginHost::take_terminal`] and answers with
    /// [`super::PluginHost::answer_terminal`].
    OpenTerminal {
        plugin_id: String,
        plugin_name: String,
        request: u32,
        title: String,
        start: TerminalStart,
    },
    /// Output for a terminal the plugin draws.
    TerminalData { session: u64, data: Vec<u8> },
    /// That terminal ended; its tab stays and shows the message.
    TerminalFinish {
        session: u64,
        message: Option<String>,
    },
    /// What to do with the line the terminal numbered `line`.
    LineAnswer {
        session: u64,
        line: u32,
        answer: LineAnswer,
    },
    /// Show a completion after the session's cursor, or remove it.
    Suggest { session: u64, text: Option<String> },
    /// Show the SFTP tabs' folders again.
    ReloadFiles,
    /// The look, icons or pages plugins want changed: apply
    /// [`super::PluginHost::look`] and the rest again.
    CustomChanged,
}
