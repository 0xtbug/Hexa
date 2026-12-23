//! Making the events a plugin gets, from Hexa's own types.

use anyhow::Result;

use super::effect::{
    FetchResponse, MenuPick, OutputStream, SavedHostInfo, SocketData, SyncSummary,
};
use super::{Event, ThemeColors, bindings, host};
use crate::{ForwardInfo, Line, RemoteOutput, SessionInfo, SftpKind, SftpReply, SnippetInfo};

/// The answer to `terminal.intercept`.
pub fn intercept_done_event(request: u32, result: Result<(), String>) -> Event {
    Event::InterceptDone((request, result))
}

/// The line changed as the user typed.
pub fn line_changed_event(line: Line) -> Event {
    Event::LineChanged(host::line(line))
}

/// The user pressed Enter; the plugin answers with `id`.
pub fn line_entered_event(id: u32, line: Line) -> Event {
    Event::LineEntered((id, host::line(line)))
}

/// The answer to `programs.run`.
pub fn program_done_event(id: u32, result: Result<RemoteOutput, String>) -> Event {
    Event::ProgramDone((id, result.map(host::output)))
}

pub fn program_output_event(id: u32, stream: OutputStream, data: Vec<u8>) -> Event {
    use bindings::hexa::plugin::programs::OutputStream as Wit;
    let stream = match stream {
        OutputStream::Stdout => Wit::Stdout,
        OutputStream::Stderr => Wit::Stderr,
    };
    Event::ProgramOutput((id, stream, data))
}

/// A started program ended with this exit code, or couldn't start.
pub fn program_exited_event(id: u32, result: Result<Option<i32>, String>) -> Event {
    Event::ProgramExited((id, result))
}

/// The answer to `terminals.open`: the session's id.
pub fn terminal_opened_event(request: u32, result: Result<u64, String>) -> Event {
    Event::TerminalOpened((request, result))
}

pub fn terminal_input_event(session: u64, data: Vec<u8>) -> Event {
    Event::TerminalInput((session, data))
}

/// The answer to `clipboard.read`.
pub fn clipboard_read_event(request: u32, result: Result<String, String>) -> Event {
    Event::ClipboardRead((request, result))
}

/// A menu item was picked.
pub fn menu_picked_event(pick: MenuPick) -> Event {
    Event::MenuPicked(host::menu_pick(pick))
}

/// The answer to `sessions.open`: the new session's id.
pub fn session_open_done_event(request: u32, result: Result<u64, String>) -> Event {
    Event::SessionOpenDone((request, result))
}

/// The answer to `sessions.close`.
pub fn session_close_done_event(request: u32, result: Result<(), String>) -> Event {
    Event::SessionCloseDone((request, result))
}

/// The answer to `hosts.create`, `update` and `remove`: the host's id.
pub fn host_edited_event(request: u32, result: Result<u64, String>) -> Event {
    Event::HostEdited((request, result))
}

/// The answer to `sockets.connect`.
pub fn socket_opened_event(socket: u32, result: Result<(), String>) -> Event {
    Event::SocketOpened((socket, result))
}

pub fn socket_data_event(socket: u32, data: SocketData) -> Event {
    use bindings::hexa::plugin::sockets::Data;
    let data = match data {
        SocketData::Text(text) => Data::Text(text),
        SocketData::Binary(bytes) => Data::Binary(bytes),
    };
    Event::SocketData((socket, data))
}

/// The socket closed; `why` when it wasn't a normal close.
pub fn socket_closed_event(socket: u32, why: Option<String>) -> Event {
    Event::SocketClosed((socket, why))
}

/// A message from the plugin `sender`.
pub fn message_event(sender: String, topic: String, data: Vec<u8>) -> Event {
    use bindings::hexa::plugin::messages::Message;
    Event::MessageReceived(Message {
        sender,
        topic,
        data,
    })
}

/// `session-activated`: the active session changed (`None`: none is).
pub fn session_activated_event(session: Option<&SessionInfo>) -> Event {
    Event::SessionActivated(session.map(host::session))
}

pub fn session_opened_event(session: &SessionInfo) -> Event {
    Event::SessionOpened(host::session(session))
}

