//! The 0.7 calls through a real host: files on a test SSH server, forwards
//! and snippets in the store, and the new events.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::collections::HashMap;
use std::path::Path;

use common::{ID, Rig, server_rig, web};
use gpui_kit::TestAppContext;
use hexa_plugin_host::{
    Approval, Capability, ForwardReport, ForwardState, PluginHostEvent, ThemeColors,
};
use hexa_session::{Auth, Connection, Login, VerifyHostKey, runtime, test_server};
use hexa_store::{ForwardKind, ForwardRule, Host, Snippet};
use zeroize::Zeroizing;

/// Waits for the approval dialog for `capability` and answers it.
fn answer(rig: &Rig, cx: &mut TestAppContext, capability: Capability, how: Approval) {
    let asked = rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::ApproveHost { capability: c, .. } if *c == capability),
    );
    let PluginHostEvent::ApproveHost { key, .. } = asked else {
        unreachable!()
    };
    rig.events.borrow_mut().clear();
    rig.host
        .update(cx, |host, _| host.answer_host(ID, capability, key, how));
}

/// Session 7, connected to a test server that shows `root` as `/`.
fn connect(rig: &Rig, cx: &mut TestAppContext, root: &Path) -> Connection {
    let root = root.to_path_buf();
    let connection = runtime().block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        test_server::serve(listener, test_server::random_host_key(), root);
        let login = Login {
            host: "127.0.0.1".into(),
            port,
            username: "deploy".into(),
            auth: Auth::Password(Zeroizing::new(test_server::PASSWORD.into())),
            via: None,
            agent_forwarding: false,
            proxy: None,
        };
        let trust: VerifyHostKey = Box::new(|_, reply| {
            let _ = reply.send(true);
        });
        hexa_session::open(&login, trust, |_| {}).await.unwrap()
    });
    let weak = connection.downgrade();
    rig.host.update(cx, |host, _| {
        host.set_sessions(Some(7), vec![web(7)], HashMap::from([(7, weak)]));
    });
    connection
}

/// Clicks and waits for the event whose text holds `want`.
fn ask(rig: &Rig, cx: &mut TestAppContext, widget: &str, want: &str) {
    rig.events.borrow_mut().clear();
    rig.click(cx, widget);
    rig.wait_note(cx, want);
}

#[gpui_kit::test]
fn files_are_read_and_changed_on_the_server(cx: &mut TestAppContext) {
    let rig = server_rig(cx);
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("motd"), "hi").unwrap();
    let _connection = connect(&rig, cx, root.path());

    rig.click(cx, "sftp:read:7:/motd");
    answer(&rig, cx, Capability::SftpRead, Approval::Always);
    rig.wait_note(cx, "Ok([104, 105])");
    // Allowed always: no second question.
    ask(&rig, cx, "sftp:list:7:/", "name: \"motd\"");
    ask(&rig, cx, "sftp:stat:7:/motd", "size: 2");
    ask(&rig, cx, "sftp:read:7:/nope", "SftpReadDone((");
    assert!(rig.saw(|e| matches!(e, PluginHostEvent::Notify(_, n) if n.contains("Err("))));

    // Changing files is a question of its own.
    rig.events.borrow_mut().clear();
    rig.click(cx, "sftp:write:7:/new:hello");
    answer(&rig, cx, Capability::SftpWrite, Approval::Once);
    rig.wait_note(cx, "SftpDone(");
    assert_eq!(std::fs::read(root.path().join("new")).unwrap(), b"hello");
    ask(&rig, cx, "sftp:write:7:/new:x", "Ok(())");
    assert_eq!(std::fs::read(root.path().join("new")).unwrap(), b"x");
    ask(&rig, cx, "sftp:mkdir:7:/dir", "Ok(())");
    ask(&rig, cx, "sftp:rename:7:/new:/dir/new", "Ok(())");
    assert!(root.path().join("dir/new").is_file());
    // A folder that holds something stays.
    ask(&rig, cx, "sftp:remove:7:/dir", "Err(");
    assert!(root.path().join("dir/new").is_file());
    ask(&rig, cx, "sftp:remove:7:/dir/new", "Ok(())");
    ask(&rig, cx, "sftp:remove:7:/dir", "Ok(())");
    assert!(!root.path().join("dir").exists());

    let log = std::fs::read_to_string(rig.host.read_with(cx, |h, _| h.log_path(ID)));
    let log = log.unwrap();
    assert!(log.contains("sftp web: write /new (5 bytes)"), "{log}");
    assert!(!log.contains("hello"), "file data must stay out of the log");
}

#[gpui_kit::test]
fn a_denied_host_and_a_closed_session(cx: &mut TestAppContext) {
    let rig = server_rig(cx);
    rig.click(cx, "sftp:remove:7:/a");
    answer(&rig, cx, Capability::SftpWrite, Approval::Deny);
    rig.wait_note(cx, "denied by the user");
    // Allowed, but nothing is connected behind the session.
    rig.click(cx, "sftp:read:7:/a");
    answer(&rig, cx, Capability::SftpRead, Approval::Once);
    rig.wait_note(cx, "the session is closed");
}

fn rule(rig: &Rig) -> ForwardRule {
    // Rigs' sessions are on host 3.
    for label in ["a", "b", "web"] {
        let mut host = Host {
            label: label.into(),
            address: "10.0.0.1".into(),
            port: 22,
            ..Default::default()
        };
        rig.store.save_host(&mut host).unwrap();
    }
    let mut rule = ForwardRule {
        id: 0,
        host_id: 3,
        kind: ForwardKind::Local,
        bind_address: "127.0.0.1".into(),
        bind_port: 5433,
        target_host: "db".into(),
        target_port: 5432,
        autostart: false,
        label: "db".into(),
    };
    rig.store.save_forward_rule(&mut rule).unwrap();
    rule
}

