//! The Hexa-plugins catalog: its signed `index.json`, checked against the
//! key compiled into Hexa, and the version order that decides updates.

use anyhow::{Context as _, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::PAGE_MAX;
use crate::manifest::valid_id;

/// Where Hexa reads the catalog's index; the signature is at the same URL
/// with `.sig` added.
pub const CATALOG_URL: &str =
    "https://github.com/0xtbug/Hexa-plugins/releases/download/catalog/index.json";

/// The public half of the catalog's signing key (base64), whose secret
/// half is the `HEXA_CATALOG_KEY` secret of the Hexa-plugins repository.
pub const CATALOG_KEY: &str = "rLNXUyUmXRFCNGMnqdmU619rcpzMOq3wbiU8ZJUh39k=";

/// The largest index Hexa reads.
pub const INDEX_MAX: usize = 1024 * 1024;
/// The most entries an index may list.
pub const INDEX_ENTRIES_MAX: usize = 1000;
/// The largest package Hexa downloads.
pub const PACKAGE_MAX: usize = 32 * 1024 * 1024;

/// SHA-256 of the bytes, as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The catalog's list of plugins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub format: u32,
    pub plugins: Vec<CatalogEntry>,
}

/// One plugin's newest release in the catalog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The plugin API it was built for, as `api` in its manifest.
    pub api: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// Where the `.hexa-plugin` file is downloaded from.
    pub url: String,
    /// SHA-256 of the `.hexa-plugin` file.
    pub sha256: String,
    /// SHA-256 of its `plugin.wasm`, which is what Hexa keeps.
    pub wasm_sha256: String,
    /// The file's size in bytes.
    pub size: u64,
    /// A [`crate::Category`] by name; empty or unknown counts as other.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    /// A Lucide icon name, or empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub homepage: String,
    /// The permissions it asks for, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    /// The hosts it may reach, as `network` in its manifest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network: Vec<String>,
    /// The programs it may run, as `programs` in its manifest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<String>,
    /// Its README, changelog and screenshots, when it has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<CatalogPage>,
}

/// Where a plugin's `.hexa-page` file is, and what it must match.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CatalogPage {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

impl Index {
    /// The entry for plugin `id`.
    pub fn entry(&self, id: &str) -> Option<&CatalogEntry> {
        self.plugins.iter().find(|e| e.id == id)
    }

    /// Adds `entry`, or replaces the one with its id; kept sorted by id.
    pub fn upsert(&mut self, entry: CatalogEntry) {
        self.plugins.retain(|e| e.id != entry.id);
        self.plugins.push(entry);
        self.plugins.sort_by(|a, b| a.id.cmp(&b.id));
    }

    /// Whether a plugin with this id, version and `plugin.wasm` hash is the
    /// one the catalog lists.
    pub fn vouches_for(&self, id: &str, version: &str, wasm_sha256: &str) -> bool {
        self.entry(id)
            .is_some_and(|e| e.version == version && e.wasm_sha256 == wasm_sha256)
    }

    /// The index as written to `index.json`.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        let mut json = serde_json::to_vec_pretty(self)?;
        json.push(b'\n');
        Ok(json)
    }

    fn check(&self) -> Result<()> {
        anyhow::ensure!(self.format == 1, "unknown catalog format {}", self.format);
        anyhow::ensure!(
            self.plugins.len() <= INDEX_ENTRIES_MAX,
            "the catalog lists over {INDEX_ENTRIES_MAX} plugins"
        );
        for e in &self.plugins {
            anyhow::ensure!(valid_id(&e.id), "the catalog lists a bad id {:?}", e.id);
            anyhow::ensure!(
                e.url.starts_with("https://"),
                "{}: the download isn't https",
                e.id
            );
            anyhow::ensure!(
                is_hash(&e.sha256) && is_hash(&e.wasm_sha256),
                "{}: a hash isn't SHA-256 hex",
                e.id
            );
            anyhow::ensure!(
                e.size as usize <= PACKAGE_MAX,
                "{}: the package is over 32 MB",
                e.id
            );
            if let Some(page) = &e.page {
                anyhow::ensure!(
                    page.url.starts_with("https://")
                        && is_hash(&page.sha256)
                        && page.size as usize <= PAGE_MAX,
                    "{}: its page isn't https, has a bad hash, or is over 8 MB",
                    e.id
                );
            }
        }
        Ok(())
    }
}

