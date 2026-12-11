# Plugin host, phase 1: design

Date: 2026-12-11. Status: waiting for approval.

## Intent

Hexa gets a real plugin system so the **community** can extend it without forking: their own commands, decorations, and later automation, panels, and host sources. The spike on `spike/plugin-size` proved the runtime (wasmtime, about +12 MB binary, no measurable idle cost) and a decorations interface (the snow-cat plugin). This phase turns it into tidy, production code: a host crate of its own, a stable versioned API, permissions, and an SDK, so that outside authors can start building.

`docs/plugins.md` is the long-term API design and stays the reference for surfaces not built here.

## Approaches

Considered, picked **A**:

- **A. Host crate, interfaces added in phases (picked).** Core features (SSH, SFTP, forwarding, snippets, vault) stay native. Plugins add on top through versioned WIT interfaces. Every interface ships with a real example plugin that uses it, so gaps show up before the API is frozen.
- **B. Rebuild core features as plugins.** Forces a complete API but takes months, slows the core, cuts the core off from the vault, and a plugin-API bug would break SSH. The community needs a good API, not a rewritten core.
- **C. Lua scripting instead of WASM.** Easiest to write and about 1 MB, but weaker sandbox and speed, one language only, and throws the working spike away.

## The whole program, in order

This is several projects. This document designs **phase 1** only; each later phase gets its own short design.

