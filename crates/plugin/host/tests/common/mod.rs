//! A real `PluginHost` in a GPUI test app, running the `events` fixture as
//! an installed plugin with one SSH session (7, on saved host 3) open.

// Each test binary includes this module and uses only part of it.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use hexa_plugin_host::{Permission, PluginHost, PluginHostEvent, SessionInfo, SessionKind};
use hexa_store::Store;

pub const ID: &str = "dev.test.events";

pub struct Rig {
    pub host: Entity<PluginHost>,
    pub events: Rc<RefCell<Vec<PluginHostEvent>>>,
    pub store: Rc<Store>,
    /// Hexa's data folder for this rig.
    pub data: PathBuf,
    _tmp: tempfile::TempDir,
}

pub fn web(id: u64) -> SessionInfo {
    SessionInfo {
        id,
        kind: SessionKind::Ssh,
        host_id: Some(3),
        label: "web".into(),
        connected: true,
    }
}

pub fn rig(cx: &mut TestAppContext) -> Rig {
    install(
        cx,
        "",
        "",
        "",
        BTreeSet::from([
            Permission::Sessions,
            Permission::TerminalRead,
            Permission::TerminalPassword,
            Permission::HostsWrite,
        ]),
    )
}

/// The scheme in the themed rig's `assets/ocean.json`.
pub const OCEAN: &str = "Rig Ocean";

/// The rig, with the plugin also asking for `appearance` and shipping one
/// color scheme ([`OCEAN`]); `grant` decides whether the user approved it.
pub fn themed_rig(cx: &mut TestAppContext, grant: bool) -> Rig {
    let ansi = vec!["\"#101010\""; 16].join(",");
    let theme = format!(
        "{{\"schemes\":[{{\"name\":\"{OCEAN}\",\"background\":\"#002040\",\"foreground\":\"#e0f0ff\",\"ansi\":[{ansi}]}}]}}"
    );
    let mut approved = BTreeSet::from([Permission::Sessions]);
    if grant {
        approved.insert(Permission::Appearance);
    }
    install(
        cx,
        "themes = [\"assets/ocean.json\"]\n",
        &theme,
        "",
        approved,
    )
}

/// The rig with every 0.5 permission asked for and approved: `hosts.read`,
/// `terminal.write`, `network` (to `api.example.com`), `files` and
/// `secrets.request`.
pub fn full_rig(cx: &mut TestAppContext) -> Rig {
    install(
        cx,
        "network = [\"api.example.com\"]\n",
        "",
        "\"hosts.read\" = true\n\"terminal.write\" = true\nnetwork = true\nfiles = true\n\"secrets.request\" = true\n",
        BTreeSet::from([
            Permission::Sessions,
            Permission::HostsRead,
            Permission::TerminalWrite,
            Permission::Network,
            Permission::Files,
            Permission::SecretsRequest,
        ]),
    )
}

/// The rig with every 0.7 permission: files, forwards, snippets, and the
/// picked host.
pub fn server_rig(cx: &mut TestAppContext) -> Rig {
    install(
        cx,
        "",
        "",
        "\"hosts.read\" = true\ncommands = true\n\"sftp.read\" = true\n\"sftp.write\" = true\nforwards = true\n\"snippets.read\" = true\n\"snippets.write\" = true\n",
        BTreeSet::from([
            Permission::Sessions,
            Permission::HostsRead,
            Permission::Commands,
            Permission::SftpRead,
            Permission::SftpWrite,
            Permission::Forwards,
            Permission::SnippetsRead,
            Permission::SnippetsWrite,
        ]),
    )
}

/// The rig with every 0.8 permission: tabs and menus, sessions, saved
/// hosts, sockets to servers the user approves, and messages.
pub fn reach_rig(cx: &mut TestAppContext) -> Rig {
    install(
        cx,
        "network-ask = true\n",
        "",
        "ui = true\nnetwork = true\n\"sessions.control\" = true\n\"hosts.edit\" = true\nmessages = true\n",
        BTreeSet::from([
            Permission::Sessions,
            Permission::Ui,
            Permission::Network,
            Permission::SessionsControl,
            Permission::HostsEdit,
            Permission::Messages,
        ]),
    )
}

/// The rig with every 0.9 permission: terminals, typed lines, programs
/// (`tool`), the clipboard, the look and pages.
pub fn own_rig(cx: &mut TestAppContext, tool: &str) -> Rig {
    install(
        cx,
        &format!("programs = [\"{tool}\"]\n"),
        "",
        "ui = true\nterminals = true\n\"terminal.intercept\" = true\nprograms = true\n\"clipboard.read\" = true\n\"clipboard.write\" = true\npages = true\n\"remote.exec\" = true\nappearance = true\n",
        BTreeSet::from([
            Permission::Sessions,
            Permission::Ui,
            Permission::Terminals,
            Permission::TerminalIntercept,
            Permission::Programs,
            Permission::ClipboardRead,
            Permission::ClipboardWrite,
            Permission::Pages,
            Permission::RemoteExec,
            Permission::Appearance,
        ]),
    )
}

