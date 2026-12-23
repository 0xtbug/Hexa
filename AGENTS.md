# AGENTS.md

Guidance for AI coding agents (Claude Code, Codex, Gemini CLI, Cursor, Copilot, and others) working in this repository. This is the single source of truth; agent-specific files only point here.

Hexa is a native SSH client (hosts, terminal, SFTP, port forwarding, encrypted vault) written in Rust on GPUI / GPUI Kit.

## Read the docs first

Before changing code, read the files in `docs/` that cover the area you're touching:

- `docs/architecture.md`: how the crates fit together.
- `docs/security.md`: what is encrypted and how. Read it before touching the vault, the store's sealed columns, backups, or known hosts.
- `docs/features.md`: what each feature does, terminal themes, and default shortcuts.
- `docs/getting-started.md`: data folders, portable mode, and the test SSH server.
- `docs/release.md`: branches, CI, and packaging.
- `docs/plugins.md`: the entry to the plugin docs in `docs/plugins/` (a first plugin, widgets, manifest and permissions, API reference, behavior and limits, testing, publishing; `design.md` is for work on Hexa itself). Read it before any plugin work. Plugins live in the separate Hexa-plugins repository: ready-to-use ones in `plugins/`, small ones to learn from in `examples/`.

When a change alters behavior those docs describe (a feature, shortcut, data location, or security property), update the doc in the same change.

## Commands

```sh
cargo run -p hexa                                    # run the app (default member is crates/app)
cargo build -p hexa --release
cargo test --workspace --exclude hexa-story          # all tests (what CI runs)
cargo fmt --all                                      # format (CI runs `cargo fmt --all --check`)
cargo clippy --workspace --all-targets --exclude hexa-story -- -D warnings   # lint (CI fails on warnings)
cargo test -p hexa-store                             # one crate
cargo test -p hexa-store migrations_are_idempotent   # one test by name filter
cargo run -p hexa-story                              # component/color gallery
```

- Test SSH server (password `hexa`, any public key accepted):
  `cargo run -p hexa-session --features test-server --example test_server -- 2222 .cache/test-host-key .cache/test-data/sftp-root`
- Run against scratch data instead of the real DB: `HEXA_DATA_DIR=.cache/test-data cargo run -p hexa` (PowerShell: `$env:HEXA_DATA_DIR = "$PWD\.cache\test-data"`).
- On this Windows machine, `. .\env.ps1` puts the toolchain, cargo cache and temp under `.cache/` (C: is nearly full). `.cargo/config.toml` caps builds at 2 jobs for the same reason; don't raise it.
- Toolchain is pinned to Rust 1.100.1 (`rust-toolchain.toml`), edition 2024.
- Dev profile compiles our crates at opt-level 0 but dependencies at 2 (GPUI is unusable unoptimized).

## Architecture

Cargo workspace, one crate per area under `crates/`; crate names are `hexa-<dir>` (the app binary is `hexa`). The plugin crates sit together under `crates/plugin/` and are named `hexa-plugin-<dir>` (`plugin/cli` builds `cargo-hexa`). Feature crates (`hosts`, `vault`, `sftp`, `forwarding`, `snippets`, `settings`) typically split logic from a `view.rs` that holds the GPUI screen; `app` composes them.

