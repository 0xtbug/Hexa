//! Private key handling: parse what the user imports, generate new keys, and
//! keep one canonical unencrypted OpenSSH form inside the (encrypted) vault.

use anyhow::{Context as _, Result};
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, HashAlg, PrivateKey, decode_secret_key};
use zeroize::Zeroizing;

pub(crate) struct ParsedKey {
    pub openssh: Zeroizing<String>,
    pub public: String,
}

fn describe(key: &PrivateKey) -> Result<ParsedKey> {
    Ok(ParsedKey {
        openssh: key
            .to_openssh(LineEnding::LF)
            .context("encoding the private key")?,
        public: key
            .public_key()
            .to_openssh()
            .context("encoding the public key")?,
    })
}

/// Accepts OpenSSH, PEM (PKCS#1/#8) and PuTTY keys, encrypted or not.
pub(crate) fn import(text: &str, passphrase: Option<&str>) -> Result<ParsedKey> {
    let passphrase = passphrase.filter(|p| !p.is_empty());
    let key = decode_secret_key(text.trim(), passphrase).map_err(|e| {
        if passphrase.is_none() {
            anyhow::anyhow!(hexa_i18n::tf!(
                "The key could not be read. If it has a passphrase, enter it. ({e})",
                "Kunci tidak terbaca. Kalau kunci ini berpassphrase, isi passphrase-nya. ({e})"
            ))
        } else {
            anyhow::anyhow!(hexa_i18n::tf!(
                "Wrong key or passphrase. ({e})",
                "Kunci atau passphrase salah. ({e})"
            ))
        }
    })?;
    describe(&key)
}

pub(crate) fn generate_ed25519(comment: &str) -> Result<ParsedKey> {
    generate(KeyType::Ed25519, comment)
}

/// Key types the generator offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyType {
    Ed25519,
    Ecdsa,
    Rsa,
}

impl KeyType {
    pub const ALL: [KeyType; 3] = [KeyType::Ed25519, KeyType::Ecdsa, KeyType::Rsa];

    pub fn label(self) -> &'static str {
        match self {
            KeyType::Ed25519 => "ED25519",
            KeyType::Ecdsa => "ECDSA",
            KeyType::Rsa => "RSA",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            KeyType::Ed25519 => hexa_i18n::t(
                "Small and fast. Works with OpenSSH 6.5 and newer.",
                "Kecil dan cepat. Jalan di OpenSSH 6.5 ke atas.",
            ),
            KeyType::Ecdsa => hexa_i18n::t(
                "NIST P-256. For servers that do not accept ED25519.",
                "NIST P-256. Untuk server yang tidak menerima ED25519.",
            ),
            KeyType::Rsa => hexa_i18n::t(
                "4096-bit, for old servers. Takes a few seconds.",
                "4096-bit, untuk server lama. Butuh beberapa detik.",
            ),
        }
    }

    fn algorithm(self) -> Algorithm {
        match self {
            KeyType::Ed25519 => Algorithm::Ed25519,
            KeyType::Ecdsa => Algorithm::Ecdsa {
                curve: russh::keys::EcdsaCurve::NistP256,
            },
            KeyType::Rsa => Algorithm::Rsa {
                hash: Some(HashAlg::Sha512),
            },
        }
    }
}

pub(crate) fn generate(kind: KeyType, comment: &str) -> Result<ParsedKey> {
    let mut key = PrivateKey::random(&mut rand::rng(), kind.algorithm())
        .with_context(|| format!("generating an {} key", kind.label()))?;
    key.set_comment(comment);
    describe(&key)
}

/// `SHA256:...` for an OpenSSH public key line.
pub fn fingerprint(public_line: &str) -> Option<String> {
    russh::keys::ssh_key::PublicKey::from_openssh(public_line)
        .ok()
        .map(|k| k.fingerprint(HashAlg::Sha256).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_key_imports_back() {
        let generated = generate_ed25519("hexa-test").unwrap();
        assert!(generated.public.starts_with("ssh-ed25519 "));
        assert!(generated.public.ends_with("hexa-test"));
        let again = import(&generated.openssh, None).unwrap();
        assert_eq!(again.public, generated.public);
        assert!(
            fingerprint(&generated.public)
                .unwrap()
                .starts_with("SHA256:")
        );
    }

    #[test]
    fn every_key_type_generates_and_imports_back() {
        for (kind, prefix) in [
            (KeyType::Ecdsa, "ecdsa-sha2-nistp256 "),
            (KeyType::Rsa, "ssh-rsa "),
        ] {
            let generated = generate(kind, "hexa-test").unwrap();
            assert!(generated.public.starts_with(prefix), "{}", generated.public);
            let again = import(&generated.openssh, None).unwrap();
            assert_eq!(again.public, generated.public);
        }
    }

    #[test]
    fn garbage_is_rejected_with_a_readable_message() {
        let err = import("not a key", None).err().unwrap().to_string();
        assert!(err.contains("could not be read"));
    }
}
