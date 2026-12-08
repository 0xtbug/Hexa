//! Keeps the vault key on this device, sealed to the signed-in user account
//! (DPAPI on Windows, the system keychain elsewhere), so the vault opens
//! without a master password.

use anyhow::Result;
use zeroize::Zeroizing;

/// Seals `data` so only this Windows account can read it back.
#[cfg(windows)]
pub(crate) fn protect(data: &[u8]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: `input` points at `data` for the call; `output` is filled by
    // the system and freed below with LocalFree, as the API asks.
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        anyhow::bail!("Windows could not protect the vault key");
    }
    Ok(take_blob(output).to_vec())
}

/// Opens what [`protect`] sealed.
#[cfg(windows)]
pub(crate) fn unprotect(data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: as in `protect`.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        anyhow::bail!("Windows could not open the vault key");
    }
    Ok(take_blob(output))
}

/// Copies a system-allocated blob out, wipes it and frees it.
#[cfg(windows)]
fn take_blob(blob: windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    if blob.pbData.is_null() {
        return Zeroizing::new(Vec::new());
    }
    // SAFETY: the system returned `cbData` bytes at `pbData`.
    let bytes = unsafe { std::slice::from_raw_parts_mut(blob.pbData, blob.cbData as usize) };
    let out = Zeroizing::new(bytes.to_vec());
    bytes.iter_mut().for_each(|b| *b = 0);
    // SAFETY: allocated by the system with LocalAlloc.
    unsafe { LocalFree(blob.pbData.cast()) };
    out
}

/// Seals `data` with a key kept in the system keychain (macOS Keychain, or
/// the Secret Service on Linux and BSD: GNOME Keyring, KWallet), so only
/// this user account can read it back.
#[cfg(not(windows))]
pub(crate) fn protect(data: &[u8]) -> Result<Vec<u8>> {
    let key = keychain::wrapping_key(true)?;
    crate::crypto::seal(&key, data)
}

/// Opens what [`protect`] sealed.
#[cfg(not(windows))]
pub(crate) fn unprotect(data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let key = keychain::wrapping_key(false)?;
    crate::crypto::open(&key, data)
}

#[cfg(not(windows))]
mod keychain {
    use anyhow::{Result, anyhow, bail};

    use crate::crypto::{VaultKey, random_key};

    const SERVICE: &str = "Hexa";
    const ACCOUNT: &str = "vault-device-key";

    #[cfg(target_os = "macos")]
    const STORE: &str = "the macOS Keychain";
    #[cfg(not(target_os = "macos"))]
    const STORE: &str = "the Secret Service (GNOME Keyring or KWallet)";

    /// The key that seals the vault key. With `create`, a missing one is
    /// made and saved; without it, a missing one is an error.
    pub(super) fn wrapping_key(create: bool) -> Result<VaultKey> {
        let entry = keyring::Entry::new(SERVICE, ACCOUNT)
            .map_err(|e| anyhow!("Hexa needs {STORE} to keep the vault key: {e}"))?;
        match entry.get_secret() {
            Ok(bytes) => {
                let bytes = zeroize::Zeroizing::new(bytes);
                let key: [u8; 32] = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| anyhow!("the vault key in {STORE} is damaged"))?;
                Ok(VaultKey::new(key))
            }
            Err(keyring::Error::NoEntry) if create => {
                let key = random_key();
                entry
                    .set_secret(&key[..])
                    .map_err(|e| anyhow!("could not save the vault key in {STORE}: {e}"))?;
                Ok(key)
            }
            Err(keyring::Error::NoEntry) => {
                bail!("{STORE} no longer has Hexa's vault key, so the vault cannot be opened on this device")
            }
            Err(e) => bail!("could not read the vault key from {STORE}: {e}"),
        }
    }
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{from_hex, protect, to_hex, unprotect};

    #[test]
    fn device_key_round_trips() {
        let key = [9u8; 32];
        let sealed = protect(&key).unwrap();
        let hex = to_hex(&sealed);
        let back = unprotect(&from_hex(&hex).unwrap()).unwrap();
        assert_eq!(back.as_slice(), &key);
        assert!(from_hex("abc").is_none());
        assert!(from_hex("zz").is_none());
    }
}