- **app**: window, tabs, workspaces, connect flow, command palette, backup, updater. `workspace.rs` is the central hub (by far the largest file); the GPUI `actions!` and the `Workspace` struct live there. `main.rs` sets up portable mode (`data/` folder next to the exe or "portable" in its name sets `HEXA_DATA_DIR`), then opens the store; the app quits if the DB can't open.
- **session**: UI-free SSH layer on russh. One shared connection per host is reused by terminal, SFTP and port forwarding. All async SSH work runs on the global tokio runtime from `hexa_session::runtime()` (2 worker threads); UI code spawns onto it rather than creating runtimes. Also Telnet/serial and the `test-server` feature (in-process SSH server used by integration tests in `session`, `sftp`, `forwarding`).
- **store**: the single SQLite file `hexa.db`. Schema changes are appended to the `MIGRATIONS` array (each bumps `PRAGMA user_version`); never edit an existing migration. Text columns listed in `SEALED_COLUMNS` are encrypted with the vault key (`seal.rs`); when locked they read as `LOCKED`. New columns that name or locate a server should be added there.
- **vault**: XChaCha20-Poly1305 + Argon2id crypto, identities/keys, with the vault key sealed by the OS key store (DPAPI / Keychain / Secret Service). See `docs/security.md` before touching crypto or what gets encrypted.
- **terminal**: `TerminalView` over `alacritty_terminal`, local PTY or remote channel; color schemes are JSON (`themes/terminal.json`, user themes folder).
- **settings**: settings page and editable keymap (`keymap.rs`): `KeyCommand` entries with GPUI keystroke defaults, user overrides stored in the DB and bound after GPUI Kit's own bindings.
- **theme**: UI theme from `themes/hexa.json`, OS logos, icons.
- **i18n**: English + Indonesian. Every user-facing string goes through `t("English", "Indonesia")` or `tf!("…{x}", "…{x}", x)`; add both languages.
- **plugin/runtime**: the plugin sandbox with no UI (manifest, permissions, wasmtime runtime, compile cache), shared by Hexa and the authors' test harness. The API is the WIT in `crates/plugin/runtime/wit/v<version>/` (now only `v0.9`, package `hexa:plugin@0.9.0`); a released version folder is never edited, and a new capability means a new version folder. Hexa runs one API version at a time: a new version replaces the old folder, the SDK moves with it, and the change is marked breaking. Its `engine` feature (default) gates wasmtime, so tools that only read manifests skip it. Tests load the `.wasm` fixtures in `crates/plugin/runtime/tests/fixtures`; they are rebuilt with `scripts/build-plugin-fixtures.ps1` (or `.sh`, needs `rustup target add wasm32-wasip2`), committing the `.wasm` files. `cat.wasm` is the Hexa-plugins `plugins/cat` build, copied in by hand.
- **plugin docs**: `docs/plugins/api.md` is generated from the WIT, the SDK and the compiled samples in `docs/plugins/samples`; never edit it by hand. After changing one of those, run `UPDATE_DOCS=1 cargo test -p hexa-plugin-runtime --test api_docs` (the test fails while the page is out of date).
- **plugin/host**: the plugin host on the GPUI side, re-exporting `plugin/runtime`. Each plugin runs on its own thread (`worker.rs`); the UI drains its effects in `host.rs`; `registry.rs` installs and scans; `view.rs` is the Plugins page, with the catalog in `view/browse.rs` and a plugin's page in `view/detail.rs`; `host/updates.rs` updates catalog plugins at startup.
- **plugin/sdk**: the Rust SDK for plugin authors, outside the workspace (built only for `wasm32-wasip2`). The starter is the template in `crates/plugin/cli/template`, which `cargo hexa new` copies.
- **plugin/cli** (`cargo-hexa`): `cargo hexa new | check | build | pack | keygen | dev` for plugin authors (`pack --key` signs with an author key, checked in `plugin/runtime/src/author.rs`; it also writes the `.hexa-page` the catalog shows), and `index` for the catalog's release workflow. It embeds `template/` (its manifest is `Cargo.toml.tmpl`, so `cargo package` keeps it), so a template change ships with the tool. To try the template, run `cargo hexa new` rather than building the folder in place.
- **plugin/test** (`hexa-plugin-test`): the harness plugin authors test with: a built plugin in the real sandbox against a fake clock, sessions, servers and local stats.
- **story**: component gallery, excluded from tests and clippy.

## Code style

