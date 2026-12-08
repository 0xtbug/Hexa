# Getting started

## Requirements

- Windows 10 or 11, macOS 11 or later, or Linux (X11 or Wayland).
- Rust as pinned in `rust-toolchain.toml` (rustup installs it automatically).
- macOS: the Xcode command line tools (`xcode-select --install`).
- Linux (Debian/Ubuntu package names):

  ```sh
  sudo apt install pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libx11-xcb-dev libxcb1-dev libvulkan-dev libfontconfig1-dev libfreetype-dev libdbus-1-dev
  ```

  The vault key is kept in the Secret Service, so a keyring such as GNOME Keyring or KWallet must be running.

## Build and run

```sh
cargo run -p hexa
```

On Windows, `env.ps1` can point the toolchain, cargo cache, and temp folder at `.cache/` inside this project (useful when the system drive is full). Load it in each new terminal with `. .\env.ps1`.

Release build:

```sh
cargo build -p hexa --release
```

The result is `target/release/hexa` (`hexa.exe` on Windows).

Component and color gallery:

```sh
cargo run -p hexa-story
```

## Data

Hexa keeps everything in one SQLite file, `hexa.db`, in its data folder:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\Hexa` |
| macOS | `~/Library/Application Support/Hexa` |
| Linux | `$XDG_DATA_HOME/Hexa` (usually `~/.local/share/Hexa`) |

### Portable mode

The Windows `-portable.exe` keeps its data in a `data` folder next to it, so it can run from a USB drive. Any build does the same when a `data` folder exists beside the program, or when its file name contains `portable`.

The vault key is still sealed to the user account (see [Security](security.md)), so on another computer or account the vault won't open. Use a backup to move it.

### Trying things safely

To try things without touching your data, use another folder:

```sh
HEXA_DATA_DIR=.cache/test-data cargo run -p hexa
```

In PowerShell: `$env:HEXA_DATA_DIR = "$PWD\.cache\test-data"; cargo run -p hexa`.

If data from the old version exists (a `Lintas` data folder), Hexa copies it on first start. The old folder is left unchanged.

## Test SSH server

A small server for trying connections, SFTP, and port forwarding. The password is `hexa`, and any public key is accepted.

```sh
cargo run -p hexa-session --features test-server --example test_server -- 2222 .cache/test-host-key .cache/test-data/sftp-root
```

Delete the host key file to trigger the "host key changed" warning.

## Tests and lint

```sh
cargo test --workspace --exclude hexa-story
cargo clippy --workspace --all-targets --exclude hexa-story -- -D warnings
```

Builds are limited to 2 jobs in `.cargo/config.toml` so they don't run out of memory on machines with a small page file.
