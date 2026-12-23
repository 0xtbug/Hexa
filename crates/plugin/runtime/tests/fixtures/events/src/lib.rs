//! A test plugin. Every event is echoed as an info notification
//! (`{event:?}`); some clicks call a host API and notify its result, so
//! tests can drive each API through `on-event`.

use hexa_plugin_sdk::{
    Event, Level, Plugin, appearance, clipboard, commands, export_plugin, files, forwards, host,
    hosts, http, local, messages, pages, programs, remote, secrets, sessions, sftp, snippets,
    sockets, terminal, terminals, timers, ui,
};

fn entry(key: &str, label: &str, address: &str) -> hosts::Entry {
    hosts::Entry {
        key: key.into(),
        label: label.into(),
        address: address.into(),
        port: 22,
        username: None,
        tags: vec!["lab".into()],
    }
}

struct Fixture;

/// `sftp:<call>:<session>:<path>[:<more>]`
fn sftp_call(rest: &str) -> Result<u32, String> {
    let mut parts = rest.splitn(4, ':');
    let call = parts.next().unwrap_or("");
    let session = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let path = parts.next().unwrap_or("");
    let more = parts.next().unwrap_or("");
    match call {
        "list" => sftp::list(session, path),
        "stat" => sftp::stat(session, path),
        "read" => sftp::read(session, path),
        "write" => sftp::write(session, path, more.as_bytes()),
        "write-big" => sftp::write(session, path, &vec![0; 8 * 1024 * 1024 + 1]),
        "mkdir" => sftp::create_folder(session, path),
        "rename" => sftp::rename(session, path, more),
        "remove" => sftp::remove(session, path),
        "chmod" => sftp::set_permissions(session, path, u32::from_str_radix(more, 8).unwrap_or(0)),
        _ => Err("no such call".into()),
    }
}

/// `forward:<list|start|stop|create>[:<rule or host>[:<bind port>]]`
fn forward_call(rest: &str) -> Result<u32, String> {
    let mut parts = rest.split(':');
    let call = parts.next().unwrap_or("");
    let id = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    match call {
        "list" => forwards::list(),
        "start" => forwards::start(id),
        "stop" => forwards::stop(id),
        _ => forwards::create(&forwards::NewRule {
            host_id: id,
            label: "from plugin".into(),
            kind: forwards::Kind::Local,
            bind_address: "127.0.0.1".into(),
            bind_port: parts.next().and_then(|p| p.parse().ok()).unwrap_or(0),
            target_host: "db.internal".into(),
            target_port: 5432,
        }),
    }
}

/// `snippet:<list|remove|save>[:<id, or - for a new one>[:<name>:<body>]]`
fn snippet_call(rest: &str) -> Result<u32, String> {
    let mut parts = rest.splitn(4, ':');
    let call = parts.next().unwrap_or("");
    let id: Option<u64> = parts.next().and_then(|s| s.parse().ok());
    match call {
        "list" => snippets::list(),
        "remove" => snippets::remove(id.unwrap_or(0)),
        _ => {
            let name = parts.next().unwrap_or("");
            snippets::save(id, name, parts.next().unwrap_or(""), &["lab".to_string()])
        }
    }
}