pub(super) fn event_name(event: &Event) -> &'static str {
    match event {
        Event::Timer(_) => "timer",
        Event::SessionActivated(_) => "session-activated",
        Event::SessionOpened(_) => "session-opened",
        Event::SessionClosed(_) => "session-closed",
        Event::ExecDone(_) => "exec-done",
        Event::Click(_) => "click",
        Event::InputChanged(_) => "input-changed",
        Event::Toggled(_) => "toggled",
        Event::StatusClicked(_) => "status-clicked",
        Event::Confirmed(_) => "confirmed",
        Event::Prompted(_) => "prompted",
        Event::WatchDone(_) => "watch-done",
        Event::TerminalOutput(_) => "terminal-output",
        Event::PasswordSent(_) => "password-sent",
        Event::Synced(_) => "synced",
        Event::InputSent(_) => "input-sent",
        Event::HostsListed(_) => "hosts-listed",
        Event::HttpDone(_) => "http-done",
        Event::FilePicked(_) => "file-picked",
        Event::FileSaved(_) => "file-saved",
        Event::Credential(_) => "credential",
        Event::SessionFailed(_) => "session-failed",
        Event::HostSelected(_) => "host-selected",
        Event::ThemeChanged(_) => "theme-changed",
        Event::SftpListed(_) => "sftp-listed",
        Event::SftpStatDone(_) => "sftp-stat-done",
        Event::SftpReadDone(_) => "sftp-read-done",
        Event::SftpDone(_) => "sftp-done",
        Event::ForwardsListed(_) => "forwards-listed",
        Event::ForwardDone(_) => "forward-done",
        Event::ForwardCreated(_) => "forward-created",
        Event::SnippetsListed(_) => "snippets-listed",
        Event::SnippetSaved(_) => "snippet-saved",
        Event::SnippetRemoved(_) => "snippet-removed",
        Event::MenuPicked(_) => "menu-picked",
        Event::TabClosed(_) => "tab-closed",
        Event::SessionOpenDone(_) => "session-open-done",
        Event::SessionCloseDone(_) => "session-close-done",
        Event::HostEdited(_) => "host-edited",
        Event::SocketOpened(_) => "socket-opened",
        Event::SocketData(_) => "socket-data",
        Event::SocketClosed(_) => "socket-closed",
        Event::MessageReceived(_) => "message-received",
        Event::InterceptDone(_) => "intercept-done",
        Event::LineChanged(_) => "line-changed",
        Event::LineEntered(_) => "line-entered",
        Event::ProgramDone(_) => "program-done",
        Event::ProgramOutput(_) => "program-output",
        Event::ProgramExited(_) => "program-exited",
        Event::TerminalOpened(_) => "terminal-opened",
        Event::TerminalInput(_) => "terminal-input",
        Event::TerminalResized(_) => "terminal-resized",
        Event::TerminalClosed(_) => "terminal-closed",
        Event::ClipboardRead(_) => "clipboard-read",
        Event::Copied(_) => "copied",
    }
}

/// The event that tells a plugin how its `remote.exec` request ended.
pub fn exec_done_event(request: u32, result: Result<RemoteOutput, String>) -> Event {
    Event::ExecDone((request, result.map(host::output)))
}

/// The answer to `terminal.watch`.
pub fn watch_done_event(request: u32, result: Result<(), String>) -> Event {
    Event::WatchDone((request, result))
}

/// A batch of a watched session's output.
pub fn terminal_output_event(session: u64, text: String) -> Event {
    Event::TerminalOutput((session, text))
}

/// The answer to `terminal.send-password`.
pub fn password_sent_event(request: u32, result: Result<(), String>) -> Event {
    Event::PasswordSent((request, result))
}

/// The answer to `terminal.send-input`.
pub fn input_sent_event(request: u32, result: Result<(), String>) -> Event {
    Event::InputSent((request, result))
}

/// The answer to `hosts.list`.
pub fn hosts_listed_event(request: u32, result: Result<Vec<SavedHostInfo>, String>) -> Event {
    use bindings::hexa::plugin::hosts::SavedHost;
    let result = result.map(|hosts| {
        hosts
            .into_iter()
            .map(|h| SavedHost {
                id: h.id,
                label: h.label,
                address: h.address,
                port: h.port,
                username: h.username,
                group: h.group,
                tags: h.tags,
            })
            .collect()
    });
    Event::HostsListed((request, result))
}

