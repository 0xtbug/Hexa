//! Vault cryptography: Argon2id turns the master password into a key,
//! XChaCha20-Poly1305 seals each secret under it with a random nonce.

use anyhow::{Result, anyhow};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::Aead as _;
use chacha20poly1305::{KeyInit as _, XChaCha20Poly1305, XNonce};
use rand::RngExt as _;
use zeroize::Zeroizing;

pub(crate) const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
pub(crate) type VaultKey = Zeroizing<[u8; 32]>;

/// The plaintext sealed into `VaultMeta::check`; opening it proves the password.
pub(crate) const CHECK_PLAINTEXT: &[u8] = b"hexa-vault-v1";

/// What vaults made before the rename to Hexa sealed; still accepted.
const LEGACY_CHECK: &[u8] = b"lintas-vault-v1";

/// Whether an opened check value proves the key.
pub(crate) fn is_check(plain: &[u8]) -> bool {
    plain == CHECK_PLAINTEXT || plain == LEGACY_CHECK
}

pub(crate) fn random_key() -> VaultKey {
    Zeroizing::new(rand::rng().random())
}

pub(crate) fn random_salt() -> [u8; SALT_LEN] {
    rand::rng().random()
}

/// Argon2id with 64 MiB, 3 passes, 1 lane: OWASP's recommended floor.
pub(crate) fn derive_key(password: &str, salt: &[u8]) -> Result<VaultKey> {
    let params = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| anyhow!("{e}"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|e| anyhow!("key derivation failed: {e}"))?;
    Ok(key)
}

/// `nonce || ciphertext+tag`.
pub(crate) fn seal(key: &VaultKey, plaintext: &[u8]) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_ref()).expect("32-byte key");
    let nonce_bytes: [u8; NONCE_LEN] = rand::rng().random();
    let nonce = XNonce::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(&nonce, plaintext)
        .map_err(|_| anyhow!("encryption failed"))?;
    let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Fails when the key is wrong or the bytes were changed.
pub(crate) fn open(key: &VaultKey, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if sealed.len() < NONCE_LEN {
        return Err(anyhow!("sealed value is truncated"));
    }
    let (nonce, ciphertext) = sealed.split_at(NONCE_LEN);
    let nonce = XNonce::try_from(nonce).map_err(|_| anyhow!("bad nonce"))?;
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_ref()).expect("32-byte key");
    cipher
        .decrypt(&nonce, ciphertext)
        .map(Zeroizing::new)
        .map_err(|_| anyhow!("decryption failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_then_open_round_trips() {
        let key = derive_key("correct horse", &[7; SALT_LEN]).unwrap();
        let sealed = seal(&key, b"hunter2").unwrap();
        assert_ne!(&sealed[NONCE_LEN..], b"hunter2");
        assert_eq!(open(&key, &sealed).unwrap().as_slice(), b"hunter2");
    }

    #[test]
    fn wrong_password_cannot_open() {
        let salt = [1; SALT_LEN];
        let sealed = seal(&derive_key("right", &salt).unwrap(), b"secret").unwrap();
        assert!(open(&derive_key("wrong", &salt).unwrap(), &sealed).is_err());
    }

    #[test]
    fn tampering_is_detected() {
        let key = derive_key("pw", &[2; SALT_LEN]).unwrap();
        let mut sealed = seal(&key, b"secret").unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(open(&key, &sealed).is_err());
    }

    #[test]
    fn each_seal_uses_a_fresh_nonce() {
        let key = derive_key("pw", &[3; SALT_LEN]).unwrap();
        assert_ne!(seal(&key, b"x").unwrap(), seal(&key, b"x").unwrap());
    }
}
