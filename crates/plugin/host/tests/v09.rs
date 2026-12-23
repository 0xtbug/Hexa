//! The 0.9 calls through a real host: terminals of the plugin's own, typed
//! lines, programs on this PC, the clipboard, and Hexa's look and pages.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::collections::HashMap;

use common::{ID, Rig, own_rig, web};
use gpui_kit::{ClipboardItem, TestAppContext};
use hexa_plugin_host::{
    Approval, Capability, GrantKey, Line, LineAnswer, Page, PluginHostEvent, SessionInfo,
    SessionKind, TerminalStart,
};

/// The shell every system has, as a program to run.
const TOOL: &str = if cfg!(windows) { "cmd" } else { "sh" };
/// Its option for a command line.
const LINE: &str = if cfg!(windows) { "/c" } else { "-c" };
/// The variable the fixture sets.
const VARIABLE: &str = if cfg!(windows) {
    "%HEXA_TEST%"
} else {
    "$HEXA_TEST"
};

fn clear(rig: &Rig) {
    rig.events.borrow_mut().clear();
}

/// Clicks and waits for the notification that holds `want`.
fn ask(rig: &Rig, cx: &mut TestAppContext, widget: &str, want: &str) {
    clear(rig);
    rig.click(cx, widget);
    rig.wait_note(cx, want);
}

fn approve(rig: &Rig, cx: &mut TestAppContext, capability: Capability, approval: Approval) {
    rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::ApproveHost { capability: c, .. } if *c == capability),
    );
    rig.host.update(cx, |host, _| {
        host.answer_host(ID, capability, GrantKey::Host(3), approval)
    });
}

/// Takes the terminal the plugin asked for and gives it `session`.
fn take(rig: &Rig, cx: &mut TestAppContext, session: u64) -> TerminalStart {
    let event = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::OpenTerminal { .. }));
    let PluginHostEvent::OpenTerminal { request, start, .. } = event else {
        unreachable!()
    };
    rig.host.update(cx, |host, _| {
        assert!(host.take_terminal(ID, request));
        assert!(!host.take_terminal(ID, request), "taken twice");
        host.answer_terminal(ID, request, Ok(session));
        let own = SessionInfo {
            id: session,
            kind: SessionKind::Plugin,
            host_id: None,
            label: "own".into(),
            connected: true,
        };
        host.set_sessions(Some(session), vec![web(7), own], HashMap::new());
    });
    start
}

#[gpui_kit::test]
fn a_plugin_draws_its_own_terminal(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    // Without a window to open it the plugin hears so.
    ask(&rig, cx, "term:plugin", "TerminalOpened");
    rig.wait_note(cx, "no Hexa window");

    clear(&rig);
    rig.click(cx, "term:plugin");
    assert!(matches!(take(&rig, cx, 40), TerminalStart::Plugin));
    rig.wait_note(cx, "TerminalOpened");
    rig.click(cx, "term:write:40:hello");
    rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::TerminalData { session: 40, data } if data == b"hello"),
    );
    rig.host.update(cx, |host, _| {
        host.terminal_resized(40, 90, 20);
        host.terminal_input(40, b"xy".to_vec());
    });
    rig.wait_note(cx, "TerminalResized((40, 90, 20))");
    rig.wait_note(cx, "TerminalInput((40, [120, 121]))");
    rig.click(cx, "term:finish:40:bye");
    rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::TerminalFinish { session: 40, message: Some(m) } if m == "bye"),
    );
    // Closing its own needs no permission and no question.
    rig.click(cx, "session:close:40");
    rig.wait_for(cx, |e| {
        matches!(e, PluginHostEvent::CloseSession { session: 40 })
    });
    rig.host.update(cx, |host, _| {
        host.set_sessions(Some(7), vec![web(7)], HashMap::new());
    });
    rig.wait_note(cx, "TerminalClosed(40)");
}

#[gpui_kit::test]
fn a_terminal_ends_with_its_plugin(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    rig.click(cx, "term:plugin");
    take(&rig, cx, 40);
    rig.host
        .update(cx, |host, cx| host.set_enabled(ID, false, cx).unwrap());
    rig.wait_for(cx, |e| {
        matches!(e, PluginHostEvent::TerminalFinish { session: 40, .. })
    });
}

