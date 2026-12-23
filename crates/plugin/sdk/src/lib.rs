//! The Rust SDK for Hexa plugins (plugin API 0.9). Implement [`Plugin`] for
//! a type and pass it to [`export_plugin!`]; the host APIs are in [`host`],
//! [`commands`], [`storage`], [`decorations`], [`timers`], [`sessions`],
//! [`local`], [`remote`], [`sftp`], [`forwards`], [`snippets`],
//! [`sockets`], [`messages`], [`terminals`], [`programs`], [`clipboard`],
//! [`appearance`], [`pages`] and [`ui`].
//! Build with `cargo hexa build`, or
//! `cargo build --release --target wasm32-wasip2`.

#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../runtime/wit/v0.9",
        world: "plugin",
        pub_export_macro: true,
        export_macro_name: "__hexa_export_bindings",
        default_bindings_module: "hexa_plugin_sdk::bindings",
    });
}

pub mod requests;
pub mod ui;

pub use bindings::WorldState;
pub use bindings::hexa::plugin::events::Event;
pub use bindings::hexa::plugin::{
    appearance, clipboard, commands, decorations, files, forwards, host, hosts, http, local,
    messages, pages, programs, remote, secrets, sessions, sftp, snippets, sockets, storage,
    terminal, terminals, theme, timers, types,
};
pub use types::Level;

/// A plugin's entry points. Every method has a default, so a plugin only
/// writes the ones it needs.
pub trait Plugin {
    /// Runs once after Hexa loads the plugin: register commands, start
    /// timers and set status items here.
    fn init() -> Result<(), String> {
        Ok(())
    }

    /// One of this plugin's commands was picked in the palette.
    fn run_command(id: String) -> Result<(), String> {
        Err(format!("unknown command {id}"))
    }

    /// About 10 times a second, only while the plugin has decorations.
    fn tick(state: WorldState) {
        let _ = state;
    }

    /// Every event, before the method for its kind; for logging.
    fn on_any_event(event: &Event) {
        let _ = event;
    }

    /// A timer from [`timers`] fired.
    fn on_timer(id: u32) {
        let _ = id;
    }

    /// The session in front changed; `None` when no session is.
    fn on_session_activated(session: Option<sessions::Session>) {
        let _ = session;
    }

    /// A session was opened, connected or not yet.
    fn on_session_opened(session: sessions::Session) {
        let _ = session;
    }

    /// A session was closed; its id is never used again.
    fn on_session_closed(id: u64) {
        let _ = id;
    }

    /// A [`remote::exec`] request ended. Match `request` to what you asked
    /// with [`requests::Pending`].
    fn on_exec_done(request: u32, result: Result<remote::Output, String>) {
        let _ = (request, result);
    }

    /// A button, or a row of a list or table, was clicked.
    fn on_click(id: String) {
        let _ = id;
    }

    /// A field's text changed, or a dropdown's choice was picked.
    fn on_input(id: String, value: String) {
        let _ = (id, value);
    }

    /// A toggle was switched.
    fn on_toggle(id: String, on: bool) {
        let _ = (id, on);
    }

    /// A status item was clicked. The panel it names opens by itself.
    fn on_status_clicked(slot: u8) {
        let _ = slot;
    }

    /// The answer to [`ui::confirm`].
    fn on_confirmed(id: u32, yes: bool) {
        let _ = (id, yes);
    }

    /// The answer to [`ui::prompt`]; `None` when it was cancelled.
    fn on_prompted(id: u32, value: Option<String>) {
        let _ = (id, value);
    }

