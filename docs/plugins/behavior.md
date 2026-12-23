# How each part behaves

What Hexa does with each call, what the user is asked, and where the limits
are. For the calls themselves, see the [API reference](api.md).

## What the user sees

### Panels

`ui::set_panel(id, title, widgets)` shows or replaces the panel `id` (1 to 32 lowercase letters, digits and dashes) and `ui::clear_panel(id)` removes it. A plugin shows at most 4 at once; a fifth id fails until one is cleared. The side bar lists every plugin's panels by plugin name and title. A status item's `opens_panel` names the panel a click opens (`None` opens nothing).

A `rows` widget is a list of up to 100 rows, each with a title, an optional detail line under it and an optional text on the right; clicking one sends `on_click(row id)`. An `image` widget shows a file from the plugin's own `assets/` folder (PNG, JPEG, GIF, WebP or SVG, at most 1 MB) at 1 to 512 pixels each way; Hexa checks the file when the panel is set, and a path outside `assets/` fails.

### More widgets

Besides the simple ones, a panel or tab may hold `markdown` (at most 20,000 characters; only `https://` links open, images and HTML aren't shown), a `table` (12 columns and 500 rows; a click on a row with an id sends `on_click(row id)`), a `select` dropdown (200 choices; a pick sends `on_input(id, choice id)`), a `password` field that hides what is typed, and a `text_area`.

What the user types into a password field goes to the plugin, unlike `terminal::send_password`; Hexa never fills one in.

### Layout

`row`, `column`, `flow`, `grid` and `card` on `PanelBuilder` take a closure that adds the widgets inside; groups nest up to 6 deep. In a `row` the widgets share the width, in a `flow` they are as wide as they need and wrap. Colors are names that follow the theme (`accent`, `success`, `warning`, …) or `rgb`; a group's background is a light tint of a named color, and an `rgb` one is used as it is.

Icons are [Lucide](https://lucide.dev/icons) names, such as `trash`; an unknown one shows a puzzle piece.

### Tabs

`ui::set_tab(id, title, widgets)` prepares a tab with the same ids and widgets as a panel, `ui::open_tab(id)` brings it to the front of the active window, and `ui::clear_tab(id)` removes it; at most 8 per plugin. A tab the user closes sends `on_tab_closed`, keeps its contents, and shows again on the next `ui::open_tab`. Tabs aren't restored when Hexa starts.

### Menus and title bar buttons

`ui::set_menu(items)` replaces all of the plugin's items: up to 5 each for the menu of a saved host, of a terminal and of a session's tab, and up to 2 buttons in the title bar. Labels are at most 40 characters and Hexa shows the plugin's name with them.

`on_menu_picked` says what was picked and on which host or session; a plugin without `sessions` or `hosts.read` gets the ids all the same, since the user pointed at them.

### Shortcuts

A command may suggest a `shortcut` such as `ctrl-alt-g` or `secondary-shift-f5`: at least two of `ctrl`, `alt`, `shift` and `secondary` (⌘ on macOS, Ctrl elsewhere), then a letter, a digit or `f1` to `f12`; anything else makes `register` fail. Hexa drops the suggestion when the keys already do something, so a plugin never takes a shortcut over.

The commands are listed in **Settings → Shortcut** under "Plugins", where the user changes or removes their shortcuts like any other.

### Hexa's look

`appearance::set_look` takes colors for the dark and the light theme, a font, its size, the corner radius, and the terminal's font, size and scheme. Everything is optional: shades for hovering, borders and tiles follow from the background, text and accent. It fails when text would have less than 3 to 1 contrast.

The user's own settings stay as they are and come back when the plugin stops, or on `appearance::clear_look`; the last plugin to call it wins. While a look has colors, the window no longer takes its colors from the terminal scheme in front. `appearance::set_icons` replaces icons by Lucide name with SVG files from `assets/`, drawn in the color of their place.

### Hexa's pages

`pages::customize(changes, new_pages)` renames, hides or re-icons the pages at the left, and shows one of the plugin's tabs in a page's place, with a button back to Hexa's own page. New pages show a tab too. Hosts can't be hidden, and Plugins and Settings always stay. The user can turn all plugins' looks and pages off, on the Plugins page or with "Use Hexa's own look and pages" in the command palette.

### Window background and themes

`appearance::set_backdrop(backdrop, opacity)` changes every Hexa window at once and is saved as if the user had picked it in **Settings → Appearance → Window background**; Hexa says which plugin changed it, and the user changes it back there (removing the plugin doesn't undo it).

`opacity` is how solid the window's own surfaces stay (background, title bar, tab bar, side bar and lists; dialogs, menus and buttons stay solid); values from 0.0 to 1.0 are accepted and raised to 0.5, anything else fails. Mica and Mica Alt need Windows 11; elsewhere they show as blurred.

Color schemes are files, not calls: list them in `plugin.toml` as `themes = ["assets/ocean.json"]`, in the format of Hexa's [`themes/terminal.json`](../../themes/terminal.json) (up to 32 schemes per file). While the plugin is enabled, they appear in every scheme list (Terminal appearance, the host form), and since Hexa takes its window colors from the session in front, they theme the whole window.

A scheme whose name is already taken (built-in, the user's themes folder, another plugin) is skipped with a line in the plugin's log. Disabling or removing the plugin removes its schemes; sessions using one go back to Hexa's own colors at the next start, and get it back if the plugin returns.

## Sessions and terminals

### Opening and closing sessions

`sessions::open(host)` opens a terminal tab on a saved host as if the user had picked it, after asking per server like `remote.exec`, with its own answer; "Always" is listed on the Plugins page. The answer is the session's id; whether it connects comes later as `on_session_activated` or `on_session_failed`.

A host with no saved login shows its login page instead, and the call answers "the user has to log in first; the session opens after that". A plugin closes sessions it opened without asking, at most 8 of them open at a time; closing any other asks for that server.

### Reading terminals

`watch` works on every kind of session. The first watch on a server asks, as for commands, with its own answer: allowing commands on a server doesn't allow reading its terminal. "Always" is listed on the Plugins page under "Reads terminal on".

Output comes as text with escape sequences removed and `\r\n` turned into `\n`, gathered per session and sent at most every 100 ms, at most 64 KB at a time; past that, the oldest text is dropped and the batch starts with `[… N bytes skipped]`. Revoking a server or closing the session stops the output at once, text not yet sent included.

A local shell or serial port has no saved host, so Hexa asks again for each session and offers only "allow once"; the dialog says in red that a local shell runs commands on this PC with the user's rights, outside the plugin's sandbox.

### Typing into terminals

`terminal::send_input` sends text as if typed, including `\r` for Enter and control characters, so it can run any command the logged-in user can. It works on every kind of session, asks per server like `remote.exec` with its own answer (per session, "once" only, for local shells and serial ports, as for watching), and "Always" is listed on the Plugins page under "Types into terminals on".

It doesn't need a watch: a plugin can type without reading.

### Typing the password

`terminal::send_password` only works on an SSH or Telnet session the plugin watches.

Hexa then checks, in order: the session is open; it logged in with a saved vault identity (not a password typed on the connection page); the vault is unlocked; the identity is a password, not a key; and the line under the cursor ends with `:`, mentions "password", and, if it says "password for <name>", names the user the session logged in as; ssh's own `user@host's password:` prompt is always refused, since it logs in to another server.

Only then does it type the password and Enter. Each failure answers with its reason, such as "the vault is locked" or "the prompt is for another user". Two risks remain, and the install dialog's red label is there for them: after a nested `ssh` to another server as a user of the same name, that server's sudo prompt gets this session's password, and any program can print a line that looks like a prompt.

### Checking typed lines

`terminal::intercept(session)` asks the user once per server, like `terminal::watch` (local shells and serial ports ask per session). Then `on_line_changed` follows what is typed and `on_line_entered` asks about each line before Enter is sent. Return `LineAnswer::Send`, `Replace(text)`, `Drop`, or `Hold` to answer later with `terminal::answer_line`, within 2 minutes, such as after `ui::confirm`; Ctrl+C ends that wait.

A `line` has the whole line as the screen shows it and, when Hexa can tell where the prompt ends, only what was typed as `input`; be careful when `input` is missing. If several plugins check a session, one `Drop` wins, then the first `Replace`. `terminal::suggest(session, text)` shows a dimmed completion that Right or End takes; a plugin without one can't take away another plugin's.

`Replace` clears the line with Ctrl+E and Ctrl+U, which shells with the usual line editing understand.

This helps the user but protects nothing: a plugin that doesn't answer within 250 ms lets the line through, full-screen programs such as `vim` are left alone, and snippets, input sent to several sessions at once, and other plugins' `terminal::send_input` don't go through it.

### Marking text

`terminal::set_highlights(rules)` gives Hexa up to 32 regular expressions (200 characters each, matched within one line, in Rust's [`regex`](https://docs.rs/regex) syntax) with a color of the terminal's own scheme, bold or underline. Hexa matches them while it draws, in every terminal, and tells the plugin nothing about what matched. Text with a background color of its own keeps its colors.

### Terminals

`terminals::open(title, source)` opens a tab that works like any session, with its own id. With `program`, it runs a program on this PC, such as `docker exec -it web sh`, `kubectl exec` or `mosh`. With `remote`, it runs a command on an SSH session's server over the same connection.

With `plugin`, the plugin is the other end: `on_terminal_input` and `on_terminal_resized` bring what the user does, and `write` shows output, escape sequences included, so any protocol a plugin can speak over `sockets` can be a terminal. `finish` ends one with a message. A terminal can't run a `.cmd` or `.bat` file. They close with the plugin.

## Servers and hosts

### Commands on servers

The first time a plugin runs a command on a server, Hexa asks: allow always, allow once, or deny. "Always" is kept per saved host and listed on the Plugins page under "Runs commands on", with a Revoke button; quick connections only get once or deny. At most 4 commands per plugin run at a time. Every command is written to the plugin's log with the session it ran on.

The install dialog shows `remote.exec` in red: it can run any command on the servers you approve.

### Files on servers

The `sftp` calls work on SSH sessions, over the session's own connection. The first read and the first change on a server each ask, and both are listed on the Plugins page with Revoke. A path is absolute or relative to the login folder. `remove` never deletes what a folder holds. Calls run up to 4 at a time per plugin (32 may wait) and end after 120 s.

Each is written to the plugin's log with its path, never with the file's contents.

### Files in the SFTP tab

A menu item with the place `sftp` shows on files; `on_menu_picked` then has `files`, each with its path and whether it is on this PC, and the host the tab is connected to. `ui::reload_files()` makes the tab read its folders again. `files::folder()` gives the full path of the plugin's own folder, to hand a file there to a program. File Tools uses all of this to edit a server's file in VS Code.

### Port forwarding

`start` needs an open SSH session to the rule's host, and answers once the rule listens or fails. `stop` works in whichever window runs it. "Allow this time" covers one start or stop. `create` shows the whole rule in a dialog every time; an allowed rule is saved but not started, and never starts on its own unless the user turns that on.

### Snippets

New ones go into a folder named after the plugin. A plugin can change or remove only what it made (`mine` in the list); removing the plugin leaves its snippets with the user.

### Saved hosts

`hosts::list` answers with every saved host, including ones other plugins synced, with its id, label, address, port, username, group name and tags. Passwords, keys and identities are never part of it. Since labels and addresses are encrypted, it fails with "the vault is locked" while the vault is locked.

### Host groups

`sync(group, via, entries)` makes the plugin's group `group` hold exactly `entries`: hosts are added for new keys, updated when their label, address, port, username or tags changed, and deleted when their key is gone. New hosts connect through the host of session `via` (a jump host), none for a quick connection.

Hexa never touches hosts the user made, hosts moved out of the group, or what the user changed on a synced host (identity, color, snippet and the rest); set the username and identity once on the group. The vault must be unlocked, since host names and addresses are encrypted. Hexa notifies "Plugin: 3 added, 1 updated, 0 removed" and refreshes the host list.

Removing the plugin keeps the hosts and the group as ordinary ones.

### Changing saved hosts

`hosts::create`, `hosts::update` and `hosts::remove` reach every saved host, unlike `hosts::sync`, so each call shows a dialog with the fields that would change, old and new, and nothing is remembered. When a change of address, port or group could send the host's saved login to another server, the dialog says so in red. A plugin can't see or set the password, key, identity or jump host.

At most 5 changes wait at once; one that changes nothing fails with "nothing to change".

### Saved passwords

`secrets::request_password(host, reason)` shows a dialog naming the plugin, the host and the plugin's reason (at most 300 characters), with Allow and Deny. Nothing is remembered: every request asks. On Allow, the plugin gets the host's login name and password from the vault, which must be unlocked; a host that logs in with a key answers "the host logs in with a key; plugins only get passwords".

Once a plugin has a password it can keep it or send it anywhere `network` lets it, which is why the install dialog shows `secrets.request` in red.

## This PC

### Programs on this PC

List the names in `plugin.toml`, without folders or endings: `programs = ["git", "docker"]`. Hexa finds each on `PATH` (`.exe`, `.cmd` and `.bat` on Windows) and, the first time, shows the user the full path; allowing it always covers only that file. Arguments go to the program as they are, without a shell.

`run` waits for the end (at most 10 minutes, 1 MB of each stream); `start` keeps a program running, with `write`, `programs::close_input` and `stop`. At most 8 run at once, and stopping one, or the plugin, also ends what it started. Every start is written to the plugin's log.

### Clipboard

`clipboard.read` answers only while a Hexa window is in front. `copied` arrives for text copied in a terminal, not elsewhere.

### Files

With `files`, a plugin gets a folder of its own, `plugin-data/<id>` in Hexa's data folder, made on first write. Paths are relative, with `/` between parts; `..`, `\`, `:` and absolute paths fail. A file may hold 8 MB and the folder 64 MB. Removing the plugin deletes the folder.

`files::pick_open(title)` shows the open dialog and gives the plugin the chosen file's name and bytes (at most 8 MB), and `files::pick_save(name, data)` shows the save dialog and writes the bytes where the user says; the plugin never learns the folder. Cancelling answers "cancelled".

## The network and other plugins

### HTTP

`http::fetch` only goes to the hosts listed in `plugin.toml`, such as `network = ["api.github.com", "*.example.com"]`, where `*.` matches subdomains but not the name itself. URLs must be `https://`, with no user name or password in them; redirects are not followed (a `3xx` comes back as it is).

Methods are GET, HEAD, POST, PUT, PATCH and DELETE. Requests and responses carry at most 1 MB of body (a longer response is cut), each request may take 30 s, and a plugin may have 4 in flight. Every request is written to the plugin's log. Hexa runs them with the system's `curl`, which ships with Windows 10 and later, macOS and most Linux systems, ignoring the user's `.curlrc`.

### Servers the user approves

A plugin that talks to the user's own server, such as a Proxmox node at `192.168.1.10:8006`, can't list it in advance. With `network-ask = true` in `plugin.toml` (and the `network` permission; the `network` list may then be empty), `http::fetch` also accepts a host name, an IPv4 address or a bracketed IPv6 address with any port.

The first request to such a server makes Hexa read the server's certificate and ask the user, showing its SHA-256 fingerprint to compare with the one the server shows.

Self-signed certificates are fine: on Allow, Hexa pins the server's public key, and every later request runs with that pin, so a server whose key changes fails with "the certificate of … changed" until the user removes it on the Plugins page (under "Reaches") and allows it again. Requests wait for the answer and count toward the 4 in flight. Deny fails them, and later ones to that server, until the plugin restarts.

The approved servers are stored sealed with the vault key, so while the vault is locked those requests fail with "the vault is locked".

### Sockets

`sockets::connect(url)` opens `wss://`, `ws://`, `tls://host:port` or `tcp://host:port` and returns the socket's id; `on_socket_opened` says how it went. `wss` and `tls` follow the rules of `http::fetch`: a listed host with a valid certificate, or with `network-ask` a server whose certificate the user approves and Hexa pins.

`ws` and `tcp` aren't encrypted, so they always need `network-ask` and the user's yes, even for a listed host. A plugin may have 4 sockets; one message or `send` holds at most 1 MB, connecting may take 15 s, and a side that falls more than 4 MB behind is closed. TCP and TLS are streams: data arrives in pieces of any size. Revoking a server closes its sockets. Unlike `http::fetch`, sockets don't use the system's proxy.

### Messages

`messages::send(plugin, topic, data)` reaches one running plugin and `messages::publish(topic, data)` every other one, only if they have the `messages` permission too. Hexa fills in the sender's id, so it can't be faked; check it before acting on a message. Messages to a plugin that is far behind are dropped with a line in its log.

A plugin can pass on what it knows this way, so two plugins together can do what their permissions allow together.

## Limits

`init` may run 1 s, `run_command` and each event 200 ms, and `tick` 5 ms; memory is capped at 64 MB, and a `.hexa-plugin` file may unpack to at most 64 MB. A plugin that runs over a limit, runs out of memory, or panics is stopped and shows as stopped on the Plugins page until you press Restart; Hexa keeps running.

Plugins get no other file system, network, environment, or vault access: only the interfaces above, plus a clock and random numbers.
