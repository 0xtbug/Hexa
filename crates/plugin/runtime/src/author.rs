//! Author keys: a plugin package signed by its author (`plugin.sig`), so
//! Hexa can tell an update comes from whoever made the installed version,
//! for plugins outside the catalog.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::catalog::{public_key, sha256_hex, sign_bytes, verify_bytes};

/// The signature inside a package; it isn't covered by itself.
pub const SIGNATURE_FILE: &str = "plugin.sig";

/// `plugin.sig` as written.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SigFile {
    /// The author's public key, base64.
    key: String,
    /// Ed25519 over [`message`], base64.
    signature: String,
}

/// What an author signs: the plugin, its version, and every file but the
/// signature, each by its SHA-256.
fn message(id: &str, version: &str, files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut text = format!("hexa-plugin-author-v1\n{id}\n{version}\n");
    for (name, bytes) in files {
        if name != SIGNATURE_FILE {
            text.push_str(&format!("{}  {name}\n", sha256_hex(bytes)));
        }
    }
    text
}

/// The text of `plugin.sig` for a package of `files`, signed with
/// `secret` (a key from `cargo hexa keygen`).
pub fn sign_package(
    id: &str,
    version: &str,
    files: &BTreeMap<String, Vec<u8>>,
    secret: &str,
) -> Result<String> {
    let sig = SigFile {
        key: public_key(secret)?,
        signature: sign_bytes(message(id, version, files).as_bytes(), secret)?,
    };
    Ok(toml::to_string(&sig)?)
}

/// The author's key (base64) when the package carries a signature that
/// covers exactly its files, id and version; `None` when unsigned; an
/// error when the signature is there but doesn't hold.
pub fn verify_package(
    id: &str,
    version: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<Option<String>> {
    let Some(raw) = files.get(SIGNATURE_FILE) else {
        return Ok(None);
    };
    let sig: SigFile = std::str::from_utf8(raw)
        .ok()
        .and_then(|text| toml::from_str(text).ok())
        .context("the package's signature file can't be read")?;
    verify_bytes(
        message(id, version, files).as_bytes(),
        &sig.signature,
        &sig.key,
    )
    .context("the package's signature doesn't match its files")?;
    Ok(Some(sig.key))
}

/// Every file under `dir`, by its path with forward slashes.
pub fn folder_files(dir: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    fn walk(dir: &Path, prefix: &str, files: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
        for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let name = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                walk(&path, &name, files)?;
            } else {
                files.insert(name, std::fs::read(&path)?);
            }
        }
        Ok(())
    }
    let mut files = BTreeMap::new();
    walk(dir, "", &mut files)?;
    Ok(files)
}

/// A short form of a key to show and compare: the start of its SHA-256,
/// as four groups of four hex digits.
pub fn key_fingerprint(key: &str) -> String {
    let hex = sha256_hex(key.trim().as_bytes()).to_ascii_uppercase();
    [&hex[0..4], &hex[4..8], &hex[8..12], &hex[12..16]].join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
    const OTHER: &str = "ICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICA=";

    fn files() -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([
            ("plugin.toml".to_string(), b"id = \"dev.x\"".to_vec()),
            ("plugin.wasm".to_string(), vec![0, 97, 115, 109]),
            ("assets/logo.png".to_string(), vec![1, 2, 3]),
        ])
    }

    fn signed(secret: &str) -> BTreeMap<String, Vec<u8>> {
        let mut files = files();
        let sig = sign_package("dev.x", "1.0.0", &files, secret).unwrap();
        files.insert(SIGNATURE_FILE.into(), sig.into_bytes());
        files
    }

    #[test]
    fn a_signed_package_names_its_key() {
        let key = verify_package("dev.x", "1.0.0", &signed(SECRET)).unwrap();
        assert_eq!(key, Some(public_key(SECRET).unwrap()));
        assert_ne!(key, Some(public_key(OTHER).unwrap()));
    }

    #[test]
    fn an_unsigned_package_has_no_key() {
        assert_eq!(verify_package("dev.x", "1.0.0", &files()).unwrap(), None);
    }

    #[test]
    fn any_change_breaks_the_signature() {
        let mut changed = signed(SECRET);
        changed.insert("plugin.wasm".into(), vec![0, 97, 115, 110]);
        let mut added = signed(SECRET);
        added.insert("assets/extra.json".into(), b"{}".to_vec());
        let mut removed = signed(SECRET);
        removed.remove("assets/logo.png");
        for (name, files, id, version) in [
            ("changed", changed, "dev.x", "1.0.0"),
            ("added", added, "dev.x", "1.0.0"),
            ("removed", removed, "dev.x", "1.0.0"),
            ("other id", signed(SECRET), "dev.y", "1.0.0"),
            ("other version", signed(SECRET), "dev.x", "1.0.1"),
        ] {
            let err = verify_package(id, version, &files).unwrap_err();
            assert!(format!("{err:#}").contains("signature"), "{name}: {err:#}");
        }
        let mut junk = files();
        junk.insert(SIGNATURE_FILE.into(), b"nonsense".to_vec());
        assert!(verify_package("dev.x", "1.0.0", &junk).is_err());
    }

    #[test]
    fn reads_a_folder_with_forward_slashes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets/icons")).unwrap();
        std::fs::write(dir.path().join("plugin.toml"), b"t").unwrap();
        std::fs::write(dir.path().join("assets/icons/a.png"), b"a").unwrap();
        let files = folder_files(dir.path()).unwrap();
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(names, ["assets/icons/a.png", "plugin.toml"]);
    }

    #[test]
    fn fingerprints_are_short_and_stable() {
        let key = public_key(SECRET).unwrap();
        let fp = key_fingerprint(&key);
        assert_eq!(fp, key_fingerprint(&key));
        assert_eq!(fp.len(), 19, "{fp}");
        assert_eq!(fp.split(' ').count(), 4, "{fp}");
        assert_ne!(fp, key_fingerprint(&public_key(OTHER).unwrap()));
    }
}