    /// The answer to [`terminal::watch`]: an error when the user said no.
    fn on_watch_done(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// Text a watched terminal showed, at most every 100 ms, without
    /// escape sequences.
    fn on_terminal_output(session: u64, text: String) {
        let _ = (session, text);
    }

    /// The answer to [`terminal::send_password`].
    fn on_password_sent(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// The answer to [`hosts::sync`].
    fn on_synced(request: u32, result: Result<hosts::Summary, String>) {
        let _ = (request, result);
    }

    /// The answer to [`terminal::send_input`]: an error when the user said
    /// no or the session closed.
    fn on_input_sent(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// The answer to [`hosts::list`].
    fn on_hosts_listed(request: u32, result: Result<Vec<hosts::SavedHost>, String>) {
        let _ = (request, result);
    }

    /// The answer to [`http::fetch`].
    fn on_http_done(request: u32, result: Result<http::Response, String>) {
        let _ = (request, result);
    }

    /// The answer to [`files::pick_open`]: an error when the user cancelled.
    fn on_file_picked(request: u32, result: Result<files::Picked, String>) {
        let _ = (request, result);
    }

    /// The answer to [`files::pick_save`]: the file's name.
    fn on_file_saved(request: u32, result: Result<String, String>) {
        let _ = (request, result);
    }

    /// The answer to [`secrets::request_password`]. Keep the password only
    /// as long as you need it.
    fn on_credential(request: u32, result: Result<secrets::Credential, String>) {
        let _ = (request, result);
    }

    /// A session couldn't connect or lost its connection.
    fn on_session_failed(id: u64, reason: String) {
        let _ = (id, reason);
    }

    /// The saved host picked on the Hosts page (`hosts.read`).
    fn on_host_selected(host: Option<u64>) {
        let _ = host;
    }

    /// The window's colors: once after the plugin starts, then on every
    /// change.
    fn on_theme_changed(colors: theme::Colors) {
        let _ = colors;
    }

    /// The answer to [`sftp::list`].
    fn on_sftp_listed(request: u32, result: Result<Vec<sftp::Entry>, String>) {
        let _ = (request, result);
    }

    /// The answer to [`sftp::stat`].
    fn on_sftp_stat(request: u32, result: Result<sftp::Entry, String>) {
        let _ = (request, result);
    }

    /// The answer to [`sftp::read`].
    fn on_sftp_read(request: u32, result: Result<Vec<u8>, String>) {
        let _ = (request, result);
    }

    /// The answer to the [`sftp`] calls that change something.
    fn on_sftp_done(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// The answer to [`forwards::list`].
    fn on_forwards_listed(request: u32, result: Result<Vec<forwards::Rule>, String>) {
        let _ = (request, result);
    }

    /// The answer to [`forwards::start`] and [`forwards::stop`].
    fn on_forward_done(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// The answer to [`forwards::create`]: the new rule's id.
    fn on_forward_created(request: u32, result: Result<u64, String>) {
        let _ = (request, result);
    }

    /// The answer to [`snippets::list`].
    fn on_snippets_listed(request: u32, result: Result<Vec<snippets::Snippet>, String>) {
        let _ = (request, result);
    }

    /// The answer to [`snippets::save`]: the snippet's id.
    fn on_snippet_saved(request: u32, result: Result<u64, String>) {
        let _ = (request, result);
    }

    /// The answer to [`snippets::remove`].
    fn on_snippet_removed(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// An item from [`ui::set_menu`] was picked.
    fn on_menu_picked(pick: ui::MenuPick) {
        let _ = pick;
    }

    /// The user closed the plugin's tab with this id. [`ui::open_tab`]
    /// shows it again.
    fn on_tab_closed(id: String) {
        let _ = id;
    }

    /// The answer to [`sessions::open`]: the new session's id.
    fn on_session_open_done(request: u32, result: Result<u64, String>) {
        let _ = (request, result);
    }

    /// The answer to [`sessions::close`].
    fn on_session_close_done(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// The answer to [`hosts::create`], [`hosts::update`] and
    /// [`hosts::remove`]: the host's id, or an error when the user said no.
    fn on_host_edited(request: u32, result: Result<u64, String>) {
        let _ = (request, result);
    }

    /// The answer to [`sockets::connect`].
    fn on_socket_opened(socket: u32, result: Result<(), String>) {
        let _ = (socket, result);
    }

    /// Something arrived on an open socket.
    fn on_socket_data(socket: u32, data: sockets::Data) {
        let _ = (socket, data);
    }

    /// The socket closed; `reason` when it wasn't a normal close.
    fn on_socket_closed(socket: u32, reason: Option<String>) {
        let _ = (socket, reason);
    }

    /// Another plugin sent a message.
    fn on_message(message: messages::Message) {
        let _ = message;
    }

    /// The answer to [`terminal::intercept`]: an error when the user said
    /// no.
    fn on_intercept_done(request: u32, result: Result<(), String>) {
        let _ = (request, result);
    }

    /// The line in an intercepted session changed as the user typed.
    fn on_line_changed(line: terminal::Line) {
        let _ = line;
    }

    /// The user pressed Enter in an intercepted session. The answer is
    /// sent at once; return [`terminal::LineAnswer::Hold`] to answer later
    /// with [`terminal::answer_line`] and `id`.
    fn on_line_entered(id: u32, line: terminal::Line) -> terminal::LineAnswer {
        let _ = (id, line);
        terminal::LineAnswer::Send
    }

    /// The answer to [`programs::run`].
    fn on_program_done(id: u32, result: Result<remote::Output, String>) {
        let _ = (id, result);
    }

    /// A program from [`programs::start`] wrote something.
    fn on_program_output(id: u32, stream: programs::OutputStream, data: Vec<u8>) {
        let _ = (id, stream, data);
    }

    /// A program from [`programs::start`] ended, with its exit code if it
    /// has one, or couldn't start.
    fn on_program_exited(id: u32, result: Result<Option<i32>, String>) {
        let _ = (id, result);
    }

    /// The answer to [`terminals::open`]: the session's id.
    fn on_terminal_opened(request: u32, result: Result<u64, String>) {
        let _ = (request, result);
    }

    /// What the user typed into a terminal this plugin draws.
    fn on_terminal_input(session: u64, data: Vec<u8>) {
        let _ = (session, data);
    }

    /// That terminal's size, once it shows and then on every change.
    fn on_terminal_resized(session: u64, columns: u16, rows: u16) {
        let _ = (session, columns, rows);
    }

    /// A terminal this plugin opened was closed.
    fn on_terminal_closed(session: u64) {
        let _ = session;
    }

    /// The answer to [`clipboard::read`].
    fn on_clipboard_read(request: u32, result: Result<String, String>) {
        let _ = (request, result);
    }

    /// The user copied text from a terminal (`clipboard.read`).
    fn on_copied(text: String) {
        let _ = text;
    }
}

/// Calls the [`Plugin`] method for `event`. Used by [`export_plugin!`].
#[doc(hidden)]
pub fn dispatch<P: Plugin>(event: Event) {
    P::on_any_event(&event);
    match event {
        Event::Timer(id) => P::on_timer(id),
        Event::SessionActivated(session) => P::on_session_activated(session),
        Event::SessionOpened(session) => P::on_session_opened(session),
        Event::SessionClosed(id) => P::on_session_closed(id),
        Event::ExecDone((request, result)) => P::on_exec_done(request, result),
        Event::Click(id) => P::on_click(id),
        Event::InputChanged((id, value)) => P::on_input(id, value),
        Event::Toggled((id, on)) => P::on_toggle(id, on),
        Event::StatusClicked(slot) => P::on_status_clicked(slot),
        Event::Confirmed((id, yes)) => P::on_confirmed(id, yes),
        Event::Prompted((id, value)) => P::on_prompted(id, value),
        Event::WatchDone((request, result)) => P::on_watch_done(request, result),
        Event::TerminalOutput((session, text)) => P::on_terminal_output(session, text),
        Event::PasswordSent((request, result)) => P::on_password_sent(request, result),
        Event::Synced((request, result)) => P::on_synced(request, result),
        Event::InputSent((request, result)) => P::on_input_sent(request, result),
        Event::HostsListed((request, result)) => P::on_hosts_listed(request, result),
        Event::HttpDone((request, result)) => P::on_http_done(request, result),
        Event::FilePicked((request, result)) => P::on_file_picked(request, result),
        Event::FileSaved((request, result)) => P::on_file_saved(request, result),
        Event::Credential((request, result)) => P::on_credential(request, result),
        Event::SessionFailed((id, reason)) => P::on_session_failed(id, reason),
        Event::HostSelected(host) => P::on_host_selected(host),
        Event::ThemeChanged(colors) => P::on_theme_changed(colors),
        Event::SftpListed((request, result)) => P::on_sftp_listed(request, result),
        Event::SftpStatDone((request, result)) => P::on_sftp_stat(request, result),
        Event::SftpReadDone((request, result)) => P::on_sftp_read(request, result),
        Event::SftpDone((request, result)) => P::on_sftp_done(request, result),
        Event::ForwardsListed((request, result)) => P::on_forwards_listed(request, result),
        Event::ForwardDone((request, result)) => P::on_forward_done(request, result),
        Event::ForwardCreated((request, result)) => P::on_forward_created(request, result),
        Event::SnippetsListed((request, result)) => P::on_snippets_listed(request, result),
        Event::SnippetSaved((request, result)) => P::on_snippet_saved(request, result),
        Event::SnippetRemoved((request, result)) => P::on_snippet_removed(request, result),
        Event::MenuPicked(pick) => P::on_menu_picked(pick),
        Event::TabClosed(id) => P::on_tab_closed(id),
        Event::SessionOpenDone((request, result)) => P::on_session_open_done(request, result),
        Event::SessionCloseDone((request, result)) => P::on_session_close_done(request, result),
        Event::HostEdited((request, result)) => P::on_host_edited(request, result),
        Event::SocketOpened((socket, result)) => P::on_socket_opened(socket, result),
        Event::SocketData((socket, data)) => P::on_socket_data(socket, data),
        Event::SocketClosed((socket, reason)) => P::on_socket_closed(socket, reason),
        Event::MessageReceived(message) => P::on_message(message),
        Event::InterceptDone((request, result)) => P::on_intercept_done(request, result),
        Event::LineChanged(line) => P::on_line_changed(line),
        Event::LineEntered((id, line)) => {
            let answer = P::on_line_entered(id, line);
            // Fails for a replacement that isn't one line; the line itself
            // is better than a wait.
            if terminal::answer_line(id, &answer).is_err() {
                let _ = terminal::answer_line(id, &terminal::LineAnswer::Send);
            }
        }
        Event::ProgramDone((id, result)) => P::on_program_done(id, result),
        Event::ProgramOutput((id, stream, data)) => P::on_program_output(id, stream, data),
        Event::ProgramExited((id, result)) => P::on_program_exited(id, result),
        Event::TerminalOpened((request, result)) => P::on_terminal_opened(request, result),
        Event::TerminalInput((session, data)) => P::on_terminal_input(session, data),
        Event::TerminalResized((session, columns, rows)) => {
            P::on_terminal_resized(session, columns, rows);
        }
        Event::TerminalClosed(session) => P::on_terminal_closed(session),
        Event::ClipboardRead((request, result)) => P::on_clipboard_read(request, result),
        Event::Copied(text) => P::on_copied(text),
    }
}

/// Text helpers over [`storage`], which stores bytes.
pub mod kv {
    use crate::storage;

    /// The value as text, or `None` when missing, not UTF-8, or the vault
    /// is locked.
    pub fn get_str(key: &str) -> Option<String> {
        storage::get(key).and_then(|bytes| String::from_utf8(bytes).ok())
    }

    pub fn set_str(key: &str, value: &str) -> Result<(), String> {
        storage::set(key, value.as_bytes())
    }
}

/// Exports `$ty`, which implements [`Plugin`], as the plugin's entry points.
#[macro_export]
macro_rules! export_plugin {
    ($ty:ty) => {
        struct __HexaPluginExport;

        impl $crate::bindings::Guest for __HexaPluginExport {
            fn init() -> Result<(), String> {
                <$ty as $crate::Plugin>::init()
            }

            fn run_command(id: String) -> Result<(), String> {
                <$ty as $crate::Plugin>::run_command(id)
            }

            fn tick(state: $crate::WorldState) {
                <$ty as $crate::Plugin>::tick(state)
            }

            fn on_event(event: $crate::Event) {
                $crate::dispatch::<$ty>(event)
            }
        }

        $crate::bindings::__hexa_export_bindings!(__HexaPluginExport with_types_in $crate::bindings);
    };
}
