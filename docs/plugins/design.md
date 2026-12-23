# How the plugin system is built

For people working on Hexa itself: why plugins work the way they do, and
what came when. To write a plugin, you don't need this page.

## Goals

- Let people add features without forking Hexa: cloud host sources, automation, info panels, themes, and decorations.
- Keep the vault safe. A plugin never sees a secret unless the user approves that one request.
- Cost nothing when no plugin is installed, and keep the terminal smooth when some are.
- One plugin file works on Windows, macOS, and Linux.

## Non-goals

- Native plugins (DLLs). Rust has no stable ABI, a crash would take the app down, and native code could read the unlocked vault key from memory.
- Free-form drawing over the whole UI or replacing the terminal renderer. Plugins restyle and extend Hexa through the surfaces below, and the host does the rendering.

## Runtime

Plugins are WebAssembly components, run with [wasmtime](https://wasmtime.dev) (Cranelift compiler, component model). The interface is written in WIT, so plugins can be written in any language that targets `wasm32-wasip2` (Rust, Go, C, JavaScript through ComponentizeJS, and others).

- **Lazy start:** the wasmtime engine is created when the first plugin loads. With no plugins, nothing is started.
- **Compile cache:** a plugin is compiled once and the result is stored in `plugins/.cache/` keyed by the plugin hash and the wasmtime version. Later starts only load it.
- **Isolation:** each plugin has its own store and linear memory. A trap or panic in a plugin disables that plugin and shows a notification; Hexa keeps running.
- **Time limits:** epoch interruption stops a call that runs longer than its budget: 1 s for `init`, 200 ms for a command or an event, 5 ms for a tick. The plugin then stays stopped until the user presses Restart.
- **Memory limits:** a store limiter caps each plugin at 64 MB.

## Package

A plugin is a folder, or a `.hexa-plugin` zip of one, installed under `<data dir>/plugins/<id>/`:

```
cat/
  plugin.toml      # the manifest
  plugin.wasm      # the component
  assets/          # images, icons, theme files
```

## API surfaces

How each came to be.

### Commands

Done in 0.1, with suggested shortcuts since 0.7; see [How each part behaves](behavior.md). Plugin commands appear in the `Ctrl+K` / `⌘K` palette and in Settings → Shortcut like built-in ones.

### Events

Done: sessions opening and closing in 0.2; failed sessions, the picked host and the window's colors in 0.7; menu picks, sockets and messages in 0.8; typed lines, programs, terminals and the clipboard in 0.9. Events are delivered on a background queue, never on the UI thread. A slow plugin delays only its own queue.

### Terminal

Done in 0.3 as `watch`, `unwatch` and `send-password`; see [How each part behaves](behavior.md). 0.5 added free typing (`terminal.write`), and 0.6 opened both to local shells and serial ports, asked per session. 0.9 added checking and completing typed lines, and terminals of a plugin's own.

### Host sources

Done in 0.3 as `hosts.sync` into a group the plugin owns; Proxmox Import uses it. Credentials still come from the vault: the plugin gives addresses and usernames, and the user picks an identity on the group. 0.5 added reading the host list (`hosts.read`). Hosts that refresh on their own need no new call: a plugin syncs again from a timer, as Proxmox Import 1.4 does through the Proxmox API, reaching the user's server with `network-ask`.

### UI

Done in 0.2 as status items, one panel per plugin, and confirm and prompt dialogs; see [How each part behaves](behavior.md). Plugins describe UI as data and Hexa renders it with its own components, so it follows the theme, the language setting, and keyboard rules. 0.6 added clickable rows, images from the plugin's `assets/` folder, and up to four panels per plugin. 0.8 added tabs, menu items, title bar buttons, Markdown, tables, dropdowns, password fields and text areas. 0.9 added layout, colors, styled buttons, and items in the SFTP tab's menu.

### Appearance

Done in 0.4: `appearance.set-backdrop` and the manifest's `themes` list, also a plain **Window background** setting in Settings → Appearance; see [Window background and themes](behavior.md#window-background-and-themes). Full UI themes in GPUI Kit's format were left out: Hexa's window already takes its colors from the terminal scheme in front, so a scheme is the theme. 0.9 added `set-look`, `set-icons` and `pages.customize` for plugins that want a different Hexa altogether.

### Decorations

A layer for visual fun, such as falling snow or a pixel cat that walks along the tab bar. It sits under the terminal text (or over it, with click-through and an opacity cap) so it never blocks input or hides output.

Drawing happens in the host at display rate. The plugin only describes what to draw and steers it from `tick`, about 10 times a second: the cat decides to walk, sit, chase the cursor or sleep, and the host moves it smoothly in between.

Cost rules for decorations:

- No frames are drawn while the window is unfocused, minimized, or hidden, and nothing runs when no decoration is active.
- Animation follows the system's reduced-motion setting and an "Animations" switch in Settings. Either one stops decorations.
- Frame rate is capped at 30 fps for decorations, independent of the display rate.
- Particles and sprites are drawn as GPU quads in one batch, the same way as terminal cells.

### Storage

A per-plugin key-value store, kept in `hexa.db` and sealed with the vault key like other sensitive columns (done in 0.1), plus a private folder for larger files (done in 0.5). The folder is plain files, not encrypted: a plugin that keeps secrets there should use the store instead.

### Secrets

Done in 0.5 as `request-password`; see [Saved passwords](behavior.md#saved-passwords). Only passwords are handed out; private keys stay in the vault.

## Performance rules

- No plugin call on hot paths: rendering, per-byte terminal output, scrolling, or typing. (Where the user lets a plugin check typed lines, only Enter waits, at most 250 ms.) Plugins see batched output and events, and a 10 Hz tick for decorations.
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
9. **Tabs, menus, sessions, hosts and sockets** (done in 0.8, which replaced 0.7): a plugin's own tabs, menu items and title bar buttons, more widgets, opening and closing sessions, changing saved hosts, marking text in terminals, WebSocket, TLS and TCP connections, and messages between plugins, with the Host Board example.
10. **Terminals, typed lines, programs, clipboard, layout and looks** (done in 0.9, which replaced 0.8): new kinds of connections as terminal tabs, checking and completing lines before they are sent, programs on this PC, the clipboard, SFTP menu items, widget layout, and Hexa's own colors, fonts, icons and pages, with the Containers, Careful Typing, File Tools and Makeover examples.

## Open questions

- Decided in phase 5: the catalog signs, with one key held by its release workflow; a file from elsewhere installs with a warning. Author keys came later: a package may carry `plugin.sig`, and once a signed version is installed only the same key may update it (trust on first use).
- Does `terminal.read` need a per-host scope (for example "only hosts tagged `lab`")?
- Decided in 0.1: plugins get no WASI file system, sockets (0.8's `sockets` is Hexa's own, with approval, as are 0.9's `programs`), environment, or arguments; only clocks, random numbers, and stdout/stderr into their log.
