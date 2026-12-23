# My Plugin

A [Hexa](https://github.com/0xtbug/Hexa) plugin.

## Work on it

You need Rust, the WebAssembly target and `cargo hexa`:

```sh
rustup target add wasm32-wasip2
cargo install --git https://github.com/0xtbug/Hexa --branch dev cargo-hexa
```

| Command | What it does |
|---|---|
| `cargo hexa check` | Lists every problem in `plugin.toml`. |
| `cargo hexa build` | Builds `target/hexa/plugin.wasm`. |
| `cargo test` | Runs the unit tests in `src/logic.rs` and the plugin tests in `tests/`, which load the built plugin in a fake Hexa. Build first. |
| `cargo hexa dev` | Rebuilds on every save. In Hexa, open **Plugins → Load from folder (development)** and pick this folder: Hexa reloads the plugin after each build. **Inspect** shows its log and calls. |
| `cargo hexa pack` | Writes `<id>-<version>.hexa-plugin`, the file people install. |

## Layout

- `plugin.toml`: the id, name, version, plugin API and permissions.
- `src/lib.rs`: wires Hexa's events to your logic.
- `src/logic.rs`: the logic, as plain functions.
- `tests/plugin.rs`: tests against the built plugin with `hexa-plugin-test`.
- `.github/workflows/ci.yml`: checks, builds and tests every push; a `v*` tag publishes the `.hexa-plugin` file as a release.

Hexa's [plugin guide](https://github.com/0xtbug/Hexa/blob/dev/docs/plugins.md) has a first plugin step by step, every call with sample code, testing and publishing. The [examples](https://github.com/0xtbug/Hexa-plugins/tree/main/examples) each show one topic.
