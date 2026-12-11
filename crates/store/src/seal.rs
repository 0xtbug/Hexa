//! Text columns that name or locate a server (host labels, addresses,
//! usernames, groups, forwards, history, known hosts) are sealed with the
//! vault key, like Termius does, so the database file alone does not give
//! away the server list. A sealed value is `enc1:` and the hex of
//! `nonce || ciphertext+tag` (XChaCha20-Poly1305).

use chacha20poly1305::aead::Aead as _;
use chacha20poly1305::{KeyInit as _, XChaCha20Poly1305, XNonce};
use rand::RngExt as _;
use zeroize::Zeroizing;

const PREFIX: &str = "enc1:";
const NONCE_LEN: usize = 24;

/// What a sealed value reads as while the vault is closed.
pub const LOCKED: &str = "🔒";

pub(crate) type FieldKey = Zeroizing<[u8; 32]>;

#[cfg(test)]
fn is_sealed(text: &str) -> bool {
    text.starts_with(PREFIX)
}

/// Empty text stays empty; there is nothing in it to hide.
pub(crate) fn seal(key: &FieldKey, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let cipher = XChaCha20Poly1305::new((&**key).into());
    let nonce_bytes: [u8; NONCE_LEN] = rand::rng().random();
    #[expect(
        clippy::expect_used,
        reason = "XChaCha20-Poly1305 encryption only fails past 256 GiB"
    )]
    let ciphertext = cipher
        .encrypt(&XNonce::from(nonce_bytes), text.as_bytes())
        .expect("sealing a string cannot fail");
    let mut out = String::with_capacity(PREFIX.len() + 2 * (NONCE_LEN + ciphertext.len()));
    out.push_str(PREFIX);
    for b in nonce_bytes.iter().chain(&ciphertext) {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Plain text passes through, so rows from before sealing still read.
pub(crate) fn open(key: Option<&FieldKey>, text: String) -> String {
    let Some(hex) = text.strip_prefix(PREFIX) else {
        return text;
    };
    let Some(key) = key else {
        return LOCKED.to_string();
    };
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|b| u8::from_str_radix(b, 16).ok())
        })
        .collect();
    let Some(bytes) = bytes.filter(|b| b.len() > NONCE_LEN) else {
        return LOCKED.to_string();
    };
    let (nonce, ciphertext) = bytes.split_at(NONCE_LEN);
    let Ok(nonce) = XNonce::try_from(nonce) else {
        return LOCKED.to_string();
    };
    let cipher = XChaCha20Poly1305::new((&**key).into());
    cipher
        .decrypt(&nonce, ciphertext)
        .ok()
        .and_then(|plain| String::from_utf8(plain).ok())
        .unwrap_or_else(|| LOCKED.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_hides_the_text() {
        let key = Zeroizing::new([9u8; 32]);
        let sealed = seal(&key, "10.0.0.5");
        assert!(is_sealed(&sealed));
        assert!(!sealed.contains("10.0.0.5"));
        assert_ne!(sealed, seal(&key, "10.0.0.5"));
        assert_eq!(open(Some(&key), sealed.clone()), "10.0.0.5");
        assert_eq!(open(None, sealed.clone()), LOCKED);
        assert_eq!(open(Some(&Zeroizing::new([1u8; 32])), sealed), LOCKED);
        assert_eq!(open(Some(&key), "plain".into()), "plain");
        assert_eq!(seal(&key, ""), "");
    }
}