/// The 0.8 calls:
/// `tab:<set|open|clear>:<id>`, `menu:<place>:<count>`, `widgets`,
/// `session:<open|close>:<id>`, `host:<create|update|remove>:<id>:<address>`,
/// `highlight:<count>:<pattern>`, `socket:<connect|text|binary|big|close>:…`,
/// `message:<plugin, or * for all>:<topic>:<text>`
fn call_0_8(id: &str) -> Option<String> {
    let (call, rest) = id.split_once(':').unwrap_or((id, ""));
    let (first, more) = rest.split_once(':').unwrap_or((rest, ""));
    Some(match call {
        "tab" => match first {
            "set" => format!(
                "tab {:?}",
                ui::PanelBuilder::new("Tab").id(more).text("hello").show_as_tab()
            ),
            "open" => format!("tab {:?}", ui::open_tab(more)),
            _ => {
                ui::clear_tab(more);
                "tab cleared".into()
            }
        },
        "menu" => {
            let place = match first {
                "host" => ui::MenuPlace::Host,
                "terminal" => ui::MenuPlace::Terminal,
                "tab" => ui::MenuPlace::Tab,
                "sftp" => ui::MenuPlace::Sftp,
                _ => ui::MenuPlace::Toolbar,
            };
            let items: Vec<_> = (0..more.parse().unwrap_or(0))
                .map(|n| ui::menu_item(place, format!("item-{n}"), format!("Item {n}")))
                .collect();
            format!("menu {:?}", ui::set_menu(&items))
        }
        "widgets" => format!(
            "widgets {:?}",
            ui::PanelBuilder::new("All")
                .markdown("# Title")
                .table(&["a", "b"], vec![ui::table_row("r1", &["1"])])
                .select("pick", "Pick", &[("x", "X"), ("y", "Y")], Some("y"))
                .password("secret", "Secret")
                .text_area("notes", "Notes", "one\ntwo")
                .show()
        ),
        "session" => {
            let id = more.parse().unwrap_or(0);
            let result = if first == "open" { sessions::open(id) } else { sessions::close(id) };
            format!("session {result:?}")
        }
        "host" => {
            let (id, address) = more.split_once(':').unwrap_or((more, ""));
            let id = id.parse().unwrap_or(0);
            let change = hosts::HostChange {
                label: (first == "create").then(|| "from plugin".to_string()),
                address: (!address.is_empty()).then(|| address.to_string()),
                port: None,
                username: None,
                group: (first == "create").then(|| "Plugin group".to_string()),
                tags: None,
            };
            let result = match first {
                "create" => hosts::create(&change),
                "update" => hosts::update(id, &change),
                _ => hosts::remove(id),
            };
            format!("host {result:?}")
        }
        "highlight" => {
            let rule = terminal::Highlight {
                pattern: more.to_string(),
                color: terminal::HighlightColor::Red,
                bold: true,
                underline: false,
            };
            let rules = vec![rule; first.parse().unwrap_or(0)];
            format!("highlight {:?}", terminal::set_highlights(&rules))
        }
        "socket" => {
            if first == "connect" {
                return Some(format!("socket {:?}", sockets::connect(more)));
            }
            let (id, text) = more.split_once(':').unwrap_or((more, ""));
            let id = id.parse().unwrap_or(0);
            let data = match first {
                "text" => sockets::Data::Text(text.to_string()),
                "binary" => sockets::Data::Binary(text.as_bytes().to_vec()),
                "big" => sockets::Data::Binary(vec![0; 1024 * 1024 + 1]),
                _ => {
                    sockets::close(id);
                    return Some("socket closed".into());
                }
            };
            format!("socket {:?}", sockets::send(id, &data))
        }
        "message" => {
            let (topic, text) = more.split_once(':').unwrap_or((more, ""));
            let data = if text == "BIG" { vec![0; 64 * 1024 + 1] } else { text.as_bytes().to_vec() };
            let result = if first == "*" {
                messages::publish(topic, &data)
            } else {
                messages::send(first, topic, &data)
            };
            format!("message {result:?}")
        }
        _ => return None,
    })
}

/// `<program>:<argument>,<argument>…`
fn command(text: &str) -> programs::Command {
    let (program, args) = text.split_once(':').unwrap_or((text, ""));
    programs::Command {
        program: program.into(),
        args: args.split(',').filter(|a| !a.is_empty()).map(str::to_string).collect(),
        cwd: None,
        env: vec![("HEXA_TEST".into(), "from plugin".into())],
    }
}