/// The answer to `http.fetch`.
pub fn http_done_event(request: u32, result: Result<FetchResponse, String>) -> Event {
    use bindings::hexa::plugin::http::Response;
    let result = result.map(|r| Response {
        status: r.status,
        headers: r.headers,
        body: r.body,
    });
    Event::HttpDone((request, result))
}

/// The answer to `files.pick-open`: the file's name and bytes.
pub fn file_picked_event(request: u32, result: Result<(String, Vec<u8>), String>) -> Event {
    use bindings::hexa::plugin::files::Picked;
    Event::FilePicked((request, result.map(|(name, data)| Picked { name, data })))
}

/// The answer to `files.pick-save`: the chosen file's name.
pub fn file_saved_event(request: u32, result: Result<String, String>) -> Event {
    Event::FileSaved((request, result))
}

/// The answer to `secrets.request-password`. The password is copied into
/// the plugin; the caller's copy should be zeroized.
pub fn credential_event(request: u32, result: Result<(String, &str), String>) -> Event {
    use bindings::hexa::plugin::secrets::Credential;
    let result = result.map(|(username, password)| Credential {
        username,
        password: password.to_string(),
    });
    Event::Credential((request, result))
}

/// The answer to `hosts.sync`.
pub fn synced_event(request: u32, result: Result<SyncSummary, String>) -> Event {
    use bindings::hexa::plugin::hosts::Summary;
    Event::Synced((
        request,
        result.map(|s| Summary {
            added: s.added,
            updated: s.updated,
            removed: s.removed,
        }),
    ))
}

/// A session couldn't connect or lost its connection.
pub fn session_failed_event(session: u64, reason: String) -> Event {
    Event::SessionFailed((session, reason))
}

pub fn theme_changed_event(colors: ThemeColors) -> Event {
    Event::ThemeChanged(colors)
}

/// The answer to an `sftp` call of this `kind`.
pub fn sftp_event(request: u32, kind: SftpKind, result: Result<SftpReply, String>) -> Event {
    // An answer of the wrong shape would be a bug in the host; the plugin
    // still gets one.
    let odd = || "Hexa gave an unexpected answer".to_string();
    match kind {
        SftpKind::List => Event::SftpListed((
            request,
            result.and_then(|reply| match reply {
                SftpReply::Entries(entries) => {
                    Ok(entries.into_iter().map(host::sftp_entry).collect())
                }
                _ => Err(odd()),
            }),
        )),
        SftpKind::Stat => Event::SftpStatDone((
            request,
            result.and_then(|reply| match reply {
                SftpReply::Entry(entry) => Ok(host::sftp_entry(entry)),
                _ => Err(odd()),
            }),
        )),
        SftpKind::Read => Event::SftpReadDone((
            request,
            result.and_then(|reply| match reply {
                SftpReply::Data(data) => Ok(data),
                _ => Err(odd()),
            }),
        )),
        SftpKind::Change => Event::SftpDone((request, result.map(|_| ()))),
    }
}

/// The answer to `forwards.list`.
pub fn forwards_listed_event(request: u32, result: Result<Vec<ForwardInfo>, String>) -> Event {
    let result = result.map(|rules| rules.into_iter().map(host::forward_rule).collect());
    Event::ForwardsListed((request, result))
}

/// The answer to `forwards.start` and `forwards.stop`.
pub fn forward_done_event(request: u32, result: Result<(), String>) -> Event {
    Event::ForwardDone((request, result))
}

/// The answer to `forwards.create`: the new rule's id.
pub fn forward_created_event(request: u32, result: Result<u64, String>) -> Event {
    Event::ForwardCreated((request, result))
}

/// The answer to `snippets.list`.
pub fn snippets_listed_event(request: u32, result: Result<Vec<SnippetInfo>, String>) -> Event {
    let result = result.map(|list| list.into_iter().map(host::snippet).collect());
    Event::SnippetsListed((request, result))
}

/// The answer to `snippets.save`: the snippet's id.
pub fn snippet_saved_event(request: u32, result: Result<u64, String>) -> Event {
    Event::SnippetSaved((request, result))
}

/// The answer to `snippets.remove`.
pub fn snippet_removed_event(request: u32, result: Result<(), String>) -> Event {
    Event::SnippetRemoved((request, result))
}
