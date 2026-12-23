<div align="center">

<img src="packaging/hexa.png" alt="Hexa logo" width="128" height="128">
    
# Hexa

**A fast, native SSH client for Windows, macOS, and Linux.**

Hosts, terminals, SFTP, port forwarding, and an encrypted vault in one app, written in Rust.

[![CI](https://github.com/0xtbug/Hexa/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/0xtbug/Hexa/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/0xtbug/Hexa?label=release&color=2b80e3)](https://github.com/0xtbug/Hexa/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-2b80e3)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-555)
![Rust](https://img.shields.io/badge/rust-1.100-dea584?logo=rust&logoColor=white)

[Download](#download) · [Features](docs/features.md) · [Themes](#themes) · [Development](#development) · [Contributing](#contributing)

</div>

<img src="packaging/hexa.gif">
    
---

## Features

| | |
|---|---|
| **Hosts** | Nested groups, tags, jump hosts, proxies, and OS logos detected on first connect. Import from `~/.ssh/config`, PuTTY, or CSV. |
| **Terminal** | SSH, Telnet, serial, and local shells. Tabs, split panes, broadcast input, and JSON color themes. |
| **SFTP** | Two panes, drag and drop, and a transfer queue with pause and resume. |
| **Port forwarding** | Local, Remote, and Dynamic (SOCKS5) rules that can start with the host. |
| **Snippets** | Saved commands with `{{variables}}`, sent to one session or many. |
| **Vault** | Passwords and keys sealed with XChaCha20-Poly1305. Host details are encrypted too. |
| **Plugins** | WebAssembly plugins add palette commands, status bar items, side panels, tabs, menu items, window decorations, a new look for the whole app, other kinds of terminals (such as a shell in a container), terminal automation (such as filling sudo prompts or asking before `rm -rf`) and imported host groups (such as a Proxmox cluster's guests), color themes and a see-through window, web requests to the services they name, programs on your PC you approve, and files you pick, each sandboxed and limited to the permissions you allow. Find them in [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins), or [make one](docs/plugins.md) with `cargo hexa`. |
| **Speed** | Native GPU rendering through GPUI, a `Ctrl+K` / `⌘K` command palette, and shortcuts you can change. |

## Themes

Pick light, dark, or system in **Settings → Appearance**, where **Window background** also makes the window see-through, blurred or Mica. Terminal colors are set per session from the side panel's palette tab, and **Add theme** opens the folder where your own `.json` themes go:

```json
{
  "schemes": [
    {
      "name": "My Theme",
      "background": "#1e1e2e",
      "foreground": "#cdd6f4",
      "ansi": ["#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#bac2de",
               "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#a6adc8"]
    }
  ]
}
```

Restart Hexa and the theme appears in the list. The full guide is in [Features → Themes](docs/features.md#themes).

## Download

Get the latest build from [Releases](https://github.com/0xtbug/Hexa/releases/latest).

| System | Architecture | Installer | Portable |
|---|---|---|---|
| Windows | x64, arm64 | `-setup.exe` | `-portable.exe` (x64) |
| macOS | Apple Silicon and Intel (universal) | `.dmg` | |
| Linux | x64, arm64 | `.deb` | `.AppImage` |

The macOS app isn't notarized yet: on first launch, right-click **Hexa.app** and choose **Open**.

## Tech stack

| Area | Built with |
|---|---|
| UI | [GPUI](https://www.gpui.rs) and [GPUI Kit](https://github.com/longbridge/gpui-kit) components, [Lucide](https://lucide.dev) icons |
| Terminal | [alacritty_terminal](https://github.com/alacritty/alacritty) |
| SSH and SFTP | [russh](https://github.com/Eugeny/russh), [russh-sftp](https://github.com/AspectUnk/russh-sftp), [tokio](https://tokio.rs) |
| Storage | SQLite through [rusqlite](https://github.com/rusqlite/rusqlite) |
| Crypto | XChaCha20-Poly1305, Argon2id, and the OS key store (DPAPI, Keychain, Secret Service) |

## Development

### 1. Install the tools

Rust is pinned in [`rust-toolchain.toml`](rust-toolchain.toml); [rustup](https://rustup.rs) installs the right version on the first build.

<details>
<summary><b>Windows</b></summary>

- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload.
- Optional: `. .\env.ps1` keeps the toolchain, cargo cache, and temp files inside `.cache/` in this folder, which helps when the system drive is full.

</details>

<details>
<summary><b>macOS</b></summary>

```sh
xcode-select --install
```

</details>

<details>
<summary><b>Linux</b> (Debian / Ubuntu)</summary>

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev libx11-xcb-dev libxcb1-dev libvulkan-dev \
  libfontconfig1-dev libfreetype-dev libdbus-1-dev
```

The vault key lives in the Secret Service, so run a keyring such as GNOME Keyring or KWallet.

</details>

### 2. Build and run

```sh
git clone git@github.com:0xtbug/Hexa.git
cd Hexa
git switch dev
cargo run -p hexa
```

| Task | Command |
|---|---|
| Release build | `cargo build -p hexa --release` |
| Tests | `cargo test --workspace --exclude hexa-story` |
| Format | `cargo fmt --all` |
| Lint | `cargo clippy --workspace --all-targets --exclude hexa-story -- -D warnings` |
| Component gallery | `cargo run -p hexa-story` |
| Test SSH server | see [Getting started](docs/getting-started.md#test-ssh-server) |

Set `HEXA_DATA_DIR` to a scratch folder to try things without touching your own hosts and vault.

### Documentation

- [Getting started](docs/getting-started.md): requirements, data folders, portable mode, and the test server.
- [Features](docs/features.md): everything Hexa does, terminal themes, and shortcuts.
- [Security](docs/security.md): what is encrypted and how.
- [Architecture](docs/architecture.md): how the crates fit together.
- [Changelog](CHANGELOG.md): what changed in each version.
- [Releases](docs/release.md): branches, CI, and packages.
- [Plugins](docs/plugins.md): what plugins can do and how to make one.

## Contributing

Contributions are welcome: bug reports, fixes, and features alike.

1. **Open an issue first** for anything bigger than a small fix, so we can agree on the approach.
2. **Fork and branch from `dev`**. `main` only holds released versions.
3. **Keep the checks green.** Run `cargo fmt --all`, the tests, and clippy (see above) before you push. CI runs them on Windows, macOS, and Linux for every pull request. Commit messages and PR titles follow [Conventional Commits](https://www.conventionalcommits.org) (`feat(terminal): ...`, `fix(app): ...`).
4. **Open a pull request into `dev`** that says what changed and why. Add screenshots for UI changes.

House rules:

- UI code uses GPUI Kit components and theme tokens: no hard-coded colors or pixel radii, `rems` for spacing, and Lucide icons.
- User-facing text goes through `hexa_i18n::t("English", "Indonesian")`, so both languages stay in step.
- Never log or print secrets: passwords, keys, and vault contents stay inside the vault.