/// The 0.9 calls:
/// `line:<watch|stop>:<session>`, `line:<send|drop|hold>:<id>`,
/// `line:<replace|suggest>:<id or session>:<text>`,
/// `clip:<read|write>:<text>`, `run:<command>`, `start:<command>`,
/// `program:<write|close|stop>:<id>:<text>`,
/// `term:<plugin|local|remote|write|finish>:…`, `look:<dark background>:<text>`,
/// `icon:<name>:<path>`, `page:<hide|replace|new|undo>:<tab>`, `layout:<groups>`,
/// `folder`, `reload`
fn call_0_9(id: &str) -> Option<String> {
    let (call, rest) = id.split_once(':').unwrap_or((id, ""));
    let (first, more) = rest.split_once(':').unwrap_or((rest, ""));
    let (number, text) = more.split_once(':').unwrap_or((more, ""));
    let id: u64 = number.parse().unwrap_or(0);
    let answer = |answer| format!("line {:?}", terminal::answer_line(id as u32, &answer));
    Some(match call {
        "line" => match first {
            "watch" => format!("line {:?}", terminal::intercept(id)),
            "stop" => {
                terminal::stop_intercept(id);
                "line stopped".into()
            }
            "suggest" => {
                let text = (!text.is_empty()).then_some(text);
                format!("line {:?}", terminal::suggest(id, text))
            }
            "replace" => answer(terminal::LineAnswer::Replace(text.replace("\\n", "\n"))),
            "drop" => answer(terminal::LineAnswer::Drop),
            "hold" => answer(terminal::LineAnswer::Hold),
            _ => answer(terminal::LineAnswer::Send),
        },
        "clip" => match first {
            "read" => format!("clip {:?}", clipboard::read()),
            _ if more == "BIG" => format!("clip {:?}", clipboard::write(&"x".repeat(1024 * 1024 + 1))),
            _ => format!("clip {:?}", clipboard::write(more)),
        },
        "run" => format!("run {:?}", programs::run(&command(rest), b"input", 20_000)),
        "start" => format!("start {:?}", programs::start(&command(rest))),
        "program" => match first {
            "write" => format!("program {:?}", programs::write(id as u32, text.as_bytes())),
            "close" => {
                programs::close_input(id as u32);
                "program input closed".into()
            }
            _ => {
                programs::stop(id as u32);
                "program stopped".into()
            }
        },
        "term" => {
            let source = match first {
                "plugin" => terminals::Source::Plugin,
                "local" => terminals::Source::Program(command(more)),
                "remote" => terminals::Source::Remote((id, text.into())),
                "write" => return Some(format!("term {:?}", terminals::write(id, text.as_bytes()))),
                _ => return Some(format!("term {:?}", terminals::finish(id, Some(text)))),
            };
            let title = if more == "BAD" { "two\nlines" } else { "From plugin" };
            format!("term {:?}", terminals::open(title, &source))
        }
        "look" => {
            let color = |text: &str| u32::from_str_radix(text, 16).ok();
            let look = appearance::Look {
                dark: Some(appearance::UiColors {
                    background: color(first),
                    text: color(more),
                    muted_text: None,
                    sidebar: None,
                    title_bar: None,
                    surface: None,
                    menu: None,
                    border: None,
                    accent: None,
                    accent_text: None,
                }),
                light: None,
                font: None,
                font_size: Some(15.0),
                radius: Some(2.0),
                terminal_font: None,
                terminal_font_size: Some(16.0),
                terminal_scheme: None,
            };
            if first == "off" {
                appearance::clear_look();
                "look cleared".into()
            } else {
                format!("look {:?}", appearance::set_look(&look))
            }
        }
        "icon" => {
            let icons = [(first.to_string(), more.to_string())];
            let icons = if first == "off" { &[][..] } else { &icons[..] };
            format!("icon {:?}", appearance::set_icons(icons))
        }
        "page" => {
            let change = pages::PageChange {
                page: pages::Page::Snippets,
                hidden: first == "hide",
                title: Some("Notes".into()),
                icon: Some("book".into()),
                replaced_by: (first == "replace").then(|| more.to_string()),
            };
            let new = pages::NewPage {
                tab: more.to_string(),
                title: "Mine".into(),
                icon: "star".into(),
            };
            let result = match first {
                "undo" => pages::customize(&[], &[]),
                "new" => pages::customize(&[], &[new]),
                _ => pages::customize(&[change], &[]),
            };
            format!("page {result:?}")
        }
        "layout" => {
            let mut widgets = vec![ui::Widget::GroupStart(ui::group(ui::Layout::Row)); first.parse().unwrap_or(0)];
            widgets.push(ui::Widget::Label(ui::label("red", ui::Color::Danger)));
            if more != "open" {
                widgets.extend(vec![ui::Widget::GroupEnd; widgets.len() - 1]);
            }
            format!("layout {:?}", ui::set_panel("main", "Layout", &widgets))
        }
        "folder" => format!("folder {:?}", files::folder()),
        "reload" => {
            ui::reload_files();
            "reload".into()
        }
        _ => return None,
    })
}

