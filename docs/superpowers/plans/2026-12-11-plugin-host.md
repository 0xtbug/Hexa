# Plugin host (phase 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A production plugin host in `crates/plugins` that loads community WebAssembly plugins with permissions, limits, palette commands, notifications, sealed storage, and decorations, plus a Rust SDK, examples, and an authoring guide.

**Architecture:** `hexa-plugins` is UI-free at its core (manifest, registry, runtime) and holds two GPUI files (`view.rs` page, `decor.rs` layer). Each enabled plugin runs on its own OS thread that owns its wasmtime `Store`; the UI thread sends `Request`s and drains `Effect`s, and never calls into wasm. `crates/app` only wires the host into the workspace, palette, and sidebar.

**Tech Stack:** Rust 1.100.1 (edition 2024), wasmtime 51 + wasmtime-wasi 51 (component model, Cranelift), wit-bindgen 0.64, target `wasm32-wasip2`, GPUI via gpui-kit 0.12, SQLite via the existing `hexa-store`.

**Spec:** `docs/superpowers/specs/2026-12-11-plugin-host-design.md`. Long-term API reference: `docs/plugins.md`. Working spike for reference (do not merge): branch `spike/plugin-size`, file `crates/app/src/plugin_spike.rs` and `plugins/snow-cat/`.

## Global Constraints

- Every crate has `[lints] workspace = true`; no `unwrap`/`expect`/`dbg!`/`todo!` outside tests. `cargo clippy --workspace --all-targets --exclude hexa-story -- -D warnings` and `cargo fmt --all --check` pass after every task.
- On this machine run cargo from PowerShell after `. .\env.ps1`; never raise `jobs = 2`. C: has under 200 MB free: if a build fails with a disk or linker error, stop and tell the user rather than deleting anything.
- WIT package `hexa:plugin@0.1.0`; manifest `api = "0.1"` accepted, anything else refused with the message "built for plugin API {X}, this Hexa supports 0.1" (`tf!` with Indonesian "dibuat untuk API plugin {X}, Hexa ini mendukung 0.1").
- Budgets: `init` 1 s, `run-command` 200 ms, `tick` 5 ms. Memory cap 64 MB per plugin. KV cap 1 MB total per plugin. Decorations: 500 particles and 16 sprites per plugin, drawn at most 30 fps, plugin `tick` at 10 Hz.
- Plugin log file: `<data dir>/logs/plugin-<id>.log`, rotated at 1 MB (keep one `.1`). Compile cache: `<data dir>/plugins/.cache/<wasm_hash>-<wasmtime version>.cwasm`. Installed plugins: `<data dir>/plugins/<id>/{plugin.toml,plugin.wasm,assets/}`.
- WASI: clocks, random, stdout/stderr only (into the plugin log). No preopened dirs, no sockets, no env vars, no args.
- wasmtime is a normal (non-optional) dependency of `hexa-plugins`; no Cargo feature.
- Every user-visible string goes through `hexa_i18n::t` / `tf!` in English and Indonesian.
- Commits: Conventional Commits, scope = crate dir (`plugins`, `store`, `app`, …). **No `Co-Authored-By` or "Generated with" lines.**

## Review Focus

