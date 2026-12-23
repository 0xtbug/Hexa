# Publishing

## Pack it

1. Raise `version` in `plugin.toml` and `Cargo.toml`.
2. Run `cargo hexa check && cargo hexa build && cargo test`.
3. Run `cargo hexa pack`. It writes `<id>-<version>.hexa-plugin`, a zip of
   `plugin.toml`, `plugin.wasm` and `assets/`, and
   `<id>-<version>.hexa-page`, its [catalog page](#its-page-in-the-catalog).

People install the file with **Plugins → Install from file…**. One file works
on Windows, macOS and Linux.

A plugin made with `cargo hexa new` has a CI workflow that tests every push,
and on a tag such as `v1.0.0` attaches the file to a GitHub release.

## Put it in the catalog

The catalog on Hexa's Plugins page lists the plugins in
[Hexa-plugins](https://github.com/0xtbug/Hexa-plugins), with **Install** and
**Update**. To add yours, open a pull request there; its
[CONTRIBUTING.md](https://github.com/0xtbug/Hexa-plugins/blob/main/CONTRIBUTING.md)
says what a plugin needs. A maintainer reads the code, and the released file
is built from it there, so what people install is what was read.

### Its page in the catalog

People can read about a plugin before they install it. The page comes from
files next to `plugin.toml`, all optional:

| File | Shown as |
|---|---|
| `README.md` | About. Up to 128 KB. |
| `CHANGELOG.md` | What's new. Up to 128 KB; newest version first. |
| `screenshots/*.png`, `*.jpg` | Pictures, in name order. Up to 6, named with letters, digits, `-` and `_`. |

Together they may be 8 MB. Pictures linked from the README don't load, so put
them in `screenshots/`. The name, description, `category`, `icon` and
permissions come from [`plugin.toml`](manifest.md).

## Publish it yourself

Outside the catalog, sign your releases:

```sh
cargo hexa keygen author.key           # once
cargo hexa pack --key author.key
```

Hexa shows the key's fingerprint when someone first installs the plugin, and
from then on takes only updates signed with the same key. Keep `author.key`
secret and backed up. If you lose it, your users have to remove the plugin
and install it again. In CI, put the file's contents in the
`HEXA_AUTHOR_KEY` secret instead of using `--key`.

## Updates

- An update keeps the plugin's storage and files, so read data written by
  older versions.
- A plugin from the catalog updates on its own when Hexa next starts, unless
  the user turned that off. If the new version wants more permissions,
  `network` hosts or `programs`, it waits until the user approves it.
- Hexa asks the user again only for permissions the old version didn't have.
- Hexa runs one version of the plugin API. When it moves to a new one, change
  `api`, update the SDK, rebuild and release. Until then the plugin is
  refused with a message, and the catalog shows "Needs another version of
  Hexa".

## How the catalog is checked

Each catalog release adds its package to `index.json` on the Hexa-plugins `catalog` release: the plugin's id, name, version, API, download URL, the package's size and SHA-256, and its `plugin.wasm`'s SHA-256. The release workflow signs the whole file with the catalog's Ed25519 key (`index.json.sig`), and Hexa holds the public key. Hexa checks the signature before reading the index, refuses a download whose size or hash differs from it, and keeps the last good index in `catalog/` in its data folder, checked again on every start. A plugin whose id, version and `plugin.wasm` match the index shows **Verified**; the install dialog says so, or warns that a file isn't from the catalog. Downloads use the system `curl`, `https` only, at most 32 MB. An older version never replaces a newer one in the index.

The page fetches the index when it opens, at most once an hour; **Check for
updates** fetches it now.
