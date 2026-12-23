# Your first plugin

You'll make **Disk Check**: a button that asks the server you're on how full
its disk is and shows the answer. It takes about 15 minutes and covers the
whole path from an empty folder to a file others can install. Some Rust
helps; WebAssembly you don't need to know.

## 1. Get the tools

You need [Rust](https://rustup.rs), and Hexa itself.

```sh
rustup target add wasm32-wasip2
cargo install --git https://github.com/0xtbug/Hexa --branch dev cargo-hexa
```

## 2. Make a plugin

```sh
cargo hexa new disk-check --id com.example.disk-check
cd disk-check
cargo hexa build
```

You get a small plugin that already works:

| File | What it is |
|---|---|
| `plugin.toml` | The manifest: id, name, version, permissions. |
| `src/lib.rs` | Connects Hexa's events to your code. |
| `src/logic.rs` | Your logic as plain functions, easy to test. |
| `tests/plugin.rs` | Runs the built plugin in a fake Hexa. |

## 3. See it in Hexa

Leave this running; it rebuilds each time you save:

```sh
cargo hexa dev
```

In Hexa, open **Plugins → Load from folder (development)…** and pick the
`disk-check` folder. "Disk Check" appears in the status bar; click it for its
panel. From now on Hexa reloads the plugin after each build.

## 4. Ask for a permission

A plugin can do nothing it didn't ask for. This one runs a command on a
server, so change the end of `plugin.toml`:

```toml
[permissions]
ui = true
sessions = true
# Runs one read-only command: df -kP /
"remote.exec" = true
```

Hexa stops the plugin when its permissions change. Turn it on again on the
Plugins page and allow them.

## 5. Write the logic

Replace `src/logic.rs`. Nothing here knows about Hexa, so plain unit tests
cover it:

```rust
//! Reading the output of `df -kP /`.

/// How full the disk is, from 0 to 100.
pub fn percent_used(df: &str) -> Option<u8> {
    let line = df.lines().nth(1)?;
    line.split_whitespace()
        .nth(4)?
        .strip_suffix('%')?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DF: &str = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                      /dev/sda1 1000 420 580 42% /\n";

    #[test]
    fn reads_the_percentage() {
        assert_eq!(percent_used(DF), Some(42));
        assert_eq!(percent_used("not df"), None);
    }
}
```

## 6. Connect it

Replace `src/lib.rs`:

```rust
//! Disk Check: how full the disk of the server in front is.

mod logic;

use hexa_plugin_sdk::remote::{self, Output};
use hexa_plugin_sdk::ui::{self, Color, PanelBuilder};
use hexa_plugin_sdk::{Plugin, export_plugin, sessions};

struct DiskCheck;

impl Plugin for DiskCheck {
    fn init() -> Result<(), String> {
        ui::status(0, "Disk", Some("Open Disk Check"))?;
        panel().text("Open a server, then press Check.").show()
    }

    fn on_click(_id: String) {
        // Asking returns at once. The answer comes to on_exec_done.
        let asked = match sessions::active() {
            Some(session) => remote::exec(session.id, "df -kP /", 5_000).map(drop),
            None => Err("Open a server first.".into()),
        };
        let _ = match asked {
            Ok(()) => panel().text("Checking…").show(),
            Err(why) => panel().colored(why, Color::Warning).show(),
        };
    }

    fn on_exec_done(_request: u32, result: Result<Output, String>) {
        let used = result.and_then(|output| {
            logic::percent_used(&String::from_utf8_lossy(&output.stdout))
                .ok_or("This server has no df command.".into())
        });
        let _ = match used {
            Ok(used) => {
                let color = if used < 80 {
                    Color::Success
                } else {
                    Color::Danger
                };
                panel()
                    .meter("Disk", format!("{used}%"), f32::from(used) / 100.0, color)
                    .show()
            }
            Err(why) => panel().colored(why, Color::Warning).show(),
        };
    }
}

/// Every version of the panel starts with the button.
fn panel() -> PanelBuilder {
    PanelBuilder::new("Disk Check").button("check", "Check")
}

export_plugin!(DiskCheck);
```

Save, open an SSH session in Hexa, and press **Check**. Hexa asks whether
the plugin may run commands on that server. Then the bar appears.

Three things to notice, since every plugin works this way:

- **Nothing waits.** `remote::exec` returns at once, and the answer comes to
  `on_exec_done`. The same goes for files, web requests and dialogs.
- **You describe the panel; Hexa draws it.** Showing a panel again replaces
  it.
- **The user decides.** When they press Deny, `on_exec_done` gets an error.
  Show it, or do without.

If something doesn't work, press **Inspect** on the plugin's card: it lists
every event and call with its result.

## 7. Test the whole plugin

Replace `tests/plugin.rs`. The harness runs the built plugin in Hexa's real
sandbox, with a server you make up:

```rust
//! Disk Check against a fake server. Run `cargo hexa build` first.

use std::time::Duration;

use hexa_plugin_test::{Harness, ssh, wasm_path};

fn checked(approve: bool) -> String {
    let mut h = Harness::load(wasm_path!()).expect("build the plugin first: cargo hexa build");
    h.on_exec("df -kP /", "Filesystem Size\n/dev/sda1 1000 910 90 91% /\n");
    h.approve_hosts(approve);
    h.session_active(ssh("web-1"));
    h.click("check");
    h.advance(Duration::ZERO); // the answer arrives
    h.panel_json()
}

#[test]
fn shows_how_full_the_disk_is() {
    assert!(checked(true).contains("91%"));
}

#[test]
fn says_when_the_user_denied_it() {
    assert!(checked(false).contains("denied"));
}
```

```sh
cargo hexa build && cargo test
```

## 8. Give it to others

```sh
cargo hexa check
cargo hexa pack
```

`com.example.disk-check-0.1.0.hexa-plugin` is the file to share; people open
it with **Plugins → Install from file…**. To put it in Hexa's catalog, see
[Publishing](publishing.md).

## Where next

- [Widgets](widgets.md): everything a panel or tab can show.
- [API reference](api.md): every call and event, with sample code.
- [Examples](https://github.com/0xtbug/Hexa-plugins/tree/main/examples):
  small plugins, one topic each.
