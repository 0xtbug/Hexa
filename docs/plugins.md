# Plugins

Status: plugin API **0.1** is implemented: palette commands, notifications, encrypted storage, and decorations. The rest of this page after [Authoring plugins](#authoring-plugins) is the design for later phases; names in those WIT sketches will change. The exact 0.1 interface is [`crates/plugins/wit/hexa-plugin.wit`](../crates/plugins/wit/hexa-plugin.wit).

## What plugins can do in 0.1

| Interface | Permission | What it does |
|---|---|---|
| `host` | none | `log` to the plugin's log file, `notify` in Hexa's window. |
| `commands` | `commands` (always granted) | Add entries to the `Ctrl+K` / `⌘K` palette, shown as "Plugin name: title". |
| `storage` | `storage` (always granted) | A key/value store of up to 1 MB per plugin, encrypted with the vault key. While the vault is locked, `get` returns nothing and `set` fails. |
| `decorations` | `decorations` (asked) | Particles (snow) and pixel-art sprites drawn over the window by Hexa, at most 500 particles and 16 sprites per plugin. |

A plugin exports `init` (register commands, start decorations), `run-command` (one of its commands was picked), and `tick` (about 10 times a second while it has decorations). Plugin commands don't have keyboard shortcuts yet.

Limits: `init` may run 1 s, `run-command` 200 ms, and `tick` 5 ms; memory is capped at 64 MB. A plugin that runs over a limit, runs out of memory, or panics is stopped and shows as stopped on the Plugins page until you press Restart; Hexa keeps running. Plugins get no file system, network, environment, or vault access: only the interfaces above, plus a clock and random numbers.

## Authoring plugins

You need Rust and the WebAssembly target: `rustup target add wasm32-wasip2`. Plugins can be written in any language that builds a WebAssembly component from the WIT file; the Rust SDK makes it short.

1. Copy [`plugins/template`](../plugins/template). In `plugin.toml`, set `id` (lowercase letters, digits, dots and dashes; use a domain you own, such as `com.example.weather`), `name`, `version`, `description`, and the permissions it needs. Keep `api = "0.1"`.
2. Write the plugin in `src/lib.rs`: implement `hexa_plugin_sdk::Plugin` for a type and pass it to `export_plugin!`. Every method has a default, so implement only what you use. The [hello-command](../plugins/examples/hello-command) and [snow-cat](../plugins/examples/snow-cat) examples show commands, storage, and decorations.
3. Build and pack it: `scripts/pack-plugin.sh <folder>` (PowerShell: `scripts\pack-plugin.ps1 <folder>`). This writes `<id>-<version>.hexa-plugin`, a zip of `plugin.toml`, `plugin.wasm`, and `assets/` if there is one.
4. In Hexa, open **Plugins → Install from file…** and pick the file (or the plugin folder). Hexa lists the permissions it asks for and installs it once you allow them. Installing a newer version replaces the old one and only asks again for new permissions.

While developing:

- **Logs:** `host::log` lines, panics, and anything the plugin prints go to `plugin-<id>.log` in Hexa's `logs` folder (Plugins → Open log). The file is rotated at 1 MB.
- **Errors:** an `Err` returned from `run-command` shows as an error notification and the plugin keeps running. A panic stops it.
- **Storage:** values are bytes; `hexa_plugin_sdk::kv::{get_str, set_str}` store text.
- **Window size:** `init` has no window size. Place decorations on the first `tick`, as snow-cat does.
- **Compiled cache:** Hexa compiles a plugin once and keeps the result in `plugins/.cache`; a changed `plugin.wasm` is compiled again.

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
api = "0.1"                  # the WIT package version it was built against
description = "Falling snow and a pixel cat that wanders the tab bar."

[permissions]
decorations = true
appearance = false
```

## Permissions

The manifest declares what a plugin needs. On install, Hexa lists the permissions in plain language and the user approves them. Any later change in permissions asks again. A call to an API the plugin has no permission for returns an error.

| Permission | Allows |
|---|---|
| `commands` | Adding commands to the palette (granted by default). |
| `ui` | Side panels, dialogs, notifications, and a status bar item. |
| `hosts.read` / `hosts.write` | Reading or changing the host list (labels, addresses, groups; never passwords or keys). |
| `sessions.events` | Being told when sessions open, close, or fail. |
| `terminal.read` | Reading terminal output of sessions, in batches. |
| `terminal.write` | Sending input to a session. |
| `network` | HTTP requests to the hosts listed in the manifest. |
| `files` | A private folder for the plugin; other paths only through a file picker the user confirms. |
| `appearance` | Changing window transparency and backdrop, and registering themes. |
| `decorations` | Drawing sprites and particles in the decoration layer. |
| `secrets.request` | Asking for one credential; the user approves each request in a dialog. |

There is no permission that gives direct vault access.

## API surfaces

The WIT sketches below show the shape, not the final names.

### Commands

```wit
interface commands {
  record command { id: string, title: string, keybinding: option<string> }
  register: func(cmd: command) -> result<_, string>;
}

// Exported by the plugin.
interface command-handler {
  run: func(id: string, context: command-context);
}
```

Plugin commands appear in the `Ctrl+K` / `⌘K` palette and in Settings → Keyboard like built-in ones.

### Events

```wit
interface events {
  variant event {
    session-opened(session-info),
    session-closed(session-id),
    session-failed(tuple<session-id, string>),
    host-selected(host-id),
    theme-changed(appearance),
  }
}

interface event-handler {
  on-event: func(e: event);
}
```

Events are delivered on a background queue, never on the UI thread. A slow plugin delays only its own queue.

### Terminal

```wit
interface terminal {
  // Output arrives in batches, at most every 100 ms, never per byte.
  subscribe-output: func(session: session-id) -> result<_, string>;
  send-input: func(session: session-id, text: string) -> result<_, string>;
}
```

These are enough for triggers such as auto-answering a prompt, highlighting words, or logging.

### Host sources

A plugin can provide hosts from somewhere else (AWS, Proxmox, Tailscale, a CMDB). Its hosts show in their own group and refresh on demand. Credentials still come from the vault: the plugin returns addresses and usernames, and the user picks an identity.

### UI

Plugins describe UI as data and Hexa renders it with its own components, so it follows the theme, the language setting, and keyboard rules.

```wit
interface ui {
  variant node {
    text(string),
    heading(string),
    button(button-spec),
    input(input-spec),
    %list(list<list-item>),
    row(list<node>),
    column(list<node>),
    image(asset-path),
  }
  show-panel: func(id: string, title: string, root: node);
  update-panel: func(id: string, root: node);
  notify: func(level: level, text: string);
  set-status: func(text: option<string>);
}
```

### Appearance

With `appearance`, a plugin can register themes from its `assets/` and set the window backdrop:

```wit
interface appearance {
  enum backdrop { opaque, transparent, blurred, mica, mica-alt }
  set-backdrop: func(b: backdrop, opacity: f32) -> result<_, string>;
}
```

GPUI supports all five: `Transparent` and `Blurred` on every platform where the window manager allows it, and `Mica`/`Mica Alt` on Windows 11. A transparent background is useful enough that it should also be a plain setting in Settings → Appearance, without any plugin.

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

A per-plugin key-value store, kept in `hexa.db` and sealed with the vault key like other sensitive columns, plus a private folder for larger files.

### Secrets

```wit
interface secrets {
  // Shows a dialog naming the plugin, the host, and the reason.
  // Returns the secret only if the user approves this one request.
  request-credential: func(host: host-id, reason: string) -> result<credential, denied>;
}
```

## Performance rules

- No plugin call on hot paths: rendering, per-byte terminal output, scrolling, or typing. Plugins see batched output and events, and a 10 Hz tick for decorations.
- Every call runs off the UI thread and has a time budget (see Runtime).
- Each plugin's CPU time and memory are visible in Settings → Plugins, with a button to disable it.

## Rollout

1. **Runtime and commands** (done in 0.1): loader, manifest, permissions dialog, compile cache, palette commands, notifications, storage, decorations.
2. **Events, terminal, host sources:** the automation and integration use cases.
3. **UI panels and storage.**
4. **Appearance and decorations:** backdrop, themes, particles, sprites.
5. **Distribution:** a list of plugins in Settings with install and update, and signed packages.

## Open questions

- Should plugins be signed, and by whom? Unsigned plugins could need an extra confirmation.
- Does `terminal.read` need a per-host scope (for example "only hosts tagged `lab`")?
- Decided in 0.1: plugins get no WASI file system, sockets, environment, or arguments; only clocks, random numbers, and stdout/stderr into their log.