#[gpui_kit::test]
fn a_remote_terminal_needs_the_host_approved(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    rig.click(cx, "term:remote:7:docker exec -it db sh");
    approve(&rig, cx, Capability::RemoteExec, Approval::Deny);
    rig.wait_note(cx, "denied by the user");
    clear(&rig);
    rig.click(cx, "term:remote:7:docker exec -it db sh");
    approve(&rig, cx, Capability::RemoteExec, Approval::Once);
    let TerminalStart::Remote { session, command } = take(&rig, cx, 41) else {
        panic!("not remote");
    };
    assert_eq!((session, command.as_str()), (7, "docker exec -it db sh"));
    // "This time" lasts for the session, as with commands.
    clear(&rig);
    rig.click(cx, "term:remote:7:top");
    rig.wait_for(cx, |e| matches!(e, PluginHostEvent::OpenTerminal { .. }));
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveHost { .. })));
}

#[gpui_kit::test]
fn typed_lines_go_to_the_plugin_once_allowed(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    let line = Line {
        session: 7,
        text: "$ rm -rf x".into(),
        input: Some("rm -rf x".into()),
    };
    rig.host.update(cx, |host, _| host.line_entered(1, &line));
    rig.click(cx, "line:watch:7");
    approve(&rig, cx, Capability::TerminalIntercept, Approval::Always);
    rig.wait_note(cx, "InterceptDone");
    assert!(
        !rig.saw(|e| matches!(e, PluginHostEvent::Notify(_, n) if n.contains("LineEntered"))),
        "a line from before the approval reached the plugin"
    );
    rig.host.read_with(cx, |host, _| {
        assert!(host.guarded_sessions().contains(&7));
        host.line_changed(&line);
    });
    rig.wait_note(cx, "LineChanged");

    // The fixture holds every line; a click then answers it.
    clear(&rig);
    rig.host.update(cx, |host, _| host.line_entered(12, &line));
    let held = |answer: LineAnswer| move |e: &PluginHostEvent| matches!(e, PluginHostEvent::LineAnswer { session: 7, line: 12, answer: a } if *a == answer);
    rig.wait_for(cx, held(LineAnswer::Hold));
    rig.click(cx, "line:replace:2:ls");
    rig.wait_for(cx, held(LineAnswer::Replace("ls".into())));

    rig.click(cx, "line:suggest:7: --help");
    rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::Suggest { session: 7, text: Some(t) } if t == " --help"),
    );
    // Taking the host back stops it at once.
    rig.host.update(cx, |host, _| {
        assert_eq!(host.host_grants(ID, Capability::TerminalIntercept).len(), 1);
        host.revoke_host(ID, Capability::TerminalIntercept, 3)
            .unwrap();
        assert!(host.guarded_sessions().is_empty());
    });
}

fn asked_about(rig: &Rig, cx: &mut TestAppContext) -> String {
    let event = rig.wait_for(cx, |e| matches!(e, PluginHostEvent::ApproveProgram { .. }));
    match event {
        PluginHostEvent::ApproveProgram { program, path, .. } => {
            assert_eq!(program, TOOL);
            path
        }
        _ => unreachable!(),
    }
}

#[gpui_kit::test]
fn a_program_runs_once_the_user_allows_it(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    let echo = format!("run:{TOOL}:{LINE},echo {VARIABLE}");
    rig.click(cx, &echo);
    let path = asked_about(&rig, cx);
    assert!(std::path::Path::new(&path).is_absolute(), "{path}");
    rig.settle(cx);
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::Notify(_, n) if n.contains("ProgramDone"))));
    rig.host.update(cx, |host, cx| {
        host.answer_program(ID, TOOL, Approval::Always, cx)
    });
    // "from plugin", from the variable the plugin set.
    rig.wait_note(cx, "102, 114, 111, 109, 32, 112, 108, 117, 103, 105, 110");
    // Remembered, apart from the servers, and it runs without asking.
    let grants = rig.host.read_with(cx, |host, _| {
        assert!(host.server_grants(ID).is_empty());
        host.program_grants(ID)
    });
    assert_eq!((grants.len(), grants[0].program.as_str()), (1, TOOL));
    clear(&rig);
    rig.click(cx, &echo);
    rig.wait_note(cx, "ProgramDone");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveProgram { .. })));

    // One that keeps running talks both ways, until the grant is revoked.
    clear(&rig);
    let start = if cfg!(windows) {
        format!("start:{TOOL}:/q")
    } else {
        format!("start:{TOOL}")
    };
    rig.click(cx, &start);
    let said = rig.wait_for(
        cx,
        |e| matches!(e, PluginHostEvent::Notify(_, n) if n.starts_with("start Ok(")),
    );
    let PluginHostEvent::Notify(_, said) = said else {
        unreachable!()
    };
    let id: u32 = said
        .trim_start_matches("start Ok(")
        .trim_end_matches(')')
        .parse()
        .unwrap();
    rig.click(cx, &format!("program:write:{id}:echo zz\n"));
    rig.wait_note(cx, "122, 122");
    rig.host
        .update(cx, |host, _| host.revoke_program(ID, &grants[0]).unwrap());
    rig.wait_note(cx, "no longer allows");
    clear(&rig);
    rig.click(cx, &echo);
    asked_about(&rig, cx);
}

