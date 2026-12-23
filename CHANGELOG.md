# Changelog

What changed in each version of Hexa, newest first.

## 0.4.0 (2026-12-24)

**New**

- Plugins: WebAssembly plugins that can add commands, panels, tabs, menu items and new looks, each limited to the permissions you allow.
- A catalog on the Plugins page: search, pick a category, read about a plugin and install it. Plugins from the catalog update on their own.
- `cargo hexa` and [guides](https://github.com/0xtbug/Hexa/blob/main/docs/plugins.md) for making your own plugins.
- Drag a session tab along the title bar to reorder it.
- `Ctrl+Shift+arrow` moves to the session in that direction.
- Window background in Settings: opaque, transparent, blurred or Mica.

**Fixed**

- Enter opens the selected host in the command palette.
- macOS: Hexa could hang when it used the Keychain for the first time.

**Changed**

- Fewer downloads: the 32-bit Windows build, the macOS `.zip`, the Linux `.tar.gz` and the portable Windows arm64 build are gone. If you use one of them, get another package from the releases page; it can't update itself.

## 0.3.0 (2026-12-10)

**New**

- macOS: a native menu bar, and shortcuts to close a tab, close the window and minimize it.
- macOS: `Cmd+V` pastes in the terminal, and Copy and Paste are in the Edit menu.

## 0.2.0 (2026-12-09)

**New**

- A dropped SSH session reconnects on its own in the same terminal, with a countdown and a Reconnect button.
- Hexa checks for updates at startup and every 6 hours, and can download and install them. You can also check by hand.

**Fixed**

- `Tab` and `Shift+Tab` go to the shell, so completion and tmux get them.
- White text on blue buttons in the dark theme.

## 0.1.0 (2026-12-08)

The first release.

- Hosts in nested groups, with tags, jump hosts and proxies. Import from `~/.ssh/config`, PuTTY or CSV.
- SSH, Telnet, serial and local terminals, with tabs, split panes, broadcast typing and color themes.
- SFTP with two panes, drag and drop, and a transfer queue.
- Local, remote and dynamic port forwarding.
- Snippets with variables.
- An encrypted vault for passwords and keys.
- A command palette, and shortcuts you can change.
