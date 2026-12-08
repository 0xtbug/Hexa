# Architecture

A Cargo workspace with one crate per area:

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
| `store` | SQLite: schema, migrations, column encryption |
| `terminal` | TerminalView on top of alacritty_terminal, local or remote PTY |
| `theme` | The `themes/hexa.json` theme, OS logos, icons |
| `i18n` | English and Indonesian strings |
| `story` | Component and color gallery |

One SSH connection per host is shared by the terminal, SFTP, and port forwarding.