#[gpui_kit::test]
fn a_denied_program_stays_denied_and_a_terminal_gets_the_file(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    rig.click(cx, &format!("term:local:{TOOL}"));
    let path = asked_about(&rig, cx);
    rig.host.update(cx, |host, cx| {
        host.answer_program(ID, TOOL, Approval::Once, cx)
    });
    let TerminalStart::Program(program) = take(&rig, cx, 42) else {
        panic!("not a program");
    };
    assert_eq!(program.path.display().to_string(), path);

    let rig = own_rig(cx, TOOL);
    let run = format!("run:{TOOL}:{LINE},exit");
    rig.click(cx, &run);
    asked_about(&rig, cx);
    rig.host.update(cx, |host, cx| {
        host.answer_program(ID, TOOL, Approval::Deny, cx)
    });
    rig.wait_note(cx, "denied by the user");
    ask(&rig, cx, &run, "denied by the user");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::ApproveProgram { .. })));
}

#[gpui_kit::test]
fn a_program_that_is_not_installed_is_said(cx: &mut TestAppContext) {
    let rig = own_rig(cx, "hexa-no-such-tool");
    ask(&rig, cx, "run:hexa-no-such-tool", "isn't installed");
}

#[gpui_kit::test]
fn the_clipboard_is_read_only_in_front(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    ask(&rig, cx, "clip:write:from plugin", "clip Ok");
    rig.settle(cx);
    let text = cx.read_from_clipboard().and_then(|i| i.text());
    assert_eq!(text.as_deref(), Some("from plugin"));
    ask(&rig, cx, "clip:read", "no Hexa window is in front");

    let (_, window) = cx.add_window_view(|_, _| gpui_kit::Empty);
    window.update(|window, cx| {
        window.activate_window();
        cx.write_to_clipboard(ClipboardItem::new_string("secret".into()));
    });
    ask(&rig, window, "clip:read", "secret");
    rig.host.read_with(window, |host, _| host.copied("picked"));
    rig.wait_note(window, "Copied(\"picked\")");
}

#[gpui_kit::test]
fn the_look_and_pages_last_while_the_plugin_runs(cx: &mut TestAppContext) {
    let rig = own_rig(cx, TOOL);
    rig.click(cx, "tab:set:notes");
    ask(&rig, cx, "look:101820:f0f0f0", "look Ok");
    ask(&rig, cx, "page:replace:notes", "page Ok");
    rig.wait_for(cx, |e| matches!(e, PluginHostEvent::CustomChanged));
    rig.host.update(cx, |host, cx| {
        let look = host.look().unwrap();
        assert_eq!(look.dark.unwrap().background, Some(0x101820));
        let (plugin, change) = host.page_change(Page::Snippets).unwrap();
        assert_eq!((plugin, change.title.as_deref()), (ID, Some("Notes")));
        assert_eq!(host.customizing(), (true, true));
        // The user's switch puts Hexa's own back, and is remembered.
        host.set_customizing(false, cx);
        assert!(host.look().is_none() && host.page_change(Page::Snippets).is_none());
        assert_eq!(host.customizing(), (false, true));
        host.set_customizing(true, cx);
        assert!(host.look().is_some());
    });
    ask(&rig, cx, "page:new:notes", "page Ok");
    rig.settle(cx);
    rig.host.read_with(cx, |host, _| {
        assert!(host.page_change(Page::Snippets).is_none(), "replaced");
        assert_eq!(host.plugin_pages()[0].title, "Mine");
    });
    clear(&rig);
    rig.host
        .update(cx, |host, cx| host.set_enabled(ID, false, cx).unwrap());
    rig.wait_for(cx, |e| matches!(e, PluginHostEvent::CustomChanged));
    rig.host.read_with(cx, |host, _| {
        assert!(host.look().is_none() && host.plugin_pages().is_empty());
        assert_eq!(host.customizing(), (true, false));
    });
}