- **A plugin whose `id` contains `/`, `..`, or `\`** must be refused at install, since the id becomes a folder name. Test in Task 2 (`manifest_rejects_path_like_ids`).
- **A `.hexa-plugin` zip with entries like `../../evil` or absolute paths** must not write outside the target folder. Test in Task 5 (`install_rejects_zip_slip`).
- **Vault locked when a plugin starts, then unlocked:** `storage.get` returns none and `set` errors before; after unlock the plugin's stored values are visible without restarting Hexa. Test in Task 4 (`storage_reloads_after_unlock`) and wiring in Task 7.
- **A plugin that panics or times out in `init`** must end up `Crashed` with its reason, never block the UI or other plugins. Test in Task 4 (`init_timeout_marks_crashed_and_other_plugin_still_runs`).
- **A cached `.cwasm` that is truncated or from another wasmtime version** must recompile, not crash (`Component::deserialize_file` is `unsafe` and trusts its input). Test in Task 3 (`corrupt_cache_recompiles`).

---

### Task 1: Store tables for plugins and their key-value data

**Files:**
- Modify: `crates/store/src/lib.rs` (append to `MIGRATIONS`, add to `SEALED_COLUMNS`, new methods near the settings methods ~line 809)
- Modify: `crates/store/src/model.rs` (new `PluginRecord`)

**Interfaces:**
- Produces:
  - `pub struct PluginRecord { pub id: String, pub version: String, pub enabled: bool, pub granted: Vec<String>, pub wasm_hash: String }`
  - `Store::plugins(&self) -> Result<Vec<PluginRecord>>`
  - `Store::save_plugin(&self, p: &PluginRecord) -> Result<()>` (insert or replace)
  - `Store::set_plugin_enabled(&self, id: &str, enabled: bool) -> Result<()>`
  - `Store::remove_plugin(&self, id: &str) -> Result<()>` (also deletes its `plugin_kv` rows)
  - `Store::plugin_kv(&self, id: &str) -> Result<Vec<(String, String)>>` (values unsealed)
  - `Store::set_plugin_kv(&self, id: &str, key: &str, value: Option<&str>) -> Result<()>` (`None` deletes)
  - `Store::can_read_sealed(&self) -> bool`: true when the field key is set or no vault exists (no `vault_meta` row).

- [ ] **Step 1: Write failing tests** in the existing `mod tests` of `crates/store/src/lib.rs`:
  - `plugin_records_round_trip`: save a record with `granted = ["commands","decorations"]`, read back equal; `set_plugin_enabled(false)` is reflected; `remove_plugin` removes it and its kv rows.
  - `plugin_kv_is_sealed_with_vault_key`: on `open_in_memory`, `set_field_key([7;32])`, `set_plugin_kv("a","k",Some("v"))`; raw `SELECT value FROM plugin_kv` starts with `enc1:`; `plugin_kv("a") == [("k","v")]`.
  - `can_read_sealed_follows_vault`: true on a fresh store; after inserting a `vault_meta` row and no key, false; after `set_field_key`, true.
- [ ] **Step 2:** `cargo test -p hexa-store plugin` → FAIL (methods missing).
- [ ] **Step 3: Implement.** Append one migration:
  ```sql
  CREATE TABLE plugins (id TEXT PRIMARY KEY, version TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 0,
                        granted TEXT NOT NULL DEFAULT '', wasm_hash TEXT NOT NULL DEFAULT '');
  CREATE TABLE plugin_kv (plugin_id TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL,
                          PRIMARY KEY (plugin_id, key));
  ```
  `granted` is a comma-joined list (permission names never contain commas). Add `("plugin_kv", &["value"])` to `SEALED_COLUMNS` (the table has a rowid, which `seal_plain_rows` needs). Values are written with the existing private `seal`/`unseal`.
- [ ] **Step 4:** `cargo test -p hexa-store` → all PASS (including `migrations_are_idempotent`).
- [ ] **Step 5:** Commit `feat(store): add plugin records and sealed plugin storage`.

### Task 2: `hexa-plugins` crate, WIT, manifest and permissions

**Files:**
- Create: `crates/plugins/Cargo.toml`, `crates/plugins/src/lib.rs`, `crates/plugins/src/manifest.rs`, `crates/plugins/src/permission.rs`
- Create: `crates/plugins/wit/hexa-plugin.wit`
- Modify: root `Cargo.toml` (member `crates/plugins`, workspace deps `hexa-plugins`, `serde = { version = "1", features = ["derive"] }`, `toml = "0.9"`)

**Interfaces:**
- Produces:
  - `pub const API_VERSION: &str = "0.1";`
  - `pub struct Manifest { pub id: String, pub name: String, pub version: String, pub api: String, pub description: String, pub author: Option<String>, pub homepage: Option<String>, pub min_hexa: Option<String>, pub permissions: BTreeSet<Permission> }`
  - `Manifest::parse(text: &str) -> Result<Manifest>`; `Manifest::load(dir: &Path) -> Result<Manifest>` (reads `plugin.toml`)
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)] pub enum Permission { Commands, Storage, Decorations }` with `as_str()` (`"commands"`, `"storage"`, `"decorations"`), `parse(&str) -> Option<Self>`, `describe(self) -> &'static str` (bilingual), `granted_by_default(self) -> bool` (true for Commands and Storage).
  - `pub fn new_permissions(wanted: &BTreeSet<Permission>, granted: &BTreeSet<Permission>) -> BTreeSet<Permission>` (what still needs asking).