fn is_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Checks `sig` (base64) over the exact bytes of `json` with `key`
/// (base64), then reads the index. Nothing is parsed before the signature
/// holds.
pub fn verify_index(json: &[u8], sig: &str, key: &str) -> Result<Index> {
    anyhow::ensure!(json.len() <= INDEX_MAX, "the catalog index is over 1 MB");
    let key: [u8; 32] = decode(key)
        .context("reading the catalog key")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("the catalog key isn't 32 bytes"))?;
    let key = VerifyingKey::from_bytes(&key).context("reading the catalog key")?;
    let sig: [u8; 64] = decode(sig.trim())
        .context("reading the catalog signature")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("the catalog signature isn't 64 bytes"))?;
    key.verify_strict(json, &Signature::from_bytes(&sig))
        .map_err(|_| anyhow::anyhow!("the catalog's signature doesn't match"))?;
    let index: Index = serde_json::from_slice(json).context("reading the catalog index")?;
    index.check()?;
    Ok(index)
}

/// Signs `json` with `secret` (the base64 32-byte seed); the base64
/// signature for `index.json.sig`.
pub fn sign_index(json: &[u8], secret: &str) -> Result<String> {
    let key = signing_key(secret)?;
    Ok(BASE64.encode(key.sign(json).to_bytes()))
}

/// Signs `message` with `secret` (a base64 32-byte seed); base64.
pub(crate) fn sign_bytes(message: &[u8], secret: &str) -> Result<String> {
    Ok(BASE64.encode(signing_key(secret)?.sign(message).to_bytes()))
}

/// Checks the base64 `sig` over `message` with the base64 `key`.
pub(crate) fn verify_bytes(message: &[u8], sig: &str, key: &str) -> Result<()> {
    let key: [u8; 32] = decode(key.trim())?
        .try_into()
        .map_err(|_| anyhow::anyhow!("the key isn't 32 bytes"))?;
    let key = VerifyingKey::from_bytes(&key)?;
    let sig: [u8; 64] = decode(sig.trim())?
        .try_into()
        .map_err(|_| anyhow::anyhow!("the signature isn't 64 bytes"))?;
    key.verify_strict(message, &Signature::from_bytes(&sig))
        .map_err(|_| anyhow::anyhow!("the signature doesn't match"))
}

/// The public key (base64) for `secret`.
pub fn public_key(secret: &str) -> Result<String> {
    Ok(BASE64.encode(signing_key(secret)?.verifying_key().to_bytes()))
}

fn signing_key(secret: &str) -> Result<SigningKey> {
    let seed = zeroize::Zeroizing::new(decode(secret.trim()).context("reading the secret key")?);
    let seed: &[u8; 32] = seed
        .as_slice()
        .try_into()
        .map_err(|_| anyhow::anyhow!("the secret key isn't 32 bytes"))?;
    Ok(SigningKey::from_bytes(seed))
}

fn decode(text: &str) -> Result<Vec<u8>> {
    Ok(BASE64.decode(text)?)
}

/// Whether version `a` is newer than `b`. Versions are dot-separated
/// numbers ("1.10.0" > "1.9.2"); anything after a `-` sorts before the
/// plain version, and a part that isn't a number counts as 0.
pub fn newer(a: &str, b: &str) -> bool {
    version_key(a) > version_key(b)
}