fn say(text: String) {
    host::notify(Level::Info, &text);
}

impl Plugin for Fixture {
    /// Tests answer with a click, so nothing is answered here.
    fn on_line_entered(_: u32, _: terminal::Line) -> terminal::LineAnswer {
        terminal::LineAnswer::Hold
    }

    fn init() -> Result<(), String> {
        timers::set_interval(250);
        Ok(())
    }

    fn run_command(id: String) -> Result<(), String> {
        say(format!("ran {id}"));
        Ok(())
    }

    fn on_any_event(event: &Event) {
        say(format!("{event:?}"));
    }

    fn on_click(id: String) {
        if let Some(said) = call_0_8(&id).or_else(|| call_0_9(&id)) {
            return say(said);
        }
        match id.as_str() {
            "local" => say(format!("local {:?}", local::stats())),
            "sessions" => say(format!("sessions {:?}", sessions::active())),
            "status" => {
                let item = ui::StatusItem {
                    text: "hello".into(),
                    tooltip: None,
                    opens_panel: Some("main".into()),
                };
                say(format!("status {:?}", ui::set_status(0, Some(&item))));
            }
            "slot3" => say(format!("slot3 {:?}", ui::set_status(3, None))),
            "panel" => {
                let widgets = vec![ui::Widget::Stat(("cpu".into(), "1%".into()))];
                say(format!("panel {:?}", ui::set_panel("main", "Test", &widgets)));
            }
            id if id.starts_with("panel-id:") => {
                let panel = &id["panel-id:".len()..];
                say(format!("panel-id {:?}", ui::set_panel(panel, panel, &[])));
            }
            id if id.starts_with("panel-clear:") => {
                ui::clear_panel(&id["panel-clear:".len()..]);
                say("panel-clear".into());
            }
            id if id.starts_with("rows:") => {
                let n: usize = id["rows:".len()..].parse().unwrap_or(0);
                let rows = (0..n)
                    .map(|i| ui::Row {
                        id: format!("row-{i}"),
                        title: format!("Row {i}"),
                        detail: (i == 0).then(|| "first".to_string()),
                        trailing: Some(format!("{i} GB")),
                    })
                    .collect();
                let widgets = vec![ui::Widget::Rows(rows)];
                say(format!("rows {:?}", ui::set_panel("main", "Rows", &widgets)));
            }
            id if id.starts_with("image:") => {
                let mut parts = id["image:".len()..].rsplitn(3, ':');
                let height = parts.next().and_then(|h| h.parse().ok()).unwrap_or(0);
                let width = parts.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                let path = parts.next().unwrap_or("").to_string();
                let widgets = vec![ui::Widget::Image(ui::Image {
                    path,
                    width,
                    height,
                })];
                say(format!("image {:?}", ui::set_panel("main", "Image", &widgets)));
            }
            "confirm" => say(format!("confirm {}", ui::confirm("Sure?", "Really?"))),
            "sync" => {
                let entries = vec![
                    entry("a", "alpha", "10.0.0.1"),
                    entry("b", &"x".repeat(300), "10.0.0.2"),
                ];
                say(format!("sync {:?}", hosts::sync("Lab", Some(5), &entries)));
            }
            "hosts-list" => say(format!("hosts-list {:?}", hosts::list())),
            "pick-open" => say(format!("pick-open {:?}", files::pick_open("Pick one"))),
            "pick-save" => say(format!("pick-save {:?}", files::pick_save("out.txt", b"hello"))),
            "big-input" => {
                let text = "x".repeat(64 * 1024 + 1);
                say(format!("input {:?}", terminal::send_input(5, &text)));
            }
            "sync-blank-key" => {
                let entries = vec![entry(" ", "blank", "10.0.0.3")];
                say(format!("sync {:?}", hosts::sync("Lab", None, &entries)));
            }
            other => {
                let number = |prefix: &str| other.strip_prefix(prefix).and_then(|n| n.parse().ok());
                if let Some(session) = number("watch:") {
                    say(format!("watch {:?}", terminal::watch(session)));
                } else if let Some(session) = number("unwatch:") {
                    terminal::unwatch(session);
                } else if let Some(session) = number("password:") {
                    say(format!("password {:?}", terminal::send_password(session)));
                } else if let Some(n) = number("sync-many:") {
                    let entries: Vec<_> = (0..n)
                        .map(|i| entry(&i.to_string(), "h", "10.0.0.9"))
                        .collect();
                    say(format!("sync {:?}", hosts::sync("Lab", None, &entries)));
                }
                // "backdrop:<kind>:<opacity>"
                else if let Some(rest) = other.strip_prefix("backdrop:")
                    && let Some((kind, opacity)) = rest.split_once(':')
                {
                    use appearance::Backdrop;
                    let kind = match kind {
                        "opaque" => Backdrop::Opaque,
                        "transparent" => Backdrop::Transparent,
                        "blurred" => Backdrop::Blurred,
                        "mica" => Backdrop::Mica,
                        _ => Backdrop::MicaAlt,
                    };
                    let opacity = opacity.parse().unwrap_or(f32::NAN);
                    say(format!("backdrop {:?}", appearance::set_backdrop(kind, opacity)));
                }
                // "input:<session>:<text>"
                else if let Some(rest) = other.strip_prefix("input:")
                    && let Some((session, text)) = rest.split_once(':')
                {
                    let session = session.parse().unwrap_or(0);
                    say(format!("input {:?}", terminal::send_input(session, text)));
                }
                // "fetch:<method>:<url>"
                else if let Some(rest) = other.strip_prefix("fetch:")
                    && let Some((method, url)) = rest.split_once(':')
                {
                    let body = if method == "BIG" {
                        vec![0u8; 1024 * 1024 + 1]
                    } else {
                        b"ping".to_vec()
                    };
                    let request = http::Request {
                        method: if method == "BIG" { "POST".into() } else { method.into() },
                        url: url.into(),
                        headers: vec![("Accept".into(), "application/json".into())],
                        body,
                    };
                    say(format!("fetch {:?}", http::fetch(&request)));
                }
                // "file-write:<path>:<text>", "file-read:<path>", "file-list:<dir>",
                // "file-remove:<path>", "file-big:<path>"
                else if let Some(rest) = other.strip_prefix("file-write:")
                    && let Some((path, text)) = rest.rsplit_once(':')
                {
                    say(format!("file-write {:?}", files::write(path, text.as_bytes())));
                } else if let Some(path) = other.strip_prefix("file-read:") {
                    let read = files::read(path).map(|d| String::from_utf8_lossy(&d).into_owned());
                    say(format!("file-read {read:?}"));
                } else if let Some(dir) = other.strip_prefix("file-list:") {
                    say(format!("file-list {:?}", files::list(dir)));
                } else if let Some(path) = other.strip_prefix("file-remove:") {
                    say(format!("file-remove {:?}", files::remove(path)));
                } else if let Some(path) = other.strip_prefix("file-big:") {
                    let data = vec![0u8; 8 * 1024 * 1024 + 1];
                    say(format!("file-write {:?}", files::write(path, &data)));
                }
                // "secret:<host>:<reason>"
                else if let Some(rest) = other.strip_prefix("secret:")
                    && let Some((host, reason)) = rest.split_once(':')
                {
                    let host = host.parse().unwrap_or(0);
                    say(format!("secret {:?}", secrets::request_password(host, reason)));
                }
                else if let Some(rest) = other.strip_prefix("sftp:") {
                    say(format!("sftp {:?}", sftp_call(rest)));
                } else if let Some(rest) = other.strip_prefix("forward:") {
                    say(format!("forward {:?}", forward_call(rest)));
                } else if let Some(rest) = other.strip_prefix("snippet:") {
                    say(format!("snippet {:?}", snippet_call(rest)));
                }
                // "command:<shortcut>"
                else if let Some(shortcut) = other.strip_prefix("command:") {
                    let command = commands::Command {
                        id: "go".into(),
                        title: "Go".into(),
                        keywords: Vec::new(),
                        shortcut: Some(shortcut.into()),
                    };
                    say(format!("command {:?}", commands::register(&command)));
                }
                // "exec:<session>:<command>"
                else if let Some(rest) = other.strip_prefix("exec:")
                    && let Some((session, command)) = rest.split_once(':')
                {
                    let session = session.parse().unwrap_or(0);
                    say(format!("exec {:?}", remote::exec(session, command, 5000)));
                }
            }
        }
    }
}

export_plugin!(Fixture);