- [ ] **Step 1: Write the WIT** at `crates/plugins/wit/hexa-plugin.wit`: package `hexa:plugin@0.1.0`; `interface types` (`world-state { width: f32, height: f32, mouse: option<tuple<f32,f32>>, idle-ms: u32 }`, `enum level { info, success, warning, error }`, and the spike's `particles` and `sprite` records); interfaces `host` (`log`, `notify`), `commands` (`record command { id: string, title: string, keywords: list<string> }`, `register -> result<_, string>`), `storage` (`get`, `set -> result<_, string>`, `remove`), `decorations` (spike's `start-particles`, `spawn-sprite -> u32`, `play`, `move-to`, `position`, plus `remove(id: u32)` and `clear()`); `world plugin` importing all four and exporting `init: func() -> result<_, string>`, `run-command: func(id: string) -> result<_, string>`, `tick: func(state: world-state)`. Copy the record shapes from the spike's `plugins/wit/hexa-plugin.wit`.
- [ ] **Step 2: Write failing tests** in `manifest.rs`:
  - `parses_full_manifest`: the TOML from `docs/plugins.md` plus `author`, `homepage`, `min-hexa`; fields and `permissions == {Decorations}` (keys with `false` are left out).
  - `rejects_other_api_version`: `api = "0.2"` → error whose text contains `"0.2"` and `"0.1"`.
  - `manifest_rejects_path_like_ids`: ids `"../x"`, `"a/b"`, `"a\\b"`, `""`, `"."` are refused; `"dev.example.snow-cat"` is fine. Rule: `^[a-z0-9][a-z0-9.-]{0,63}$`.
  - `rejects_unknown_permission`: `[permissions] network = true` → error naming `network`.
  - In `permission.rs`: `new_permissions_lists_only_ungranted`.
- [ ] **Step 3:** `cargo test -p hexa-plugins` → FAIL.
- [ ] **Step 4: Implement** with serde + toml (`rename_all = "kebab-case"`, `[permissions]` as `BTreeMap<String, bool>` then mapped). Every module starts with a `//!` line.
- [ ] **Step 5:** `cargo test -p hexa-plugins` → PASS; clippy and fmt clean.
- [ ] **Step 6:** Commit `feat(plugins): add plugin API WIT, manifest and permissions`.

### Task 3: SDK, test fixtures and the runtime core

**Files:**
- Create: `crates/plugin-sdk/{Cargo.toml,src/lib.rs}` (not a workspace member: add `"crates/plugin-sdk"` to `[workspace] exclude`; it has its own `[workspace]`-less manifest pointing at `../plugins/wit`)
- Create: `crates/plugins/tests/fixtures/{hello,spin,hog,panic}/` (each a tiny cdylib using the SDK) and `crates/plugins/tests/fixtures/*.wasm` (built, committed)
- Create: `scripts/build-plugin-fixtures.ps1` and `scripts/build-plugin-fixtures.sh`
- Create: `crates/plugins/src/runtime.rs`, `crates/plugins/src/cache.rs`
- Modify: `crates/plugins/Cargo.toml` (`wasmtime = { version = "51", default-features = false, features = ["runtime", "cranelift", "component-model", "std"] }`, `wasmtime-wasi = { version = "51", default-features = false }`, `sha2 = "0.10"`)