1. **Host + commands + decorations + storage** (this document).
2. Events and terminal (session opened/closed, batched output, send input).
3. UI panels (declarative nodes rendered with Hexa's components).
4. Appearance (backdrop, themes from plugins) and host sources.
5. Distribution: plugin list in Settings with install/update, signed packages.

## Goals (phase 1)

- A plugin author can, using only the SDK and docs, build a plugin that adds palette commands, shows notifications, stores settings, and draws decorations, then install it into Hexa from a folder or a `.hexa-plugin` file.
- A user sees what each plugin may do before enabling it, can disable or remove it, and sees its CPU time and memory.
- A broken or hostile plugin cannot crash Hexa, freeze the UI, read the vault, or touch files and network.
- The WIT API is versioned (`hexa:plugin@0.1.0`) and Hexa refuses plugins built for an API it does not support, with a clear message.

## Non-goals (phase 1)

- Events, terminal access, UI panels, appearance, host sources, secrets (phases 2–4).
- A plugin store, updates, or signing (phase 5).
- Keybindings for plugin commands (palette only; keybindings come with phase 2 or later).
- Rebuilding any built-in feature as a plugin.

## Anti-goals

- A plugin can make Hexa slower to start or type in. Typing, rendering, scrolling, and terminal output never wait on a plugin.
- An installed plugin gains any power the user didn't approve.
- The API changes shape in a 0.1.x release, breaking plugins people already published.

## Constraints

- Rust 1.100.1, edition 2024, workspace lints (no `unwrap`/`expect` outside tests), rustfmt, clippy `-D warnings`, Conventional Commits, bilingual strings via `hexa_i18n`.
- wasmtime 51 + wasmtime-wasi 51 (versions proven in the spike). Plugins target `wasm32-wasip2`, built with `wit-bindgen` 0.64.
- The store is SQLite with append-only `MIGRATIONS`; per-plugin data counts as sensitive and goes in `SEALED_COLUMNS`.
- This Windows machine has little room on C:; builds run with `. .\env.ps1` and 2 jobs.

## Design

### Crates and folders

| Path | What |
|---|---|
| `crates/plugins` (`hexa-plugins`) | The host. UI-free core: manifest, registry, permissions, runtime, compile cache. `view.rs` holds the Settings → Plugins page, and `decor.rs` the GPUI decoration layer, following the logic/view split of other feature crates. |
| `crates/plugins/wit/` | The WIT package `hexa:plugin@0.1.0`, the single source of the API. |
| `crates/plugin-sdk` (`hexa-plugin-sdk`) | Rust SDK for authors: runs `wit_bindgen::generate!` on the same WIT and adds small helpers (`export_plugin!`, typed storage, color helpers). Built for `wasm32-wasip2`; excluded from the default workspace build and tested by building the examples. |
| `plugins/examples/hello-command/` | Minimal example: one palette command that shows a notification and counts runs in storage. |
| `plugins/examples/snow-cat/` | The spike's plugin, moved to the SDK. |
| `plugins/template/` | `cargo generate`-style starter that authors copy. |
| `docs/plugins.md` | Updated: phase-1 surfaces marked implemented, plus an "Authoring plugins" guide (build, manifest, permissions, install, debug log). |

`crates/app` only wires things up: it creates the plugin registry at start, adds plugin commands to the palette, mounts the decoration layer in `Workspace`, and routes notifications. `plugin_spike.rs` and the `plugin-spike` feature are not carried over.

wasmtime is always compiled into release builds (no Cargo feature). Community plugins only work if every user has the runtime, and the spike measured no idle cost; the price is about +12 MB on the binary.

### WIT (phase 1)

```wit
package hexa:plugin@0.1.0;

interface types {
  record world-state { width: f32, height: f32, mouse: option<tuple<f32, f32>>, idle-ms: u32 }
  enum level { info, success, warning, error }
}

interface host {          // always available
  log: func(level: level, text: string);
  notify: func(level: level, text: string);
}

interface commands {      // permission: commands (granted by default)
  record command { id: string, title: string, keywords: list<string> }
  register: func(cmd: command) -> result<_, string>;
}

interface storage {       // permission: storage (granted by default)
  get: func(key: string) -> option<list<u8>>;
  set: func(key: string, value: list<u8>) -> result<_, string>;
  remove: func(key: string);
}

interface decorations {   // permission: decorations
  // particles and sprites as in the spike (start-particles, spawn-sprite,
  // play, move-to, position), plus remove and clear.
}

world plugin {
  import host; import commands; import storage; import decorations;
  export init: func() -> result<_, string>;
  export run-command: func(id: string) -> result<_, string>;
  export tick: func(state: world-state);   // only called while decorations are active
}
```

Exports a plugin doesn't need are no-ops generated by the SDK's defaults. Strings shown to users (command titles, notifications) come from the plugin as-is; plugins may pass the language through a later `host.language()` call, left out of phase 1.

### Package and install

- Installed plugins live in `<data dir>/plugins/<id>/` with `plugin.toml`, `plugin.wasm`, `assets/` (format as in `docs/plugins.md`). A `.hexa-plugin` file is a zip of that folder.
- Install: Settings → Plugins → "Install from file…" (picks a `.hexa-plugin` or a folder). Hexa validates the manifest, checks `api`, shows the permission dialog, then copies it in. Reinstalling a newer version of the same `id` replaces it; if permissions grew, it asks again.
- `api = "0.1"` is accepted by hosts supporting `hexa:plugin@0.1.x`. Anything else: refused with "built for plugin API X, this Hexa supports 0.1".
- Manifest fields beyond the docs draft: `min-hexa` (optional), `homepage` (optional).

### Store

New migration adds:

- `plugins(id TEXT PRIMARY KEY, version TEXT, enabled INTEGER, granted TEXT /* JSON list */, wasm_hash TEXT)`.
- `plugin_kv(plugin_id TEXT, key TEXT, value TEXT, PRIMARY KEY(plugin_id, key))`, with `value` (base64 of the bytes, because sealed columns are text) sealed with the vault key (`SEALED_COLUMNS`), following whatever the store already does when no vault is set up. While the vault is locked, `storage.get` returns `none` and `set` returns an error; plugins are told so in the docs. Per-plugin cap: 1 MB total.

### Runtime

- **Lazy engine:** created on first enabled plugin; no plugins means no engine.
- **One thread per plugin**, owning its `Store`. The UI sends it messages (`Init`, `RunCommand(id)`, `Tick(world)`, `Shutdown`) over a channel and gets back results and host-call effects (notifications, registered commands, decoration changes). The UI thread never calls into wasm. This replaces the spike, which ticked on the UI thread.
- **Limits:** epoch interruption with budgets of 1 s for `init`, 200 ms for `run-command`, 5 ms for `tick`; a store limiter caps memory at 64 MB. A trap, panic, or three overruns in a row stop that plugin, mark it "crashed" in Settings, and show one notification. Hexa keeps running.
- **WASI:** only what `wasm32-wasip2` std needs to start: clocks, random, and stdout/stderr redirected into the plugin's log. No filesystem preopens, no sockets, no env vars. (Answers the open WASI question in `docs/plugins.md`.)
- **Compile cache:** wasmtime's serialized module in `<data dir>/plugins/.cache/<wasm_hash>-<wasmtime version>.cwasm`, loaded with `Component::deserialize_file` after a hash check. Cache files are written by Hexa only; a hash mismatch recompiles.
- **Permissions enforced in the host:** each host function checks the granted set; a denied call returns an error (or is a no-op for `notify`/`log`, which need no permission).
- **Stats:** per plugin, CPU time spent in calls and current linear memory, shown in Settings → Plugins.
- **Logs:** each plugin's `log` lines and stderr go to `<data dir>/logs/plugin-<id>.log` (rotated at 1 MB) and to Hexa's existing logs view.

### Decorations

Ported from the spike into `decor.rs`: host-simulated particles and sprites, drawn as quads with `canvas` + `paint_quad`, at most 30 fps, ticking the plugin at 10 Hz on its own thread. Nothing draws while the window is inactive or when no plugin has an active decoration. A Settings switch "Animations" (and the OS reduced-motion setting where GPUI exposes it) stops all decorations. Caps: 500 particles and 16 sprites per plugin.

### UI

- **Palette:** plugin commands appear in a "Plugins" section, labeled `<plugin name>: <title>`; running one sends `RunCommand` to the plugin.
- **Settings → Plugins:** list with name, version, author, enabled switch, permissions, CPU/memory, "crashed" state with a restart button, Remove, and "Open log". Top: "Install from file…" and "Open plugins folder".
- **Permission dialog:** plugin name, id, version, and each permission in plain language (both languages), with Allow/Cancel. Unsigned plugins (all of them, in phase 1) carry a line saying Hexa can't verify who made it.

### Testing

- Unit tests in `hexa-plugins`: manifest parsing and API check, permission enforcement, KV cap and sealing, compile-cache invalidation, limits (a test component that loops forever is stopped within budget; one that allocates past 64 MB traps), crash isolation.
- Test components are built from small sources under `crates/plugins/tests/fixtures/` for `wasm32-wasip2`. To keep `cargo test` from needing that target, the built `.wasm` fixtures are committed with a script that rebuilds them, and CI checks they're up to date.
- The snow-cat behavior test from the spike moves over as an integration test.
- CI: a job builds the SDK, template, and examples for `wasm32-wasip2`.

## Left to the builder

- Exact names inside the WIT, as long as the shape above holds.
- Channel and threading details, and how effects are batched back to the UI.
- The SDK's helper API surface beyond `export_plugin!` and typed storage.
- Layout of the Settings page within existing `hexa_theme::ui` helpers.
- Whether `.hexa-plugin` extraction uses `zip` or an existing dependency.

## Calls made without asking

- wasmtime always on in release builds (+12 MB), no feature flag.
- Phase 1 includes storage and the decorations port, not just commands, so both example plugins work.
- No keybindings for plugin commands yet.
- Minimal WASI, no filesystem or network for plugins.
- Plugin KV data sealed with the vault key; unavailable while locked.
- Committed `.wasm` test fixtures so `cargo test` doesn't need the wasm target.
