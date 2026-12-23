# Architecture

A Cargo workspace with one crate per area, each under `crates/` (the plugin crates under `crates/plugin/`):

| Crate | Contents |
|---|---|
| `app` | The `hexa` binary: window, tabs, workspaces, connect flow, command palette, backup |
| `hosts` | Host list, host and group editors, import from SSH config, PuTTY, CSV |
| `vault` | Vault crypto, identities, key generation and import, the Keychain screen |
| `session` | Shared SSH connections (russh), authentication, host keys; test server |
| `sftp` | Two-pane SFTP, file operations, transfer queue |
| `forwarding` | L/R/D port forwarding and its screen |
| `snippets` | Snippets and `{{name}}` variables |
| `settings` | Themes, editable keymap, the Settings page |
| `plugin/runtime` | The plugin sandbox with no UI: manifest, permissions, wasmtime runtime, the versioned WIT, compile cache |
| `plugin/host` | Plugin host on the GPUI side: one thread per plugin, status items, panels, dialogs, command approvals, development mode, the Plugins page and inspector |
| `plugin/sdk` | Rust SDK for plugin authors; built for `wasm32-wasip2`, outside the workspace |
| `plugin/cli` | `cargo hexa`: new, check, build, pack, keygen, dev, and index for the catalog |
| `plugin/test` | `hexa-plugin-test`: runs a built plugin in the real sandbox against fakes, for authors' tests |
| `store` | SQLite: schema, migrations, column encryption |
| `terminal` | TerminalView on top of alacritty_terminal, local or remote PTY |
| `theme` | The `themes/hexa.json` theme, OS logos, icons |
| `i18n` | English and Indonesian strings |
| `story` | Component and color gallery |

One SSH connection per host is shared by the terminal, SFTP, and port forwarding.

Plugins run on their own threads, one wasmtime store each. The UI thread sends them requests (run a command, tick) and collects what they asked for (notifications, commands, storage writes, decoration changes, status items, panels, dialogs, commands on servers) every 50 ms, so plugin code never runs on the UI thread. Commands on servers run on the shared tokio runtime over the session's existing connection, and their results go back to the plugin as events. See [plugins.md](plugins.md).