**Interfaces:**
- Consumes: `Manifest`, `Permission` (Task 2).
- Produces:
  - SDK: `hexa_plugin_sdk::export_plugin!(Type)` where `Type: Plugin`; `pub trait Plugin { fn init() -> Result<(), String> { Ok(()) } fn run_command(id: String) -> Result<(), String> { Err(format!("unknown command {id}")) } fn tick(state: WorldState) {} }`; re-exports the generated imports as `hexa_plugin_sdk::{host, commands, storage, decorations, types}`; `storage::get_str/set_str` helpers.
  - `pub struct Engine` (wraps `wasmtime::Engine` with epoch interruption on and a 1 ms epoch ticker thread started on first use); `Engine::shared() -> Result<&'static Engine>` (lazy, `OnceLock`).
  - `pub fn load_component(engine: &Engine, wasm: &Path, cache_dir: &Path) -> Result<(Component, String /* wasm_hash hex sha256 */)>`
  - `pub struct Instance` with `Instance::new(engine, component, ctx: HostCtx) -> Result<Instance>`, `call_init(&mut self) -> Result<()>`, `call_run_command(&mut self, id: &str) -> Result<()>`, `call_tick(&mut self, state: WorldState) -> Result<()>`, `take_effects(&mut self) -> Vec<Effect>`, `memory_bytes(&self) -> usize`, `cpu_time(&self) -> Duration`.
  - `pub struct HostCtx { pub plugin_id: String, pub granted: BTreeSet<Permission>, pub kv: Option<BTreeMap<String, Vec<u8>>> /* None = vault locked */, pub log_path: PathBuf }`
  - `pub enum Effect { Notify(Level, String), Command(CommandSpec), KvSet(String, Option<Vec<u8>>), Decor(DecorChange) }` where `DecorChange` mirrors the decorations calls (`StartParticles(Particles)`, `Spawn { id: u32, sprite: Sprite }`, `Play { id, frames: Vec<u32>, fps: u32 }`, `MoveTo { id, x, y, speed }`, `Remove(u32)`, `Clear`).

- [ ] **Step 1: SDK.** Implement the trait and macro over `wit_bindgen::generate!({ path: "../plugins/wit", world: "plugin" })`. Fixtures: `hello` (registers command `hello.greet` "Say hello", on run notifies `info` "hello" and increments storage key `count`), `spin` (`init` loops forever), `hog` (`init` allocates 200 MB in 1 MB vectors), `panic` (`run-command` panics). Build scripts run `cargo build --release --target wasm32-wasip2` in each fixture dir and copy `<name>.wasm` next to the folders. Run the PowerShell script; commit the four `.wasm` files.
- [ ] **Step 2: Write failing tests** in `crates/plugins/tests/runtime.rs` (load fixtures via `env!("CARGO_MANIFEST_DIR")`):
  - `hello_registers_and_runs_command`: init → effects contain `Command` with id `hello.greet`; `call_run_command("hello.greet")` → `Notify(Info, "hello")` and `KvSet("count", Some(b"1"))`.
  - `denied_permission_returns_error`: `hello` with `granted = {}` → `init` fails with an error mentioning `commands` (the SDK passes the `register` error up).
  - `locked_storage_get_none_set_errors`: `kv: None` → `run-command` result is `Err` containing "locked".
  - `kv_cap_is_one_megabyte`: a `set` that would bring the total over 1 048 576 bytes errors.
  - `spin_init_is_stopped_within_budget`: `call_init` on `spin` returns `Err` within 1.5 s.
  - `hog_is_stopped_by_memory_cap`: `call_init` on `hog` returns `Err`; `memory_bytes() <= 64 * 1024 * 1024`.
  - `panic_is_an_error_not_a_crash`: `call_run_command` on `panic` returns `Err`.
  - `cache_is_reused` and `corrupt_cache_recompiles` (Review Focus): second `load_component` creates no new file; overwriting the `.cwasm` with 10 junk bytes still loads.