#[gpui_kit::test]
fn forwards_go_to_the_window_that_can_run_them(cx: &mut TestAppContext) {
    let rig = server_rig(cx);
    let rule = rule(&rig);
    let start = format!("forward:start:{}", rule.id);
    rig.click(cx, &start);
    answer(&rig, cx, Capability::Forwards, Approval::Once);
    // No window takes it, so the host answers.
    rig.wait_note(cx, "no open SSH session");

    // "This time" was for that start only.
    rig.events.borrow_mut().clear();
    rig.click(cx, &start);
    answer(&rig, cx, Capability::Forwards, Approval::Always);
    let host = rig.host.clone();
    let _window = cx.update(|app| {
        app.subscribe(&host, |host, event: &PluginHostEvent, app| match event {
            PluginHostEvent::SwitchForward {
                plugin_id, request, ..
            } => host.update(app, |host, _| {
                assert!(host.take_switch(plugin_id, *request));
                assert!(!host.take_switch(plugin_id, *request), "one window only");
                host.answer_switch(plugin_id, *request, Ok(()));
            }),
            PluginHostEvent::ReportForwards => host.update(app, |host, _| {
                host.report_forwards(vec![(
                    1,
                    ForwardReport {
                        state: ForwardState::Listening("127.0.0.1:5433".into()),
                        bytes_in: 7,
                        bytes_out: 9,
                    },
                )]);
            }),
            _ => {}
        })
    });
    rig.wait_note(cx, "ForwardDone((");
    assert!(rig.saw(|e| matches!(e, PluginHostEvent::Notify(_, n) if n.contains("Ok(())"))));
    ask(&rig, cx, "forward:list", "bytes-in: 7");
    ask(&rig, cx, "forward:start:99", "no forwarding rule 99");
}

#[gpui_kit::test]
fn a_new_rule_is_saved_only_when_the_user_agrees(cx: &mut TestAppContext) {
    let rig = server_rig(cx);
    rule(&rig);
    for allow in [false, true] {
        rig.events.borrow_mut().clear();
        rig.click(cx, "forward:create:3:8080");
        let PluginHostEvent::ConfirmForward {
            request,
            host_label,
            ..
        } = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ConfirmForward { .. }))
        else {
            unreachable!()
        };
        assert_eq!(host_label, "web");
        assert_eq!(rig.store.forward_rules().unwrap().len(), 1);
        rig.host.update(cx, |host, cx| {
            host.answer_new_forward(ID, request, allow, cx)
        });
        rig.wait_note(cx, if allow { "Ok(2)" } else { "denied by the user" });
    }
    let rules = rig.store.forward_rules().unwrap();
    let new = rules.iter().find(|r| r.id == 2).unwrap();
    assert!(!new.autostart);
    assert_eq!(new.bind_port, 8080);
    ask(&rig, cx, "forward:create:77:8080", "no saved host 77");
}

#[gpui_kit::test]
fn a_plugin_changes_only_its_own_snippets(cx: &mut TestAppContext) {
    let rig = server_rig(cx);
    let mut mine = Snippet {
        id: 0,
        name: "mine".into(),
        body: "ls".into(),
        tags: Vec::new(),
        package: String::new(),
    };
    rig.store.save_snippet(&mut mine).unwrap();
    ask(&rig, cx, "snippet:save:-:up:uptime", "SnippetSaved((");
    let made = rig.store.snippets().unwrap();
    let made = made.iter().find(|s| s.name == "up").unwrap().clone();
    assert_eq!(made.package, "Events");
    ask(&rig, cx, "snippet:list", "mine: true");
    ask(&rig, cx, &format!("snippet:save:{}:up2:w", made.id), "Ok(");
    assert_eq!(rig.store.snippet(made.id).unwrap().unwrap().body, "w");
    for call in ["save", "remove"] {
        let widget = format!("snippet:{call}:{}:x:y", mine.id);
        ask(&rig, cx, &widget, "isn't this plugin's");
    }
    assert_eq!(rig.store.snippet(mine.id).unwrap().unwrap().body, "ls");
    ask(&rig, cx, &format!("snippet:remove:{}", made.id), "Ok(())");
    assert!(rig.store.snippet(made.id).unwrap().is_none());
}

#[gpui_kit::test]
fn plugins_hear_about_failures_hosts_and_colors(cx: &mut TestAppContext) {
    let rig = server_rig(cx);
    let colors = |accent| ThemeColors {
        dark: true,
        background: 0,
        foreground: 0xffffff,
        accent,
    };
    rig.host.update(cx, |host, _| {
        host.session_failed(7, "connection refused");
        host.set_selected_host(Some(3));
        host.set_theme(colors(1));
    });
    rig.wait_note(cx, "connection refused");
    rig.wait_note(cx, "HostSelected(Some(3))");
    rig.wait_note(cx, "ThemeChanged");
    // The same again is no news.
    rig.events.borrow_mut().clear();
    rig.host.update(cx, |host, _| {
        host.set_selected_host(Some(3));
        host.set_theme(colors(1));
        host.set_selected_host(None);
    });
    rig.wait_note(cx, "HostSelected(None)");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::Notify(_, n) if n.contains("ThemeChanged"))));
}

#[gpui_kit::test]
fn a_command_brings_its_shortcut(cx: &mut TestAppContext) {
    let rig = server_rig(cx);
    ask(&rig, cx, "command:ctrl-alt-g", "command Ok(())");
    for _ in 0..100 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        let commands = rig.host.read_with(cx, |host, _| host.commands());
        if let Some(command) = commands.first() {
            assert_eq!(command.shortcut.as_deref(), Some("ctrl-alt-g"));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("no command");
}
