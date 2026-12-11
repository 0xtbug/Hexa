# Hexa plugin template

1. Copy this folder and change `id`, `name` and `description` in `plugin.toml`, and `name` in `Cargo.toml`.
2. Install the target once: `rustup target add wasm32-wasip2`.
3. Build and pack: `../../scripts/pack-plugin.sh .` (PowerShell: `..\..\scripts\pack-plugin.ps1 .`). This writes `<id>-<version>.hexa-plugin`.
4. In Hexa, open **Plugins → Install from file…** and pick that file.

Logs from `host::log` and anything the plugin prints go to `plugin-<id>.log` in Hexa's `logs` folder (Plugins → Open log). The full guide is [docs/plugins.md](../../docs/plugins.md).