- [ ] **Step 3:** `cargo test -p hexa-plugins --test runtime` → FAIL.
- [ ] **Step 4: Implement** `runtime.rs` and `cache.rs`. WASI via `WasiCtxBuilder::new()` with stdout/stderr piped to `log_path` and nothing else; `wasmtime_wasi::p2::add_to_linker_sync`. Epoch deadline set before each call from the budgets in Global Constraints (in 1 ms ticks); memory via `Store::limiter` with `StoreLimitsBuilder::new().memory_size(64 << 20)`. CPU time is the wall time spent inside calls. Host functions check `granted` and return `Err("permission '<name>' not granted")`. Cache: key = sha256 of the wasm bytes; file name per Global Constraints; on deserialize error or missing file, compile and write atomically (temp file + rename). The one `unsafe` block around `deserialize_file` carries a `// SAFETY:` comment saying only Hexa writes that folder and the name includes the hash and wasmtime version.
- [ ] **Step 5:** `cargo test -p hexa-plugins` → PASS. Clippy, fmt.
- [ ] **Step 6:** Commit `feat(plugins): add plugin SDK and sandboxed runtime`.

### Task 4: Per-plugin worker threads

**Files:**
- Create: `crates/plugins/src/worker.rs`
- Test: `crates/plugins/tests/worker.rs`

**Interfaces:**
- Consumes: `Instance`, `HostCtx`, `Effect`, `load_component` (Task 3).
- Produces:
  - `pub enum Request { Init, RunCommand(String), Tick(WorldState), KvUnlocked(BTreeMap<String, Vec<u8>>), Shutdown }`
  - `pub enum Status { Starting, Running, Crashed(String), Stopped }`
  - `pub struct Worker` with `Worker::spawn(id: String, wasm: PathBuf, ctx: HostCtx, cache_dir: PathBuf) -> Worker` (thread named `plugin-<id>`; sends `Init` itself), `send(&self, r: Request)`, `drain(&self) -> Vec<Effect>` (non-blocking), `status(&self) -> Status`, `stats(&self) -> Stats { cpu: Duration, memory: usize }`, and `Drop` sends `Shutdown` and does not join.
  - Ticks are coalesced: if a `Tick` is queued while one is pending, only the newest runs.

- [ ] **Step 1: Write failing tests:**
  - `worker_runs_hello_and_reports_effects` (poll `drain` up to 2 s).
  - `init_timeout_marks_crashed_and_other_plugin_still_runs` (Review Focus): spawn `spin` and `hello` together; within 2 s `spin` is `Crashed(_)` whose text mentions the time limit, and `hello`'s command runs.
  - `call_after_crash_is_ignored`: `RunCommand` to a crashed worker produces no effects and no panic.
  - `storage_reloads_after_unlock` (Review Focus): `hello` with `kv: None`; `RunCommand` errors; send `KvUnlocked({"count": b"4"})`; `RunCommand` → `KvSet("count", Some(b"5"))`.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement with `std::sync::mpsc` both ways and an `Arc<Mutex<(Status, Stats)>>`. Any `Err` from a call whose cause is a trap (timeout, memory, panic) sets `Crashed(reason)`; a plain `Err(String)` returned by the plugin is logged and turned into `Effect::Notify(Error, "<plugin name>: <msg>")`. **Step 4:** PASS. **Step 5:** Commit `feat(plugins): run each plugin on its own worker thread`.

### Task 5: Registry: discover, install, enable, remove