- **Formatting:** use plain rustfmt with its defaults. There's no `rustfmt.toml`; don't add one to change the style. Run `cargo fmt --all` before every commit, because CI fails on unformatted code. Text files use LF line endings (`.gitattributes`).
- **Clippy** must pass with `-D warnings`. Workspace lints in the root `Cargo.toml` (`[workspace.lints.clippy]`) forbid `unwrap`/`expect`/`dbg!`/`todo!`/`unimplemented!` outside tests, and every crate opts in with `[lints] workspace = true`. Tests are exempt via `clippy.toml`. Fix lints rather than silencing them. Where an `allow` is truly needed, scope it to the item and add a comment saying why.
- **Errors:** use `anyhow::Result` and add `.with_context(...)` where the cause would otherwise be unclear. Outside tests, return the error or handle it instead of unwrapping. Use `let _ =` only for results that are truly fire-and-forget, such as a send on a channel whose receiver may already be gone.
- **Comments:** every module starts with a `//!` line saying what it holds. Write `///` docs on public items and on fields whose meaning isn't obvious (e.g. "0 for a snippet not saved yet", "`None` shows all packages"). Comments explain *why* or a non-obvious invariant, in plain full sentences. Don't narrate what the code does.
- **Secrets:** hold passwords, passphrases, and key material in `zeroize::Zeroizing`, and never log them.
- **Imports:** use `std` first, then external crates, then `crate::`. Import traits anonymously (`ButtonVariants as _`). `gpui_kit::*` is the normal glob for UI code.
- **GPUI views:** a view struct holds `Entity<...>` children, a `focus_handle`, and `_subscriptions: Vec<Subscription>` to keep subscriptions alive. Communicate upward with an `XxxEvent` enum through `EventEmitter`. Split `render` into `render_*` helpers. Reuse layout helpers from `hexa_theme::ui` (`page_body`, `section`, `card`, `empty_state`, `toolbar`, …) and theme colors via `cx.theme()` instead of hard-coded styles.
- **Strings:** every user-visible string is bilingual through `hexa_i18n::t` / `tf!` (see above).
- **Tests:** put unit tests in a `#[cfg(test)] mod tests` at the bottom of the file. Put end-to-end tests that need SSH in `crates/<crate>/tests/`, running against `hexa_session::test_server` on `127.0.0.1:0`. Store tests use `Store::open_in_memory()`.
- **Commits:** follow [Conventional Commits](https://www.conventionalcommits.org): `<type>(<scope>): <subject>`.
  - Types:
    - `feat`: new feature
    - `fix`: bug fix
    - `perf`: performance
    - `refactor`: no behavior change
    - `style`: formatting only
    - `test`: tests
    - `docs`: documentation
    - `build`: Cargo or dependencies
    - `ci`: workflows
    - `chore`: anything else, such as a version bump
  - Scope is the crate directory name (`app`, `terminal`, `store`, …), or `release`/`deps` where that fits. Leave it out when the change spans many crates.
  - Subject: imperative, lowercase, no trailing period, under ~72 characters.
  - Add a body explaining *why* when it isn't obvious from the subject.
  - Breaking changes (data format, schema, settings, removed release assets) get `!` after the type/scope and a `BREAKING CHANGE:` footer.
  - Examples: `feat(terminal): support Cmd+V paste`, `fix(app): route CloseTab through global handlers`, `chore(release): bump version to 0.4.0`, `ci(release)!: drop x86 and tar.gz assets`.

## Workflow

- Work on `dev`; PRs go into `dev`. `main` only holds releases and changes via a hand-merged PR `dev` → `main`. CI (rustfmt check, clippy and tests on Windows/macOS/Linux) runs on every PR into `dev` or `main`. The merge into `main` triggers the Release workflow.
- Large mechanical changes (such as a reformat) go in their own commit, listed in `.git-blame-ignore-revs`.
- PR titles into `dev` follow the same Conventional Commits format. GitHub's generated list of pull requests in the release notes is built from them.
- A change people using Hexa will notice gets a line under `## Unreleased` in `CHANGELOG.md` (add the heading if it's missing), in plain words.
- Releasing: bump `version` in `[workspace.package]` of the root `Cargo.toml` and rename `## Unreleased` in `CHANGELOG.md` to `## <version> (<date>)`; the release tag is `v<version>` and is skipped if it already exists. Packaging files live in `packaging/`.
