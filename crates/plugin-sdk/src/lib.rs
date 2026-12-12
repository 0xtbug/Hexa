//! The Rust SDK for Hexa plugins (plugin API 0.6). Implement [`Plugin`] for
//! a type and pass it to [`export_plugin!`]; the host APIs are in [`host`],
//! [`commands`], [`storage`], [`decorations`], [`timers`], [`sessions`],
//! [`local`], [`remote`] and [`ui`]. Build with `cargo hexa build`, or
//! `cargo build --release --target wasm32-wasip2`.

#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../plugin-runtime/wit/v0.6",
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
    appearance, commands, decorations, files, host, hosts, http, secrets, local, remote, sessions, storage, terminal, timers, types,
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

    fn on_session_opened(session: sessions::Session) {
        let _ = session;
    }

    fn on_session_closed(id: u64) {
        let _ = id;
    }

    /// A [`remote::exec`] request ended. Match `request` to what you asked
    /// with [`requests::Pending`].
    fn on_exec_done(request: u32, result: Result<remote::Output, String>) {
        let _ = (request, result);
    }

    /// A panel button was clicked.
    fn on_click(id: String) {
        let _ = id;
    }

    /// A panel input's text changed.
    fn on_input(id: String, value: String) {
        let _ = (id, value);
    }

    fn on_toggle(id: String, on: bool) {
        let _ = (id, on);
    }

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