fn version_key(v: &str) -> (Vec<u64>, bool) {
    let (core, pre) = match v.split_once('-') {
        Some((core, _)) => (core, true),
        None => (v, false),
    };
    let mut parts: Vec<u64> = core.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    while parts.last() == Some(&0) {
        parts.pop();
    }
    (parts, !pre)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

    fn entry(id: &str, version: &str) -> CatalogEntry {
        CatalogEntry {
            id: id.into(),
            name: "Thing".into(),
            version: version.into(),
            api: "0.9".into(),
            url: format!("https://example.com/{id}.hexa-plugin"),
            sha256: "a".repeat(64),
            wasm_sha256: "b".repeat(64),
            size: 10,
            ..CatalogEntry::default()
        }
    }

    fn signed(index: &Index) -> (Vec<u8>, String) {
        let json = index.to_json().unwrap();
        let sig = sign_index(&json, SECRET).unwrap();
        (json, sig)
    }

    #[test]
    fn signed_index_round_trips() {
        let mut index = Index {
            format: 1,
            plugins: Vec::new(),
        };
        index.upsert(entry("dev.hexa.b", "1.0.0"));
        index.upsert(entry("dev.hexa.a", "1.0.0"));
        index.upsert(entry("dev.hexa.b", "1.1.0"));
        let (json, sig) = signed(&index);
        let key = public_key(SECRET).unwrap();
        let read = verify_index(&json, &sig, &key).unwrap();
        assert_eq!(read, index);
        let ids: Vec<&str> = read.plugins.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["dev.hexa.a", "dev.hexa.b"]);
        assert_eq!(read.entry("dev.hexa.b").unwrap().version, "1.1.0");
    }

    #[test]
    fn any_change_breaks_the_signature() {
        let index = Index {
            format: 1,
            plugins: vec![entry("dev.hexa.a", "1.0.0")],
        };
        let (json, sig) = signed(&index);
        let key = public_key(SECRET).unwrap();
        let mut tampered = json.clone();
        let at = tampered.iter().position(|b| *b == b'1').unwrap();
        tampered[at] = b'9';
        let err = verify_index(&tampered, &sig, &key).unwrap_err();
        assert!(err.to_string().contains("doesn't match"), "{err:#}");
        let other = public_key("ICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICA=").unwrap();
        assert!(verify_index(&json, &sig, &other).is_err());
        assert!(verify_index(&json, "not base64!", &key).is_err());
    }

    #[test]
    fn signed_but_bad_entries_are_refused() {
        let key = public_key(SECRET).unwrap();
        let mut plain = entry("dev.hexa.a", "1.0.0");
        plain.url = "http://example.com/a".into();
        let mut short = entry("dev.hexa.b", "1.0.0");
        short.sha256 = "abc".into();
        let mut huge = entry("dev.hexa.c", "1.0.0");
        huge.size = 64 * 1024 * 1024;
        for (bad, why) in [
            (plain, "isn't https"),
            (short, "SHA-256"),
            (huge, "32 MB"),
            (entry("Bad Id", "1.0.0"), "bad id"),
        ] {
            let (json, sig) = signed(&Index {
                format: 1,
                plugins: vec![bad],
            });
            let err = verify_index(&json, &sig, &key).unwrap_err();
            assert!(err.to_string().contains(why), "{err:#}");
        }
        let (json, sig) = signed(&Index {
            format: 2,
            plugins: Vec::new(),
        });
        assert!(verify_index(&json, &sig, &key).is_err());
    }

    #[test]
    fn vouches_only_for_the_listed_build() {
        let index = Index {
            format: 1,
            plugins: vec![entry("dev.hexa.a", "1.0.0")],
        };
        assert!(index.vouches_for("dev.hexa.a", "1.0.0", &"b".repeat(64)));
        assert!(!index.vouches_for("dev.hexa.a", "1.0.0", &"c".repeat(64)));
        assert!(!index.vouches_for("dev.hexa.a", "0.9.0", &"b".repeat(64)));
        assert!(!index.vouches_for("dev.hexa.z", "1.0.0", &"b".repeat(64)));
    }

    #[test]
    fn versions_order_by_number() {
        assert!(newer("1.10.0", "1.9.2"));
        assert!(newer("2.0.0", "1.99.99"));
        assert!(newer("1.0.0", "1.0.0-beta"));
        assert!(!newer("1.0", "1.0.0"));
        assert!(!newer("1.2.0", "1.2.0"));
        assert!(!newer("1.2.0", "1.3.0"));
    }

    #[test]
    fn hashes_are_lowercase_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn the_built_in_key_is_a_real_key() {
        let bytes: [u8; 32] = decode(CATALOG_KEY).unwrap().try_into().unwrap();
        assert!(VerifyingKey::from_bytes(&bytes).is_ok());
    }
}