**Files:**
- Create: `crates/plugins/src/registry.rs`
- Modify: `crates/plugins/Cargo.toml` (`zip = { version = "2", default-features = false, features = ["deflate"] }`, `hexa-store`, `tempfile` as dev-dependency)

**Interfaces:**
- Consumes: `Manifest`, `Permission`, `new_permissions`, `Worker`, `HostCtx`, store methods from Task 1.
- Produces:
  - `pub struct Installed { pub manifest: Manifest, pub dir: PathBuf, pub record: PluginRecord }`
  - `pub struct Registry` with `Registry::new(data_dir: PathBuf) -> Registry`, `scan(&mut self, store: &Store) -> Vec<(PathBuf, anyhow::Error)>` (bad folders are reported, not fatal), `installed(&self) -> &[Installed]`, `prepare_install(&self, source: &Path) -> Result<Pending>` (folder or `.hexa-plugin`; unpacks to `plugins/.staging/<random>`; validates manifest and that `plugin.wasm` exists), `commit_install(&mut self, p: Pending, approved: BTreeSet<Permission>, store: &Store) -> Result<()>` (atomic rename into `plugins/<id>`, replacing an older version), `remove(&mut self, id: &str, store: &Store) -> Result<()>`, `set_enabled(&mut self, id: &str, on: bool, store: &Store) -> Result<()>`.
  - `pub struct Pending { pub manifest: Manifest, pub needs_approval: BTreeSet<Permission>, staging: PathBuf }`

- [ ] **Step 1: Write failing tests** (tempdir data dirs, `Store::open_in_memory`):
  - `install_from_folder_then_scan_finds_it`, `reinstall_newer_version_replaces`, `reinstall_with_more_permissions_needs_approval` (only the new one is in `needs_approval`), `remove_deletes_folder_and_records`, `scan_reports_broken_manifest_and_keeps_others`.
  - `install_rejects_zip_slip` (Review Focus): zip with `../../evil.txt` and `/abs.txt` → error, and nothing written outside staging.
  - `install_refuses_wrong_api` with the exact message from Global Constraints.
- [ ] **Step 2:** FAIL. **Step 3:** implement (use `ZipFile::enclosed_name`; reject entries where it is `None`). **Step 4:** PASS. **Step 5:** Commit `feat(plugins): install, scan and remove plugins`.

### Task 6: Decoration layer

