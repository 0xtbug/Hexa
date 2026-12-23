# Features

## Hosts

- Nested groups; username and identity can be inherited from the group.
- Tags, colors, jump hosts, proxies, environment variables, startup snippet, charset.
- The OS logo is detected on first connect and shown in the list, tabs, and SFTP.
- Import from `~/.ssh/config`, PuTTY sessions, and CSV (`label`, `address`, `port`, `username`, `group`, `tags`).

## Terminal

- SSH, Telnet, serial, and local terminals (PowerShell on Windows, your `$SHELL` elsewhere).
- On macOS and Linux, serial uses the port's current speed; set it with `stty` first.
- A connect page with progress, host key prompts, and a login form when the server refuses.
- Drag a session tab left or right along the title bar to reorder it; `Ctrl+1` … `Ctrl+9` follow the new order.
- Tabs can be split right or down, moved between tabs, and typed into together (broadcast).
- Terminal themes; the window follows the active theme's colors. See [Themes](#themes).
- Workspace templates: save a layout of several sessions and reopen it from the New Tab page.

## SFTP

- Two panes, local and remote, with drag and drop between panes or from the file manager.
- A transfer queue with progress, pause, resume, and cancel.
- Rename, delete, new folder, chmod, open file.

## Port forwarding

Local, Remote, and Dynamic (SOCKS5). Rules are saved per host and can start automatically when the host connects.

## Snippets

Saved commands with `{{name}}` variables. Values are asked for when the snippet runs, and one snippet can be sent to several sessions at once.

## Plugins

The Plugins page has two lists. **Installed** shows what each plugin may do, whether it is running, and its CPU time and memory. **Catalog** offers the plugins in [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins): search them, narrow them to a category, and click one for its page, with pictures, what it may do, its README and what changed. **Install** and **Update** are one click and an approval, and plugins that match the catalog's signed list show **Verified**.

Plugins from the catalog update on their own: Hexa checks at startup and every 6 hours, downloads newer versions, and installs them when it next starts. One that wants more permissions, servers or programs than you allowed waits for you on the Plugins page. Turn this off on the Plugins page or in **Settings → Updates**. Automatic updates are for the catalog only: a plugin from a file is updated by hand.

**Install from file…** takes a `.hexa-plugin` file (on macOS also a plugin folder; elsewhere use **Load from folder (development)…**). Either way Hexa asks you to allow its permissions first. Each plugin can be turned off, restarted after it stopped, or removed, and its log opened. Plugin commands show in the command palette under "Plugins" and in **Settings → Shortcut**, where their shortcuts can be changed. See [plugins.md](plugins.md) for what plugins can do and how to make one.

- **Status bar:** plugins can put short items at the bottom of the window, such as System Monitor's `CPU 12% · RAM 3.1/7.7 GB`. Clicking one opens that plugin's panel.
- **Plugins side tab:** appears in the side bar while some plugin has a panel. With several, a row of buttons picks one.
- **Commands on servers:** a plugin with `remote.exec` asks before its first command on each server: allow always, allow once, or deny. **Runs commands on** on the Plugins page lists the servers allowed always, each with **Revoke**.
- **Reading terminals:** a plugin with `terminal.read` asks before it reads a server's terminal, separately from running commands. **Reads terminal on** lists the servers allowed always, each with **Revoke**. Auto Sudo uses it, with `terminal.password`, to have Hexa type your saved password at sudo's prompt.
- **Files and forwards:** a plugin with `sftp.read`, `sftp.write` or `forwards` asks before it first reads files, changes files, or switches port forwards on each server. The servers allowed always are listed on the Plugins page, each with **Revoke**. A forwarding rule a plugin suggests is shown in full and saved only on **Allow**.
- **Plugin tabs, menus and buttons:** plugins can open tabs of their own, add items to the menus of hosts, terminals, session tabs and SFTP files, and put up to two buttons each in the title bar. Items show the plugin's name.
- **Sessions and hosts:** a plugin with `sessions.control` asks before it first opens or closes a session on each server. A plugin with `hosts.edit` shows every change to a saved host, old and new, and saves it only on **Allow**.
- **Marked text:** a plugin with `terminal.highlight` can color text that matches its patterns, such as `ERROR`, in every terminal, without seeing the text.
- **Live connections:** a plugin with `network` can keep WebSocket, TLS or TCP connections open. Hexa asks about each server that isn't on the plugin's list, and about every unencrypted one.
- **Snippets from plugins:** a plugin with `snippets.write` keeps its snippets in a folder named after it and can't change yours.
- **Imported host groups:** a plugin with `hosts.write`, such as Proxmox Import, keeps its own group of hosts (for example "Proxmox: pve") and notifies what each import added, updated and removed. Set the username and identity once on the group; your changes to those hosts are kept.
- **Other kinds of terminals:** a plugin with `terminals` can open tabs that aren't SSH, such as a shell in a Docker container on this PC or on a server.
- **Checked typing:** a plugin with `terminal.intercept` asks before it looks at what you type on each server. It can then suggest the rest of a command (Right or End takes it), ask before a dangerous one is sent, or change it. Ctrl+C ends a wait. Snippets and input sent to several sessions at once skip this check.
- **Programs on this PC:** a plugin with `programs` can run only the programs it lists, such as `git`. Hexa shows the full path and asks before the first use of each; the ones allowed always are listed on the Plugins page, each with **Revoke**.
- **Clipboard:** a plugin needs `clipboard.read` to see what you copy, and gets it only while Hexa is in front.
- **Looks and pages:** plugins can change Hexa's colors, fonts, corners and icons, and rename, hide, replace or add pages. A replaced page has **Show Hexa's page**. While a plugin does this, **Let plugins change Hexa's look and pages** at the top of the Plugins page turns it all off, as does "Use Hexa's own look and pages" in the command palette. Your own settings aren't changed.
- **Development mode:** **Load from folder (development)…** loads a plugin straight from its source folder and reloads it after each `cargo hexa build`. **Inspect** shows its recent calls and log.