/// The rig with `ui` asked for and approved, for panels.
pub fn ui_rig(cx: &mut TestAppContext) -> Rig {
    install(
        cx,
        "",
        "",
        "ui = true\n",
        BTreeSet::from([Permission::Sessions, Permission::Ui]),
    )
}

/// The rig with `network` and `network-ask`: servers the user approves.
pub fn ask_rig(cx: &mut TestAppContext) -> Rig {
    install(
        cx,
        "network-ask = true\n",
        "",
        "network = true\n",
        BTreeSet::from([Permission::Sessions, Permission::Network]),
    )
}

/// Installs the `events` fixture; with a non-empty `theme`, it is written
/// to `assets/ocean.json` and the plugin asks for `appearance`.
fn install(
    cx: &mut TestAppContext,
    top: &str,
    theme: &str,
    permissions: &str,
    approved: BTreeSet<Permission>,
) -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("src");
    std::fs::create_dir_all(source.join("assets")).unwrap();
    let appearance = if theme.is_empty() {
        ""
    } else {
        std::fs::write(source.join("assets/ocean.json"), theme).unwrap();
        "appearance = true\n"
    };
    std::fs::write(
        source.join("plugin.toml"),
        format!(
            "id = \"{ID}\"\nname = \"Events\"\nversion = \"1.0.0\"\napi = \"0.9\"\n{top}\n\
             [permissions]\nsessions = true\n\"terminal.read\" = true\n\
             \"terminal.password\" = true\n\"hosts.write\" = true\n{appearance}{permissions}"
        ),
    )
    .unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/tests/fixtures/events.wasm"),
        source.join("plugin.wasm"),
    )
    .unwrap();
    let store = Rc::new(Store::open_in_memory().unwrap());
    let data = tmp.path().join("data");
    let host = cx.new(|cx| PluginHost::new(store.clone(), data.clone(), cx));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|app| {
        app.subscribe(&host, move |_, event: &PluginHostEvent, _| {
            seen.borrow_mut().push(event.clone());
        })
        .detach();
    });
    host.update(cx, |host, cx| {
        let pending = host.prepare_install(&source).unwrap();
        host.commit_install(pending, approved, cx).unwrap();
        host.set_sessions(Some(7), vec![web(7)], HashMap::new());
    });
    Rig {
        host,
        events,
        store,
        data,
        _tmp: tmp,
    }
}

impl Rig {
    /// Installs the fixture a second time under another id.
    pub fn install_other(&self, cx: &mut TestAppContext, id: &str, messages: bool) {
        let source = self._tmp.path().join(id);
        std::fs::create_dir_all(&source).unwrap();
        let (line, approved) = if messages {
            ("messages = true\n", BTreeSet::from([Permission::Messages]))
        } else {
            ("", BTreeSet::new())
        };
        std::fs::write(
            source.join("plugin.toml"),
            format!(
                "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.9\"\n\n[permissions]\n{line}"
            ),
        )
        .unwrap();
        let wasm =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/tests/fixtures/events.wasm");
        std::fs::copy(wasm, source.join("plugin.wasm")).unwrap();
        self.host.update(cx, |host, cx| {
            let pending = host.prepare_install(&source).unwrap();
            host.commit_install(pending, approved, cx).unwrap();
        });
        for _ in 0..500 {
            let status = self.host.read_with(cx, |host, _| host.status(id));
            if status == Some(hexa_plugin_host::Status::Running) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{id} didn't start");
    }

    /// Runs the host for a second, for things that should not happen.
    pub fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn click(&self, cx: &mut TestAppContext, widget: &str) {
        self.host.update(cx, |host, _| host.click(ID, widget));
    }

    /// Runs the host until an event matches, for up to five seconds; the
    /// plugin runs on its own thread, so real time has to pass too.
    pub fn wait_for(
        &self,
        cx: &mut TestAppContext,
        want: impl Fn(&PluginHostEvent) -> bool,
    ) -> PluginHostEvent {
        for _ in 0..500 {
            // Looks before the clock moves: a request is only open until
            // the next poll.
            if let Some(found) = self.events.borrow().iter().find(|e| want(e)) {
                return found.clone();
            }
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("not seen; got {:?}", self.events.borrow());
    }

    /// Waits for a notification from the plugin containing `text`.
    pub fn wait_note(&self, cx: &mut TestAppContext, text: &str) {
        self.wait_for(
            cx,
            |e| matches!(e, PluginHostEvent::Notify(_, note) if note.contains(text)),
        );
    }

    /// Whether any event so far matches.
    pub fn saw(&self, want: impl Fn(&PluginHostEvent) -> bool) -> bool {
        self.events.borrow().iter().any(want)
    }
}