**Files:**
- Create: `crates/plugins/src/decor.rs`
- Test: `crates/plugins/tests/snow_cat.rs` and fixture `crates/plugins/tests/fixtures/snow-cat.wasm` (built from `plugins/examples/snow-cat`, created here by moving the spike's `plugins/snow-cat` source onto the SDK)

**Interfaces:**
- Consumes: `DecorChange`, `Request::Tick`, `Worker` (Tasks 3–4).
- Produces:
  - `pub struct DecorState` (UI-free): `apply(&mut self, plugin: &str, c: DecorChange)`, `advance(&mut self, dt: Duration, bounds: Size)`, `quads(&self) -> Vec<(Bounds<Pixels>, Hsla)>`, `is_active(&self) -> bool`, `remove_plugin(&mut self, plugin: &str)`. Enforces the 500 particle / 16 sprite caps per plugin (extra spawns are ignored and logged).
  - `pub struct DecorLayer` (GPUI view): `DecorLayer::new(host: Entity<PluginHost>, cx)`; draws `DecorState::quads()` with `canvas` + `paint_quad` at ≤30 fps via `request_animation_frame` only while `window.is_window_active()`, `state.is_active()`, and the animations setting is on; every 3rd frame sends `Tick(world)` to workers with active decorations.

- [ ] **Step 1:** Move `plugins/snow-cat` from `spike/plugin-size` to `plugins/examples/snow-cat`, port it to `hexa-plugin-sdk` (`git show spike/plugin-size:plugins/snow-cat/src/lib.rs` for the source), build it into the fixture path via the fixtures script.
- [ ] **Step 2: Write failing tests:** port `snow_cat_wanders_chases_and_sleeps` from the spike's `plugin_spike.rs`, driving a `Worker` + `DecorState` headless with the same assertions (140 particles; sitting frame `[4]`; walking `[0,1,2,3]` at speed 60 toward y 764; chase at 160 to x 76 facing left; sits at cursor; after 7000 ms idle frame `[5]` with x unchanged). Add `caps_limit_particles_and_sprites` on `DecorState`.
- [ ] **Step 3:** FAIL. **Step 4:** implement `DecorState` from the spike's `quads()`/`advance()` logic and the view. **Step 5:** PASS. **Step 6:** Commit `feat(plugins): draw plugin decorations`.

### Task 7: Plugin host entity and app wiring

**Files:**
- Create: `crates/plugins/src/host.rs` (GPUI entity)
- Modify: `crates/app/Cargo.toml`, `crates/app/src/workspace.rs` (field, constructor, render root, vault unlock), `crates/app/src/palette.rs` (`items`), `crates/settings/src/lib.rs` + `view.rs` (Animations switch)

**Interfaces:**
- Consumes: `Registry`, `Worker`, `DecorState`, `DecorLayer`.
- Produces:
  - `pub struct PluginHost` (`Entity`): `PluginHost::new(store: Rc<Store>, data_dir: PathBuf, cx) -> Self` (scans, spawns workers for enabled plugins, polls `drain` every 50 ms on the foreground executor), `commands(&self) -> Vec<PluginCommand { plugin_id, plugin_name, id, title, keywords }>`, `run_command(&self, plugin_id: &str, id: &str)`, `vault_unlocked(&mut self, cx)` (loads each plugin's KV from the store and sends `KvUnlocked`), `restart(&mut self, id, cx)`, plus the registry operations from Task 5 passed through and re-spawning/stopping workers.
  - `pub enum PluginHostEvent { Notify(Level, String) }` — the workspace turns it into `window.push_notification` (`Notification::info/success/warning/error`).
  - `KvSet` effects are written with `Store::set_plugin_kv` (base64 standard encoding of the bytes, `base64 = "0.22"`).
  - Setting key `appearance.animations` (on when unset) with `hexa_settings::animations(store) -> bool`; Settings shows it as "Animations" / "Animasi" next to the theme.

- [ ] **Step 1: Write failing tests** for the UI-free `CommandBook` in `host.rs` (`apply(&mut self, plugin_id: &str, plugin_name: &str, e: &Effect)`, `list(&self) -> Vec<PluginCommand>`, `remove_plugin(&mut self, id: &str)`): `book_collects_registered_commands`, `reregistering_same_id_replaces`, `removing_plugin_drops_its_commands`. The entity itself is checked by hand in Step 4.
- [ ] **Step 2:** FAIL. **Step 3: Implement** the entity, then wire `app`: workspace field `plugins: Entity<PluginHost>`; render root `.relative().child(DecorLayer)`; palette section `t("Plugins","Plugin")` with label `"{plugin_name}: {title}"`, icon `IconName::Puzzle` if gpui-kit has it, else `IconName::Command`; call `vault_unlocked` wherever the workspace learns the vault opened (find the vault unlock event the workspace already subscribes to). **Step 4:** `cargo test --workspace --exclude hexa-story` → PASS; run the app with `HEXA_DATA_DIR` scratch + `hello` installed and see the palette command produce a notification. **Step 5:** Commit `feat(app): load plugins and show their commands in the palette`.

### Task 8: Plugins page and permission dialog

**Files:**
- Create: `crates/plugins/src/view.rs`
- Modify: `crates/app/src/section.rs` (add `Section::Plugins`, label `t("Plugins","Plugin")`, in `NAVIGATION` after `History`), `crates/app/src/workspace.rs` (`open_section` arm)

**Interfaces:**
- Consumes: `PluginHost` (Task 7).
- Produces: `pub struct PluginsView` built with `hexa_theme::ui` helpers (`page_body`, `section`, `card`, `empty_state`, `toolbar`).

- [ ] **Step 1: Build the page:** toolbar with "Install from file…" (GPUI path prompt, files and folders, like `crates/app/src/backup.rs`) and "Open plugins folder"; one card per plugin: name, version, author, description, enabled switch, permission list (`Permission::describe`), CPU time and memory (refreshed every 2 s while the page is visible), status (`Crashed(reason)` shows the reason and a Restart button), "Open log", Remove (confirm dialog). Empty state: "No plugins yet" / "Belum ada plugin" with a link to the authoring guide.
- [ ] **Step 2: Permission dialog** on install: plugin name, id, version, each permission in `needs_approval` with its description, and the line "Hexa can't verify who made this plugin. Only install plugins you trust." / "Hexa tidak bisa memastikan siapa pembuat plugin ini. Pasang hanya plugin yang kamu percaya."; Allow → `commit_install` and enable; Cancel → staging removed.
- [ ] **Step 3: Verify by hand** (no GPUI view tests exist in the repo): with scratch `HEXA_DATA_DIR`, install `plugins/examples/hello-command` as a folder and `snow-cat` as a `.hexa-plugin` zip, toggle, restart a crashed `spin` fixture, remove. Note results in the commit body.
- [ ] **Step 4:** clippy, fmt, tests. Commit `feat(plugins): add plugins page and install dialog`.

### Task 9: Examples, template, CI, and docs

**Files:**
- Create: `plugins/examples/hello-command/` (same behavior as the `hello` fixture, with `plugin.toml`), `plugins/template/` (`Cargo.toml`, `src/lib.rs` with one command, `plugin.toml`, `README.md` with build and pack steps)
- Create: `scripts/pack-plugin.ps1` / `.sh` (build + zip into `<id>-<version>.hexa-plugin`)
- Modify: `.github/workflows/ci.yml` (new job `plugins`: add target `wasm32-wasip2`, build SDK, template, examples; rebuild fixtures and `git diff --exit-code crates/plugins/tests/fixtures`)
- Modify: `docs/plugins.md` (status line; mark commands, storage, decorations, notifications as implemented in 0.1; add "Authoring plugins": prerequisites, start from template, manifest, permissions, build, pack, install, logs, limits, vault-locked storage; note that a timeout or trap stops the plugin until Restart), `docs/architecture.md` (the `plugins` crate), `docs/features.md` (Plugins page, Animations setting), `docs/security.md` (plugin sandbox and sealed KV), `AGENTS.md` (architecture bullet for `plugins`, fixture rebuild command), `README.md` (plugins line)

- [ ] **Step 1:** Create examples, template, pack script; build both examples with the pack script → two `.hexa-plugin` files.
- [ ] **Step 2:** CI job; validate the YAML parses.
- [ ] **Step 3:** Docs as listed.
- [ ] **Step 4:** Full check: `cargo fmt --all --check`, clippy, `cargo test --workspace --exclude hexa-story`, `cargo build -p hexa --release`; record exe size against the 57.06 MB spike measurement.
- [ ] **Step 5:** Commit `docs(plugins): add authoring guide, examples and template` and `ci: build plugin SDK and examples` as two commits.

## Deviations from the spec (decided here)

- A timeout or trap stops the plugin at once (component instances can't be re-entered after a trap), instead of "three overruns in a row". The user restarts it from the Plugins page.
- Plugin logs go to their own file plus "Open log"; Hexa's Logs page holds session history, not log lines.
- The Plugins page is its own sidebar section rather than a sub-page of Settings, matching how other features get pages.
- Storage keeps a per-plugin copy in the worker and persists changes through `KvSet` effects, so plugin threads never touch the (single-threaded) `Store`.