Plugins are published in the [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins) catalog.

## Themes

### Light or dark

**Settings → Appearance** picks **System** (follows the OS), **Dark**, or **Light**. The ☰ menu's **Switch light/dark theme** flips it. **Animations** turns plugin decorations, such as falling snow, on or off. **Window background** lets the desktop show through every Hexa window: **Opaque** (the default), **Transparent**, **Blurred**, and on Windows **Mica** and **Mica Alt** (Windows 11). **Opacity** (50–100 %, 85 % to start) sets how solid the window's background, title bar, tab bar, side bar and lists stay; dialogs, menus and buttons stay solid. Blur and Mica depend on the system: where they aren't available the window is plainly see-through. A plugin with the `appearance` permission can change this setting too, and Hexa says which one did.

### Terminal colors

1. Open a session.
2. Click the panel button at the top right of the window, then the palette tab.
3. Click a theme. It applies to that terminal only.
4. Click **Make default** to use it for new sessions too.

The same panel sets the terminal font and text size.

### Add your own theme

1. In the palette tab, click **Add theme**. It opens the `themes` folder inside Hexa's [data folder](getting-started.md#data).
2. Save a `.json` file there, for example `my-theme.json`:

   ```json
   {
     "schemes": [
       {
         "name": "My Theme",
         "background": "#1e1e2e",
         "foreground": "#cdd6f4",
         "cursor": "#f5e0dc",
         "ansi": [
           "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#bac2de",
           "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#a6adc8"
         ]
       }
     ]
   }
   ```

3. Restart Hexa. The theme shows up in the list.

Rules:

- Colors are `#rrggbb`.
- `ansi` holds 16 colors: black, red, green, yellow, blue, magenta, cyan, white, then the same 8 in bright.
- `cursor` is optional; without it the cursor uses the text color.
- One file can hold several themes in `schemes`.
- A theme with the same name as a built-in one replaces it.
- Invalid files are skipped, with a message in the console.

The built-in themes are in [`themes/terminal.json`](../themes/terminal.json), a good starting point to copy from.

### App colors

The colors of the window, buttons, and panels come from [`themes/hexa.json`](../themes/hexa.json), which is built into the app. To change them, edit that file and rebuild.

## Shortcuts

Defaults; shortcuts can be changed in Settings. On macOS, `Cmd` takes the place of `Ctrl` unless noted.

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Command palette (hosts, tabs, snippets, commands) |
| `Ctrl+J` (in the palette) | Jump to an open tab |
| `Ctrl+T` | New Tab |
| `Ctrl+1` … `Ctrl+9` | Go to tab N |
| `Ctrl+Shift+↑/↓/←/→` (all platforms) | Focus the session in that direction within the current workspace |
| `Ctrl+Shift+T` | Local terminal |
| `Ctrl+Shift+S` | SFTP on the same connection |
| `Ctrl+Shift+B` | Collapse or expand the sidebar |
| `Ctrl+,` | Settings |
