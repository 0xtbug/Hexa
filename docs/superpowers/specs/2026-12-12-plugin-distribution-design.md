# Plugin distribution (phase 5)

## Intent

Installing a plugin today means downloading a `.hexa-plugin` from a GitHub
release and picking it with "Install from file…", and nothing tells the
user whether that file is the one the catalog built. Phase 5 puts the
Hexa-plugins catalog on the Plugins page, with install and update in one
click, and has Hexa check that what it installs is what the catalog's
release workflow built.

## Decided

- **The catalog signs** (user's pick of three: catalog key, author keys,
  both). One Ed25519 key, held as the `HEXA_CATALOG_KEY` secret of the
  Hexa-plugins repository; its public half is compiled into Hexa.
- **One signed index, not signed packages.** The release workflow keeps
  `index.json` and `index.json.sig` on a release tagged `catalog`. Each
  entry carries the package's SHA-256 and its `plugin.wasm`'s SHA-256, so
  the one signature covers every package, and the package format is
  unchanged. Rejected: a signature inside each package (a new format, and
  the index still needs signing for versions).
- **Verified** means the plugin's `plugin.wasm` hash and version match a
  signed index entry for its id. This holds for a package installed from
  the catalog and for the same file installed from disk, and shows as a
  badge on the Plugins page. Anything else is "not from the catalog", and
  its install dialog says Hexa can't check who made it.
- Hexa downloads with the system `curl`, as the updater and `http.fetch`
  do, following redirects (GitHub's downloads redirect) on `https` only;
  the hash check, not the transport, is what makes a package trusted.
- The index is fetched when the Plugins page opens (at most once an hour)
  and on "Check for updates", and cached in `<data>/catalog/` so the
  badge works offline. A cached index is checked again on every load.
- Entries for another plugin API show "Needs another version of Hexa"
  instead of Install.
- An update installs through the same dialog as an install, which only
  asks for permissions not approved before.

## Formats

`index.json`:

```json
{ "format": 1, "plugins": [ {
  "id": "dev.hexa.system-monitor", "name": "System Monitor",
  "version": "1.3.0", "api": "0.5", "description": "...", "author": "...",
  "url": "https://github.com/0xtbug/Hexa-plugins/releases/download/system-monitor-v1.3.0/dev.hexa.system-monitor-1.3.0.hexa-plugin",
  "sha256": "<package hex>", "wasm_sha256": "<plugin.wasm hex>", "size": 123456
} ] }
```

`index.json.sig`: the base64 Ed25519 signature of the exact bytes of
`index.json`. Hexa verifies with `verify_strict` before parsing.

Index checks on load: `format` 1, ids valid, URLs `https://`, hashes 64
lowercase hex, at most 1,000 entries, the file at most 1 MB. A package
download is capped at 32 MB and must match `sha256` and `size`.

## Tools

- `cargo hexa keygen <file>`: writes a new secret key (base64 seed) to
  `<file>`, refusing to overwrite, and prints the public key.
- `cargo hexa index <index.json> <package> <url>`: adds or replaces the
  package's entry, then signs the index with `HEXA_CATALOG_KEY` into
  `index.json.sig`.
- The release workflow runs both after `cargo hexa pack`, in a
  `concurrency: catalog` group so two releases can't race on the index.

## Left to the builder

Layout of the catalog section, wording, where the cached files live.
