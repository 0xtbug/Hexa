# Testing and debugging

## While you write

`cargo hexa dev` rebuilds whenever `src/`, `Cargo.toml` or `plugin.toml`
change. In Hexa, **Plugins → Load from folder (development)…** loads the
folder, marks the plugin "dev", and reloads it within half a second of each
build. It takes the place of an installed plugin with the same id until you
press **Unload**. If a build asks for new permissions, Hexa stops the plugin
and you turn it on again.

- **Inspect**, on the plugin's card, shows the last 500 events and calls,
  with arguments, results and time taken, and the end of the log.
- **Open log** opens the plugin's log file. It has your `host::log` lines,
  panics, what the plugin prints, and every command, request and program it
  ran. It starts over at 1 MB.
- An error returned from `run_command` is shown to the user and the plugin
  keeps running. A panic stops it until **Restart**.
- Hexa compiles a plugin once and keeps the result; a changed `plugin.wasm`
  is compiled again, so the first start after a build is slower.

## Automated tests

Keep the logic in plain functions and test those with `#[test]` as usual.
For the rest, [`hexa-plugin-test`](../../crates/plugin/test) runs the built
plugin in Hexa's real sandbox, with its time and memory limits, against a
clock, sessions, servers and dialogs you control:

```rust
use std::time::Duration;
use hexa_plugin_test::{Harness, ssh, wasm_path};

#[test]
fn shows_cpu() {
    let mut h = Harness::load(wasm_path!()).unwrap();
    h.on_exec("cat /proc/stat", "cpu  10 0 5 100\n");
    h.session_active(ssh("web-1"));
    h.advance(Duration::from_secs(2)); // its timer runs the command
    h.advance(Duration::ZERO); // the answer arrives
    assert_eq!(h.status_text(0).as_deref(), Some("CPU 10%"));
}
```

Run `cargo hexa build` before `cargo test`: the tests load
`target/hexa/plugin.wasm`.

A plugin starts with every permission it asks for. `grant(&["ui"])` narrows
them, and `approve_hosts(false)` makes the user say no to every server.

| To play | Set up or do | Look at |
|---|---|---|
| Time | `advance` | |
| The user | `click`, `input`, `toggle`, `status_click`, `run_command`, `answer_confirm`, `answer_prompt` | `status_text`, `panel`, `panel_by_id`, `panel_json`, `notifications`, `commands` |
| Tabs and menus | `close_tab`, `pick_menu`, `pick_file_menu` | `tab`, `open_tabs`, `menu` |
| Sessions | `session_active`, `sessions`, `session_failed` | `open_sessions` |
| Commands on servers | `on_exec`, `on_exec_output`, `on_exec_error` | `execs` |
| Terminals | `terminal_output`, `set_cursor_line`, `set_login` | `watched`, `typed`, `passwords_sent`, `highlights` |
| Typed lines | `type_line`, `enter_line` | `line_answer`, `suggestion` |
| Its own terminals | `type_into_terminal`, `resize_terminal`, `close_terminal` | `terminals`, `terminal_text`, `terminal_finished` |
| Files on servers | `remote_file` | `remote_file_data`, `file_reloads` |
| Hosts | `saved_hosts`, `select_host`, `sync_result`, `set_credential` | `hosts`, `synced` |
| Port forwarding, snippets | `forward_rules`, `saved_snippets` | `forwards`, `snippets` |
| The web | `on_http`, `on_http_response`, `on_http_error` | `fetches` |
| Sockets | `on_socket`, `on_socket_error`, `socket_receive`, `socket_close` | `sockets`, `socket_sent` |
| Programs | `on_program`, `on_program_output`, `on_program_error`, `program_prints`, `program_exits` | `programs`, `running_programs`, `program_input` |
| This PC | `set_local`, `copy`, `pick_file` | `clipboard`, `saved_files`, `files_dir` |
| Other plugins | `receive_message` | `messages` |
| Looks | `set_theme`, `tick` | `look`, `icons`, `pages`, `backdrop`, `decor` |
| The plugin itself | `set_vault_locked` | `stored`, `log_lines`, `trace`, `stopped` |

Answers from `on_…` go to the calls that start with the text you give; the
answer reaches the plugin with the next `advance`. The
[examples](https://github.com/0xtbug/Hexa-plugins/tree/main/examples) all
have tests to copy from.
