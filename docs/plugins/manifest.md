# The manifest and permissions

`plugin.toml` says who the plugin is and what it may do. `cargo hexa check`
lists everything wrong with it.

```toml
id = "com.example.weather"
name = "Weather"
version = "1.0.0"
api = "0.9"
description = "The weather where your servers are."
author = "Your name"
homepage = "https://example.com/weather"
network = ["api.example.com"]

[permissions]
ui = true
network = true
```

| Key | |
|---|---|
| `id` | Required. Up to 64 lowercase letters, digits, dots and dashes, on a domain you own. It never changes: storage, approvals and updates go by it. |
| `name` | Required. Shown to the user, also before its palette commands. |
| `version` | Required. Raise it for each release; Hexa offers an update when the catalog has a newer one. |
| `api` | Required. The plugin API it is built for: `"0.9"`. |
| `description` | One sentence, shown in the catalog. |
| `author`, `homepage` | Shown with the plugin. |
| `category` | What it is for, to find it by in the catalog: `monitoring`, `terminal`, `files`, `hosts`, `appearance`, `fun` or `other`. |
| `icon` | The [Lucide](https://lucide.dev/icons) icon shown in the catalog, such as `"cat"`. |
| `network` | The hosts it may reach, such as `"api.github.com"` or `"*.example.com"`. Needs the permission `network`. |
| `network-ask` | `true` to also reach servers the user approves one by one, such as one on their own network. Needs `network`. |
| `programs` | The programs on this PC it may run, by plain name, such as `"git"`. Needs `programs`. |
| `themes` | Color schemes it ships, such as `"assets/ocean.json"`. Needs `appearance`. |

An unknown key or permission is an error, so a typo can't go unnoticed.

## Permissions

Hexa lists the permissions before installing, and asks again when an update
wants more. A call without its permission returns an error. Ask only for
what you use: a short list is a reason to trust a plugin.

**Given without asking**

| Permission | Allows |
|---|---|
| `commands` | Adding commands to the palette. |
| `storage` | Its own key/value store, encrypted with the vault key. |
| `ui` | Status bar items, panels, tabs, menu items and dialogs. |
| `sessions` | Seeing which sessions are open and which is in front; never addresses or logins. |

**Asked when installing**

| Permission | Allows |
|---|---|
| `local.stats` | This PC's CPU, memory, disk and network use. |
| `decorations` | Drawing sprites and particles over the window. |
| `appearance` | The window backdrop, color schemes, and Hexa's colors, fonts and icons. |
| `pages` | Renaming, hiding and replacing Hexa's pages, and adding some. |
| `hosts.read` | Reading the saved hosts: names, addresses, users, groups, tags; never passwords or keys. |
| `hosts.write` | Keeping groups of hosts of its own. |
| `snippets.read` | Reading the saved snippets. |
| `snippets.write` | Keeping snippets of its own. |
| `files` | A private folder, and other files only through dialogs the user answers. |
| `messages` | Exchanging messages with other plugins. |
| `terminal.highlight` | Marking text in terminals without seeing it. |

**Asked when installing, in red**

These can act on the user's servers or PC, or see what they do. Many ask
again at the moment they are used.

| Permission | Allows | Hexa also asks |
|---|---|---|
| `remote.exec` | Running commands on servers. | once per server |
| `terminal.read` | Reading what terminals show. | once per server, or per local session |
| `terminal.write` | Typing into terminals. | once per server, or per local session |
| `terminal.password` | Having Hexa type the session's saved password at a prompt; the plugin never sees it. |  |
| `terminal.intercept` | Checking, changing and completing typed lines before they are sent. | once per server, or per local session |
| `terminals` | Opening terminal tabs of its own. |  |
| `sessions.control` | Opening and closing sessions. | once per server |
| `hosts.edit` | Adding, changing and deleting saved hosts. | every change |
| `sftp.read` | Listing and reading files on servers. | once per server |
| `sftp.write` | Changing files on servers. | once per server |
| `forwards` | Seeing port forwarding rules, starting and stopping them, and suggesting new ones. | once per server; every new rule |
| `secrets.request` | Asking for one saved password. | every time |
| `network` | HTTPS, WebSocket, TLS and TCP connections to the hosts it lists. | for servers not on the list, once per server |
| `programs` | Running the programs it lists on this PC. | once per program |
| `clipboard.read` | Reading the clipboard while Hexa is in front, and text copied in terminals. |  |
| `clipboard.write` | Putting text on the clipboard. |  |

Permissions with a dot need quotes: `"remote.exec" = true`. No permission
gives access to the vault or to private keys.

When the user picks "Always", the approval is kept per saved host and listed
on the Plugins page with a **Revoke** button. A quick connection, a local
shell or a serial port has no saved host, so there the answer counts once.

## Assets

Put images, icons and theme files in `assets/`, next to `plugin.toml`;
`cargo hexa pack` includes the folder. Calls name them with it, such as
`"assets/logo.png"`.

A color scheme file has the format of Hexa's own
[`themes/terminal.json`](../../themes/terminal.json), with up to 32 schemes.
