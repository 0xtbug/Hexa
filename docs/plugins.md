# Plugins

Status: plugin API **0.7** is implemented: palette commands, notifications, encrypted storage, decorations, timers, sessions, local and server stats, a status bar, up to four panels and dialogs, reading terminal output (local shells and serial ports included), typing the login password at a prompt, typing into terminals, reading and syncing hosts, HTTPS requests to listed hosts, a private folder and file dialogs, asking for a saved password, files on servers over SFTP, port forwarding rules, snippets, the window backdrop and color themes, with tools for authors: `cargo hexa`, a development mode with an inspector, and a test harness. Hexa runs 0.7 plugins only; a plugin built for 0.6 is refused at install and must be rebuilt with the 0.7 SDK. One record changed: `commands.command` has a `shortcut` (`None` for no shortcut); the rest of 0.7 is new. Everything after [Goals](#goals) is the design for later phases; names in those WIT sketches will change. The exact interfaces are in [`crates/plugin/runtime/wit/v0.7`](../crates/plugin/runtime/wit/v0.7).

Plugins live in their own repository, [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins): System Monitor, Auto Sudo, Proxmox Import and the examples (Hello Command, Snow Cat) are there.

## What plugins can do in 0.7

| Interface | Permission | Risk | What it does |
|---|---|---|---|
| `host` | none | | `log` to the plugin's log file, `notify` in Hexa's window. |
| `commands` | `commands` (granted) | | Add entries to the `Ctrl+K` / `⌘K` palette, shown as "Plugin name: title", each with an optional suggested shortcut. |
| `storage` | `storage` (granted) | | A key/value store of up to 1 MB per plugin, encrypted with the vault key. While the vault is locked, `get` returns nothing and `set` fails. |
| `timers` | none | | `set-interval` and `set-timeout` (at least 250 ms), delivered as `timer` events. |
| `ui` | `ui` (granted) | | Up to 3 status bar items (80 characters each); up to 4 panels in the side bar, each with an id, built from headings, text, stats, bars, charts (120 points), buttons, inputs, toggles, separators, clickable rows (100 per list) and images from the plugin's `assets/` folder (200 widgets, redrawn at most 10 times a second per plugin); confirm and prompt dialogs. |
| `sessions` | `sessions` (granted) | | The open sessions (SSH, Telnet, serial, local) and which tab is active, never addresses or credentials. |
| `local` | `local.stats` (asked) | | This PC's CPU, memory, swap, disks, network totals and uptime, sampled once a second. |
| `remote` | `remote.exec` (asked) | **high** | Run a command on an SSH session's server and get its exit code, stdout and stderr (1 MB each). Hexa asks once per server; see below. |
| `decorations` | `decorations` (asked) | | Particles (snow) and pixel-art sprites drawn over the window by Hexa, at most 500 particles and 16 sprites per plugin. |
| `terminal` | `terminal.read` (asked) | **high** | `watch` and `unwatch` any session's output (SSH, Telnet, serial, local shell), approved per host like `remote.exec`, or per session for those with no saved host. |
| `terminal` | `terminal.password` (asked) | **high** | `send-password`: Hexa types the session's saved login password at the prompt on screen. The plugin never sees it. |
| `hosts` | `hosts.write` (asked) | | `sync`: make the plugin's own host group hold a list of hosts (up to 2,000), each with a key, label, address, port, username and tags. |
| `terminal` | `terminal.write` (asked) | **high** | `send-input`: type text (up to 64 KB a call) into any session, approved per host like `remote.exec`, or per session for those with no saved host. |
| `hosts` | `hosts.read` (asked) | | `list`: the saved hosts with id, label, address, port, username, group and tags; never passwords or keys. |
| `sftp` | `sftp.read` (asked) | **high** | `list`, `stat` and `read` files on an SSH session's server (up to 5,000 entries and 8 MB a call), approved per server. |
| `sftp` | `sftp.write` (asked) | **high** | `write`, `create-folder`, `rename`, `remove` (one file or empty folder) and `set-permissions`, approved per server apart from reading. |
| `forwards` | `forwards` (asked) | **high** | `list` the port forwarding rules, `start` and `stop` one (approved per server), and `create` one (the user confirms each). |
| `snippets` | `snippets.read` (asked) | | `list`: every saved snippet. |
| `snippets` | `snippets.write` (asked) | | `save` and `remove` the plugin's own snippets, up to 200 of 64 KB. |
| `http` | `network` (asked) | **high** | `fetch`: an HTTPS request to a host listed under `network` in `plugin.toml`, or, with `network-ask = true`, to a server the user approves. |
| `files` | `files` (asked) | | `read`, `write`, `remove` and `list` in the plugin's own folder; `pick-open` and `pick-save` show Hexa's file dialogs. |
| `secrets` | `secrets.request` (asked) | **high** | `request-password`: ask for a saved host's login name and password; the user allows or denies each request. |
| `appearance` | `appearance` (asked) | | `set-backdrop`: the window background (opaque, transparent, blurred, Mica, Mica Alt) and its opacity. The same permission lets the color schemes listed under `themes` in `plugin.toml` appear in Hexa. |

A plugin exports `init`, `run-command` (one of its commands was picked), `tick` (about 10 times a second while it has decorations) and `on-event` for these events:

| Event | When |
|---|---|
| `timer(id)` | An interval or timeout is due. |
| `session-activated(session?)` | Another tab came to the front (none when it isn't a session). |
| `session-opened(session)` / `session-closed(id)` | A session opened or closed. |
| `exec-done(request, result)` | A `remote.exec` command ended, failed, timed out or was denied. |
| `click(id)` / `input-changed(id, value)` / `toggled(id, on)` | The user used a panel widget. |
| `status-clicked(slot)` | The user clicked a status item. |
| `confirmed(id, yes)` / `prompted(id, value?)` | A dialog closed; closing it without answering is no / none. |
| `watch-done(request, result)` | A `watch` was allowed (the output follows) or denied. |
| `terminal-output(session, text)` | A watched session printed `text`. |
| `password-sent(request, result)` | Hexa typed the password, or says why it didn't. |
| `synced(request, result)` | A `sync` finished: how many hosts were added, updated and removed. |
| `input-sent(request, result)` | Hexa typed the text, or says why not ("denied by the user", "the session is closed"). |
| `hosts-listed(request, result)` | The saved hosts, or "the vault is locked". |
| `http-done(request, result)` | The response's status, headers and body, or why the request failed. |
| `file-picked(request, result)` / `file-saved(request, result)` | The user picked a file (its name and bytes) or saved one (its name), or cancelled. |
| `credential(request, result)` | The login name and password, or why not. |
| `session-failed(id, reason)` | A session couldn't connect or lost its connection (`sessions`). |
| `host-selected(id?)` | The user picked a host on the Hosts page, or none (`hosts.read`). |
| `theme-changed(colors)` | The window's colors: once after the plugin starts, then on every change. |
| `sftp-listed` / `sftp-stat-done` / `sftp-read-done` (request, result) | The entries, one entry, or a file's bytes. |
| `sftp-done(request, result)` | A `write`, `create-folder`, `rename`, `remove` or `set-permissions` ended. |
| `forwards-listed(request, result)` | The rules with their state and byte counts, or "the vault is locked". |
| `forward-done(request, result)` / `forward-created(request, result)` | A start or stop ended; a new rule's id, or why there is none. |
| `snippets-listed` / `snippet-saved` / `snippet-removed` (request, result) | The snippets, the saved one's id, or nothing. |

Calls that wait on something (a command on a server, a dialog) return a request id at once and answer with an event, so a plugin never blocks Hexa.

**Commands on servers.** The first time a plugin runs a command on a server, Hexa asks: allow always, allow once, or deny. "Always" is kept per saved host and listed on the Plugins page under "Runs commands on", with a Revoke button; quick connections only get once or deny. At most 4 commands per plugin run at a time. Every command is written to the plugin's log with the session it ran on. The install dialog shows `remote.exec` in red: it can run any command on the servers you approve.

**Shortcuts.** A command may suggest a `shortcut` such as `ctrl-alt-g` or `secondary-shift-f5`: at least two of `ctrl`, `alt`, `shift` and `secondary` (⌘ on macOS, Ctrl elsewhere), then a letter, a digit or `f1` to `f12`; anything else makes `register` fail. Hexa drops the suggestion when the keys already do something, so a plugin never takes a shortcut over. The commands are listed in **Settings → Shortcut** under "Plugins", where the user changes or removes their shortcuts like any other.

**Files on servers.** The `sftp` calls work on SSH sessions, over the session's own connection. The first read and the first change on a server each ask, and both are listed on the Plugins page with Revoke. A path is absolute or relative to the login folder. `remove` never deletes what a folder holds. Calls run up to 4 at a time per plugin (32 may wait) and end after 120 s. Each is written to the plugin's log with its path, never with the file's contents.

**Port forwarding.** `start` needs an open SSH session to the rule's host, and answers once the rule listens or fails. `stop` works in whichever window runs it. "Allow this time" covers one start or stop. `create` shows the whole rule in a dialog every time; an allowed rule is saved but not started, and never starts on its own unless the user turns that on.

**Snippets.** New ones go into a folder named after the plugin. A plugin can change or remove only what it made (`mine` in the list); removing the plugin leaves its snippets with the user.

**Reading terminals.** `watch` works on every kind of session. The first watch on a server asks, as for commands, with its own answer: allowing commands on a server doesn't allow reading its terminal. "Always" is listed on the Plugins page under "Reads terminal on". Output comes as text with escape sequences removed and `\r\n` turned into `\n`, gathered per session and sent at most every 100 ms, at most 64 KB at a time; past that, the oldest text is dropped and the batch starts with `[… N bytes skipped]`. Revoking a server or closing the session stops the output at once, text not yet sent included. A local shell or serial port has no saved host, so Hexa asks again for each session and offers only "allow once"; the dialog says in red that a local shell runs commands on this PC with the user's rights, outside the plugin's sandbox.

**Typing the password.** `send-password` only works on an SSH or Telnet session the plugin watches. Hexa then checks, in order: the session is open; it logged in with a saved vault identity (not a password typed on the connection page); the vault is unlocked; the identity is a password, not a key; and the line under the cursor ends with `:`, mentions "password", and, if it says "password for <name>", names the user the session logged in as; ssh's own `user@host's password:` prompt is always refused, since it logs in to another server. Only then does it type the password and Enter. Each failure answers with its reason, such as "the vault is locked" or "the prompt is for another user". Two risks remain, and the install dialog's red label is there for them: after a nested `ssh` to another server as a user of the same name, that server's sudo prompt gets this session's password, and any program can print a line that looks like a prompt.

**Host groups.** `sync(group, via, entries)` makes the plugin's group `group` hold exactly `entries`: hosts are added for new keys, updated when their label, address, port, username or tags changed, and deleted when their key is gone. New hosts connect through the host of session `via` (a jump host), none for a quick connection. Hexa never touches hosts the user made, hosts moved out of the group, or what the user changed on a synced host (identity, color, snippet and the rest); set the username and identity once on the group. The vault must be unlocked, since host names and addresses are encrypted. Hexa notifies "Plugin: 3 added, 1 updated, 0 removed" and refreshes the host list. Removing the plugin keeps the hosts and the group as ordinary ones.

**Window background and themes.** `set-backdrop(backdrop, opacity)` changes every Hexa window at once and is saved as if the user had picked it in **Settings → Appearance → Window background**; Hexa says which plugin changed it, and the user changes it back there (removing the plugin doesn't undo it). `opacity` is how solid the window's own surfaces stay (background, title bar, tab bar, side bar and lists; dialogs, menus and buttons stay solid); values from 0.0 to 1.0 are accepted and raised to 0.5, anything else fails. Mica and Mica Alt need Windows 11; elsewhere they show as blurred. Color schemes are files, not calls: list them in `plugin.toml` as `themes = ["assets/ocean.json"]`, in the format of Hexa's [`themes/terminal.json`](../themes/terminal.json) (up to 32 schemes per file). While the plugin is enabled, they appear in every scheme list (Terminal appearance, the host form), and since Hexa takes its window colors from the session in front, they theme the whole window. A scheme whose name is already taken (built-in, the user's themes folder, another plugin) is skipped with a line in the plugin's log. Disabling or removing the plugin removes its schemes; sessions using one go back to Hexa's own colors at the next start, and get it back if the plugin returns.

**Typing into terminals.** `send-input` sends text as if typed, including `\r` for Enter and control characters, so it can run any command the logged-in user can. It works on every kind of session, asks per server like `remote.exec` with its own answer (per session, "once" only, for local shells and serial ports, as for watching), and "Always" is listed on the Plugins page under "Types into terminals on". It doesn't need a watch: a plugin can type without reading.

**Panels.** `set-panel(id, title, widgets)` shows or replaces the panel `id` (1 to 32 lowercase letters, digits and dashes) and `clear-panel(id)` removes it. A plugin shows at most 4 at once; a fifth id fails until one is cleared. The side bar lists every plugin's panels by plugin name and title. A status item's `opens-panel` names the panel a click opens (`none` opens nothing). A `rows` widget is a list of up to 100 rows, each with a title, an optional detail line under it and an optional text on the right; clicking one sends `click(row id)`. An `image` widget shows a file from the plugin's own `assets/` folder (PNG, JPEG, GIF, WebP or SVG, at most 1 MB) at 1 to 512 pixels each way; Hexa checks the file when the panel is set, and a path outside `assets/` fails. In the harness, `panel()` is the panel `main` and `panel_by_id(id)` any other.

**Saved hosts.** `hosts.list` answers with every saved host, including ones other plugins synced, with its id, label, address, port, username, group name and tags. Passwords, keys and identities are never part of it. Since labels and addresses are encrypted, it fails with "the vault is locked" while the vault is locked.

**HTTP.** `fetch` only goes to the hosts listed in `plugin.toml`, such as `network = ["api.github.com", "*.example.com"]`, where `*.` matches subdomains but not the name itself. URLs must be `https://`, with no user name or password in them; redirects are not followed (a `3xx` comes back as it is). Methods are GET, HEAD, POST, PUT, PATCH and DELETE. Requests and responses carry at most 1 MB of body (a longer response is cut), each request may take 30 s, and a plugin may have 4 in flight. Every request is written to the plugin's log. Hexa runs them with the system's `curl`, which ships with Windows 10 and later, macOS and most Linux systems, ignoring the user's `.curlrc`.

**Servers the user approves.** A plugin that talks to the user's own server, such as a Proxmox node at `192.168.1.10:8006`, can't list it in advance. With `network-ask = true` in `plugin.toml` (and the `network` permission; the `network` list may then be empty), `fetch` also accepts a host name, an IPv4 address or a bracketed IPv6 address with any port. The first request to such a server makes Hexa read the server's certificate and ask the user, showing its SHA-256 fingerprint to compare with the one the server shows. Self-signed certificates are fine: on Allow, Hexa pins the server's public key, and every later request runs with that pin, so a server whose key changes fails with "the certificate of … changed" until the user removes it on the Plugins page (under "Reaches") and allows it again. Requests wait for the answer and count toward the 4 in flight. Deny fails them, and later ones to that server, until the plugin restarts. The approved servers are stored sealed with the vault key, so while the vault is locked those requests fail with "the vault is locked".

**Files.** With `files`, a plugin gets a folder of its own, `plugin-data/<id>` in Hexa's data folder, made on first write. Paths are relative, with `/` between parts; `..`, `\`, `:` and absolute paths fail. A file may hold 8 MB and the folder 64 MB. Removing the plugin deletes the folder. `pick-open(title)` shows the open dialog and gives the plugin the chosen file's name and bytes (at most 8 MB), and `pick-save(name, data)` shows the save dialog and writes the bytes where the user says; the plugin never learns the folder. Cancelling answers "cancelled".

**Saved passwords.** `request-password(host, reason)` shows a dialog naming the plugin, the host and the plugin's reason (at most 300 characters), with Allow and Deny. Nothing is remembered: every request asks. On Allow, the plugin gets the host's login name and password from the vault, which must be unlocked; a host that logs in with a key answers "the host logs in with a key; plugins only get passwords". Once a plugin has a password it can keep it or send it anywhere `network` lets it, which is why the install dialog shows `secrets.request` in red.

**Limits.** `init` may run 1 s, `run-command` and each event 200 ms, and `tick` 5 ms; memory is capped at 64 MB, and a `.hexa-plugin` file may unpack to at most 64 MB. A plugin that runs over a limit, runs out of memory, or panics is stopped and shows as stopped on the Plugins page until you press Restart; Hexa keeps running. Plugins get no other file system, network, environment, or vault access: only the interfaces above, plus a clock and random numbers.

## Authoring plugins

You need Rust, the WebAssembly target and `cargo hexa`:

```sh
rustup target add wasm32-wasip2
cargo install --git https://github.com/0xtbug/Hexa --branch dev cargo-hexa
```

| Command | What it does |
|---|---|
| `cargo hexa new <name> [--id <id>]` | A new plugin from [the template](../crates/plugin/cli/template): a status item, a panel with a button, unit and harness tests, and a CI workflow that publishes a release on a `v*` tag. |
| `cargo hexa check` | Lists every problem in `plugin.toml` and the theme files it names at once, and warns when `Cargo.toml` won't build a `cdylib`. |
| `cargo hexa build` | Builds for `wasm32-wasip2` and copies the result to `target/hexa/plugin.wasm`. |
| `cargo hexa pack [--key <file>]` | Builds, then writes `<id>-<version>.hexa-plugin`: `plugin.toml`, `plugin.wasm` and `assets/`. With `--key` (or the key's contents in `HEXA_AUTHOR_KEY`), also `plugin.sig`, signed with your author key. |
| `cargo hexa keygen <file>` | Writes a new signing key to `file` and prints its public key: an author key for `pack`, or the catalog's key. |
| `cargo hexa dev` | Rebuilds whenever `src/`, `Cargo.toml` or `plugin.toml` change. |

In `plugin.toml`, set `id` (lowercase letters, digits, dots and dashes; use a domain you own, such as `com.example.weather`), `name`, `version`, `description`, the permissions the plugin needs, and `themes` if it ships color schemes; keep `api = "0.7"`. Then implement `hexa_plugin_sdk::Plugin` for a type and pass it to `export_plugin!`. Every method has a default, so implement only what you use: `on_timer`, `on_exec_done`, `on_click` and the other `on_*` methods each get one event. `ui::PanelBuilder` builds a panel in a line per widget, and `requests::Pending` remembers what each request id was for. Keep the logic in plain functions in their own module, as the template does, so `cargo test` checks them directly.

**Development mode.** Run `cargo hexa dev`, then in Hexa open **Plugins → Load from folder (development)…** and pick the plugin's folder. Hexa loads `target/hexa/plugin.wasm` from there, marks it "dev", and reloads it within half a second of each build. A dev plugin shadows an installed one with the same id without touching it; **Unload** brings the installed one back. If a rebuild asks for new permissions, Hexa stops it and asks you to turn it on again.

**Inspector.** **Inspect** on the Plugins page shows a plugin's last 500 calls both ways (events in, host calls out, with arguments, results and how long they took) and the end of its log.

**Tests.** [`hexa-plugin-test`](../crates/plugin/test) runs the built plugin in Hexa's real sandbox, with its time and memory limits, against a fake clock, fake sessions, fake servers and fake local stats:

```rust
use std::time::Duration;
use hexa_plugin_test::{Harness, ssh, wasm_path};

#[test]
fn shows_cpu() {
    let mut h = Harness::load(wasm_path!()).unwrap();
    h.session_active(ssh("web-1"));
    h.on_exec("cat /proc/stat", "cpu  10 0 5 100\n");
    h.advance(Duration::from_secs(2)); // its timer runs the command
    h.advance(Duration::ZERO); // the answer arrives
    assert_eq!(h.status_text(0).as_deref(), Some("CPU 10%"));
}
```

A plugin starts with the permissions it asks for, as after installing; `grant` narrows them and `approve_hosts(false)` makes every server say no, to commands and to watching. For terminals, `terminal_output` makes a watched session print, `set_cursor_line` and `set_login` set what `send-password` checks, and `passwords_sent()` and `watched()` show the result; `synced()` lists each `hosts.sync`, answered with counts against the group's last sync unless `sync_result` says otherwise; `backdrop()` is the last `set-backdrop`. Theme files are checked by `cargo hexa check`, not the harness. `panel_json()` gives the panel as stable JSON for snapshot tests, and `notifications()`, `execs()`, `stored()`, `decor()` and `trace()` show what the plugin did. Build before testing: the tests load `target/hexa/plugin.wasm`.

While developing:

- **Logs:** `host::log` lines, panics, anything the plugin prints, and every command it runs on a server go to `plugin-<id>.log` in Hexa's `logs` folder (Plugins → Open log). The file is rotated at 1 MB.
- **Errors:** an `Err` returned from `run-command` shows as an error notification and the plugin keeps running. A panic stops it.
- **Storage:** values are bytes; `hexa_plugin_sdk::kv::{get_str, set_str}` store text.
- **Window size:** `init` has no window size. Place decorations on the first `tick`, as Snow Cat does.
- **Compiled cache:** Hexa compiles a plugin once and keeps the result in `plugins/.cache`; a changed `plugin.wasm` is compiled again.

## Publishing

The **Catalog** section of the Plugins page lists the plugins in [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins), with **Install**, or **Update to x.y.z** once a newer release is out (also on the installed plugin's card). **Check for updates** fetches the list again; the page fetches it by itself when it opens, at most once an hour. A plugin built for another plugin API shows "Needs another version of Hexa". **Install from file…** still takes a `.hexa-plugin` file (on macOS also a folder; elsewhere use **Load from folder (development)…**). Either way Hexa lists the permissions the plugin asks for and installs it once you allow them; installing a newer version replaces the old one and only asks again for new permissions.

**Signed catalog.** Each catalog release adds its package to `index.json` on the Hexa-plugins `catalog` release: the plugin's id, name, version, API, download URL, the package's size and SHA-256, and its `plugin.wasm`'s SHA-256. The release workflow signs the whole file with the catalog's Ed25519 key (`index.json.sig`), and Hexa holds the public key. Hexa checks the signature before reading the index, refuses a download whose size or hash differs from it, and keeps the last good index in `catalog/` in its data folder, checked again on every start. A plugin whose id, version and `plugin.wasm` match the index shows **Verified**; the install dialog says so, or warns that a file isn't from the catalog. Downloads use the system `curl`, `https` only, at most 32 MB.

To list a plugin in the catalog, open a pull request on Hexa-plugins that adds either its folder, with tests, or an entry in `catalog.toml` naming your repository and a release tag. The catalog builds and tests every plugin from source on each pull request, with no secrets; a maintainer publishes a release by pushing a tag `<folder>-v<version>`, and the release workflow signs it into the index with `cargo hexa index` (the key comes from `cargo hexa keygen`). An older version never replaces a newer one there. Plugins kept in their own repository aren't in the signed index yet.

Outside the catalog, sign your releases with an author key: run `cargo hexa keygen author.key` once, keep the file secret (and backed up), and pack with `cargo hexa pack --key author.key`. Hexa shows the key's fingerprint when someone first installs the plugin and from then on takes only updates signed with the same key. Losing the key means your users have to remove the plugin and install it again.

## Goals

- Let people add features without forking Hexa: cloud host sources, automation, info panels, themes, and decorations.
- Keep the vault safe. A plugin never sees a secret unless the user approves that one request.
- Cost nothing when no plugin is installed, and keep the terminal smooth when some are.
- One plugin file works on Windows, macOS, and Linux.

## Non-goals

- Native plugins (DLLs). Rust has no stable ABI, a crash would take the app down, and native code could read the unlocked vault key from memory.
- Free-form drawing over the whole UI or replacing core parts such as the terminal renderer. Plugins extend Hexa through the surfaces below, and the host does the rendering.

## Runtime

Plugins are WebAssembly components, run with [wasmtime](https://wasmtime.dev) (Cranelift compiler, component model). The interface is written in WIT, so plugins can be written in any language that targets `wasm32-wasip2` (Rust, Go, C, JavaScript through ComponentizeJS, and others).

- **Lazy start:** the wasmtime engine is created when the first plugin loads. With no plugins, nothing is started.
- **Compile cache:** a plugin is compiled once and the result is stored in `plugins/.cache/` keyed by the plugin hash and the wasmtime version. Later starts only load it.
- **Isolation:** each plugin has its own store and linear memory. A trap or panic in a plugin disables that plugin and shows a notification; Hexa keeps running.
- **Time limits:** epoch interruption stops a call that runs longer than its budget (for example 50 ms for an event handler and 5 ms for an animation tick). Three overruns in a row disable the plugin until restart.
- **Memory limits:** a store limiter caps each plugin, 64 MB by default, and the manifest can ask for more.

## Package

A plugin is a folder, or a `.hexa-plugin` zip of one, installed under `<data dir>/plugins/<id>/`:

```
snow-cat/
  plugin.toml      # manifest
  plugin.wasm      # the component
  assets/          # images, sprite sheets, theme JSON
```

```toml
id = "dev.example.snow-cat"
name = "Snow Cat"
version = "1.0.0"
api = "0.7"                  # the WIT package version it was built against
description = "Falling snow and a pixel cat that wanders the tab bar."

[permissions]
decorations = true
appearance = false
```

## Permissions

The manifest declares what a plugin needs. On install, Hexa lists the permissions in plain language and the user approves them. Any later change in permissions asks again. A call to an API the plugin has no permission for returns an error.

| Permission | Allows | Since |
|---|---|---|
| `commands` | Adding commands to the palette (granted without asking). | 0.1 |
| `storage` | Its own key/value store, encrypted with the vault key (granted without asking). | 0.1 |
| `decorations` | Drawing sprites and particles over the window. | 0.1 |
| `ui` | Status bar items, a side panel, and dialogs (granted without asking). | 0.2 |
| `sessions` | Seeing which sessions are open and which tab is active, and being told when they open or close (granted without asking). | 0.2 |
| `local.stats` | This PC's CPU, memory, disk and network use. | 0.2 |
| `remote.exec` | Running commands on servers the user approves, per server. | 0.2 |
| `terminal.read` | Reading terminal output in batches, per server (local shells and serial ports since 0.6, per session). | 0.3 |
| `terminal.password` | Having Hexa type the session's saved login password at a prompt. | 0.3 |
| `hosts.write` | Keeping a group of hosts the plugin owns. | 0.3 |
| `appearance` | Changing the window backdrop, and adding color schemes. | 0.4 |
| `hosts.read` | Reading the saved hosts (labels, addresses, groups; never passwords or keys). | 0.5 |
| `terminal.write` | Typing into terminals, per server (local shells and serial ports since 0.6, per session). | 0.5 |
| `network` | HTTPS requests to the hosts listed in the manifest, and with `network-ask` to servers the user approves one by one. | 0.5 |
| `files` | A private folder, and other files only through dialogs the user answers. | 0.5 |
| `secrets.request` | Asking for one saved password; the user approves each request. | 0.5 |
| `sftp.read` | Listing and reading files on servers the user approves, per server. | 0.7 |
| `sftp.write` | Changing files on servers the user approves, per server. | 0.7 |
| `forwards` | Seeing the port forwarding rules, starting and stopping them per server, and suggesting new ones. | 0.7 |
| `snippets.read` | Reading the saved snippets. | 0.7 |
| `snippets.write` | Keeping snippets of its own. | 0.7 |

There is no permission that gives direct vault access.

## API surfaces

The WIT sketches below show the shape, not the final names.

### Commands

Done in 0.1, with suggested shortcuts since 0.7; see [What plugins can do](#what-plugins-can-do-in-07). Plugin commands appear in the `Ctrl+K` / `⌘K` palette and in Settings → Shortcut like built-in ones.

### Events

Done: sessions opening and closing in 0.2; failed sessions, the picked host and the window's colors in 0.7. Events are delivered on a background queue, never on the UI thread. A slow plugin delays only its own queue.

### Terminal

Done in 0.3 as `watch`, `unwatch` and `send-password`; see [What plugins can do](#what-plugins-can-do-in-07). 0.5 added free typing (`terminal.write`), and 0.6 opened both to local shells and serial ports, asked per session.

### Host sources

Done in 0.3 as `hosts.sync` into a group the plugin owns; Proxmox Import uses it. Credentials still come from the vault: the plugin gives addresses and usernames, and the user picks an identity on the group. 0.5 added reading the host list (`hosts.read`). Hosts that refresh on their own need no new call: a plugin syncs again from a timer, as Proxmox Import 1.4 does through the Proxmox API, reaching the user's server with `network-ask`.

### UI

Done in 0.2 as status items, one panel per plugin, and confirm and prompt dialogs; see [What plugins can do](#what-plugins-can-do-in-07). Plugins describe UI as data and Hexa renders it with its own components, so it follows the theme, the language setting, and keyboard rules. 0.6 added clickable rows, images from the plugin's `assets/` folder, and up to four panels per plugin.

### Appearance

Done in 0.4: `appearance.set-backdrop` and the manifest's `themes` list, also a plain **Window background** setting in Settings → Appearance; see [Window background and themes](#what-plugins-can-do-in-07). Full UI themes in GPUI Kit's format were left out: Hexa's window already takes its colors from the terminal scheme in front, so a scheme is the theme.

### Decorations

A layer for visual fun, such as falling snow or a pixel cat that walks along the tab bar. It sits under the terminal text (or over it, with click-through and an opacity cap) so it never blocks input or hides output.

Drawing happens in the host at display rate. The plugin only describes what to draw and steers it at a low rate:

```wit
interface decorations {
  // Particles are simulated by the host: no plugin call per frame.
  record particles {
    sprite: asset-path,      // e.g. a 4x4 snowflake
    count: u32,              // capped at 500
    fall-speed: tuple<f32, f32>,
    drift: f32,
    area: area,              // whole window, terminal only, or tab bar
  }
  start-particles: func(p: particles) -> handle;

  // Sprites play frames from a sheet; the host moves them along a path.
  record sprite {
    sheet: asset-path,       // e.g. a 32x32 pixel-art cat, 8 frames per row
    frame-size: tuple<u32, u32>,
    animations: list<tuple<string, list<u32>>>,   // "walk" = [0, 1, 2, 3]
    scale: u32,              // integer scaling keeps pixel art sharp
  }
  spawn: func(s: sprite, at: position) -> handle;
  play: func(h: handle, animation: string, fps: u32);
  move-to: func(h: handle, to: position, speed: f32);
  remove: func(h: handle);
}

// Optional export: called at most 10 times a second to change behavior,
// for example "the cat chases the mouse" or "the cat sleeps after idle".
interface decoration-tick {
  tick: func(state: world-state);
}
```

The pixel cat example: on load, the plugin spawns the cat from `assets/cat.png`, plays `walk`, and moves it to a random point on the tab bar. In `tick`, it reads `world-state` (mouse position, typing activity, window size) and picks the next action: walk, sit, chase the cursor, or `sleep` when nothing has been typed for a while. The host interpolates movement and switches frames between ticks, so the plugin runs about 10 times a second while the animation stays smooth at the display rate.

Cost rules for decorations:

- No frames are drawn while the window is unfocused, minimized, or hidden, and nothing runs when no decoration is active.
- Animation follows the system's reduced-motion setting and an "Animations" switch in Settings. Either one stops decorations.
- Frame rate is capped at 30 fps for decorations, independent of the display rate.
- Particles and sprites are drawn as GPU quads in one batch, the same way as terminal cells.

### Storage

A per-plugin key-value store, kept in `hexa.db` and sealed with the vault key like other sensitive columns (done in 0.1), plus a private folder for larger files (done in 0.5). The folder is plain files, not encrypted: a plugin that keeps secrets there should use the store instead.

### Secrets

Done in 0.5 as `request-password`; see [Saved passwords](#what-plugins-can-do-in-07). Only passwords are handed out; private keys stay in the vault.

## Performance rules

- No plugin call on hot paths: rendering, per-byte terminal output, scrolling, or typing. Plugins see batched output and events, and a 10 Hz tick for decorations.
- Every call runs off the UI thread and has a time budget (see Runtime).
- Each plugin's CPU time and memory are visible in Settings → Plugins, with a button to disable it.

## Rollout

1. **Runtime and commands** (done in 0.1): loader, manifest, permissions dialog, compile cache, palette commands, notifications, storage, decorations.
2. **Status bar, panels, sessions, stats and server commands** (done in 0.2, which replaced 0.1), with `cargo hexa`, development mode, the inspector, the test harness and the catalog.
3. **Terminal and host sources** (done in 0.3, which replaced 0.2): watching SSH and Telnet output, typing the saved password at a prompt, and plugin-owned host groups, with Auto Sudo and Proxmox Import in the catalog.
4. **Appearance** (done in 0.4, which replaced 0.3): the window backdrop and plugin color schemes, also a plain setting in Settings, with the Glass example in the catalog. Particles and sprites came in 0.1.
5. **The rest of the permissions** (done in 0.5, which replaced 0.4): typing into terminals, reading the host list, HTTPS to listed hosts, a private folder and file dialogs, and asking for a saved password.
6. **Panels and local terminals** (done in 0.6, which replaced 0.5): rows, images and up to four panels per plugin; reading and typing into local shells and serial ports, asked per session.
7. **Distribution** (done, no API change): the catalog on the Plugins page with install and update, checked against an index the catalog signs.
8. **Files, forwards, snippets and shortcuts** (done in 0.7, which replaced 0.6): SFTP on approved servers, port forwarding rules, the plugin's own snippets, suggested shortcuts, and events for failed sessions, the picked host and the theme.

## Open questions

- Decided in phase 5: the catalog signs, with one key held by its release workflow; a file from elsewhere installs with a warning. Author keys came later: a package may carry `plugin.sig`, and once a signed version is installed only the same key may update it (trust on first use).
- Does `terminal.read` need a per-host scope (for example "only hosts tagged `lab`")?
- Decided in 0.1: plugins get no WASI file system, sockets, environment, or arguments; only clocks, random numbers, and stdout/stderr into their log.
