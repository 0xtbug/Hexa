# Plugins

A plugin adds to Hexa: a panel with your server's load, a new kind of
connection, a check on what you type, another look for the whole window. It
is one small file that runs on Windows, macOS and Linux, in a sandbox, and
does only what the user allowed.

**Using plugins?** Open **Plugins** in Hexa: the catalog there lists the ones
in [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins).

**Writing one?** Read these in order; the first is enough to start.

| | |
|---|---|
| [Your first plugin](plugins/first-plugin.md) | From an empty folder to a file you can share, step by step. |
| [Widgets](plugins/widgets.md) | What panels, tabs and pages can show, with a picture. |
| [The manifest and permissions](plugins/manifest.md) | `plugin.toml`, and what each permission allows. |
| [API reference](plugins/api.md) | Every call, type and event, with sample code. |
| [How each part behaves](plugins/behavior.md) | What the user is asked, the limits, and the special cases. |
| [Testing and debugging](plugins/testing.md) | Development mode, the inspector, and tests in a fake Hexa. |
| [Publishing](plugins/publishing.md) | Packing, signing, and the catalog. |

The [examples](https://github.com/0xtbug/Hexa-plugins/tree/main/examples) are
small plugins that each show one topic. Working on Hexa itself? See
[how the plugin system is built](plugins/design.md).

## What a plugin can do

| I want to… | Use | Read |
|---|---|---|
| Add a command, with a shortcut | [`commands`](plugins/api.md#commands) | [hello-command][hello] |
| Show a panel, a tab, or text in the status bar | [`ui`](plugins/api.md#ui) | [widget-gallery][gallery] |
| Add items to right-click menus or buttons to the title bar | [`ui::set_menu`](plugins/api.md#uiset_menu) | [host-board][board] |
| Add a page, or replace one of Hexa's | [`pages`](plugins/api.md#pages) | [custom-page][page] |
| Change Hexa's colors, font, corners or icons | [`appearance`](plugins/api.md#appearance) | [makeover][makeover] |
| Animate something over the window | [`decorations`](plugins/api.md#decorations) | [cat][cat], [snow][snow] |
| Run a command on a server | [`remote`](plugins/api.md#remote) | [server-uptime][uptime] |
| Add a new kind of terminal | [`terminals`](plugins/api.md#terminals) | [own-terminal][own], [containers][containers] |
| Read, type into, or mark text in terminals | [`terminal`](plugins/api.md#terminal) | [auto-sudo][sudo] |
| Check or complete what the user types | [`terminal::intercept`](plugins/api.md#terminalintercept) | [careful-typing][typing] |
| Work with files on a server | [`sftp`](plugins/api.md#sftp) | [file-tools][files] |
| Import hosts from somewhere | [`hosts::sync`](plugins/api.md#hostssync) | [proxmox-import][proxmox] |
| Manage port forwarding or snippets | [`forwards`](plugins/api.md#forwards), [`snippets`](plugins/api.md#snippets) | |
| Run a program on this PC | [`programs`](plugins/api.md#programs) | [containers][containers] |
| Use the clipboard, or files the user picks | [`clipboard`](plugins/api.md#clipboard), [`files`](plugins/api.md#files) | [file-tools][files] |
| Call a web API, or keep a connection open | [`http`](plugins/api.md#http), [`sockets`](plugins/api.md#sockets) | [web-status][web] |
| Remember something, encrypted | [`storage`](plugins/api.md#storage) | [hello-command][hello] |
| Do something every so often | [`timers`](plugins/api.md#timers) | [server-uptime][uptime] |
| Talk to other plugins | [`messages`](plugins/api.md#messages) | |

A plugin can't draw freely over Hexa, replace the terminal itself, or see
private keys.

## The tools

| Command | What it does |
|---|---|
| `cargo hexa new <name> [--id <id>]` | Makes a plugin from a template, with tests and CI. |
| `cargo hexa check` | Lists every problem in `plugin.toml` and its theme files. |
| `cargo hexa build` | Builds `target/hexa/plugin.wasm`. |
| `cargo hexa dev` | Builds again on every save, for development mode. |
| `cargo hexa pack [--key <file>]` | Builds, then writes the `.hexa-plugin` file, signed when given a key, and its page for the catalog. |
| `cargo hexa keygen <file>` | Makes a signing key and prints its public half. |

The SDK is for Rust. The interface itself is
[WIT](../crates/plugin/runtime/wit/v0.9), so any language that builds
components for `wasm32-wasip2` can use it, without the SDK's helpers.

## Plugin API versions

This Hexa runs plugins built for API **0.9** and refuses others with a
message. To move a plugin from 0.7 or 0.8, change `api`, update the SDK and
rebuild. Code changes are only needed where it matches on every `Event`,
`Widget`, `MenuPlace` or session `Kind`, or builds a `MenuPick` itself.

[hello]: https://github.com/0xtbug/Hexa-plugins/tree/main/examples/hello-command
[gallery]: https://github.com/0xtbug/Hexa-plugins/tree/main/examples/widget-gallery
[uptime]: https://github.com/0xtbug/Hexa-plugins/tree/main/examples/server-uptime
[web]: https://github.com/0xtbug/Hexa-plugins/tree/main/examples/web-status
[own]: https://github.com/0xtbug/Hexa-plugins/tree/main/examples/own-terminal
[page]: https://github.com/0xtbug/Hexa-plugins/tree/main/examples/custom-page
[board]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/host-board
[makeover]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/makeover
[cat]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/cat
[snow]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/snow
[containers]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/containers
[sudo]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/auto-sudo
[typing]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/careful-typing
[files]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/file-tools
[proxmox]: https://github.com/0xtbug/Hexa-plugins/tree/main/plugins/proxmox-import
