use std::rc::Rc;

use anyhow::{Result, anyhow, bail};
use gpui_kit::*;
use hexa_store::{IdentityKind, IdentityRecord, Store, VaultMeta};
use zeroize::Zeroizing;

use crate::crypto::{self, CHECK_PLAINTEXT, VaultKey};
use crate::keys;

/// What the rest of the app may know about an identity: never the secret.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub id: i64,
    pub name: String,
    pub kind: IdentityKind,
    pub username: Option<String>,
    pub public_key: Option<String>,
}

impl From<&IdentityRecord> for Identity {
    fn from(r: &IdentityRecord) -> Self {
        Self {
            id: r.id,
            name: r.name.clone(),
            kind: r.kind,
            username: r.username.clone(),
            public_key: r.public_key.clone(),
        }
    }
}

/// A decrypted secret, wiped from memory when dropped.
pub enum Secret {
    Password(Zeroizing<String>),
    /// Unencrypted OpenSSH private key text.
    Key(Zeroizing<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultEvent {
    /// Opened, or the identity list changed.
    Changed,
}

pub struct Vault {
    store: Rc<Store>,
    key: Option<VaultKey>,
    /// Why the vault could not open on its own, if it could not.
    problem: Option<String>,
}

impl EventEmitter<VaultEvent> for Vault {}

/// The setting that holds the vault key, sealed for this Windows account.
const DEVICE_KEY: &str = "vault.device_key";

/// The first bytes of a backup file.
const BACKUP_MAGIC: &[u8; 8] = b"HEXABAK1";
/// Backups made before the rename to Hexa.
const LEGACY_BACKUP_MAGIC: &[u8; 8] = b"LINTASB1";

impl Vault {
    pub fn new(store: Rc<Store>, _cx: &mut Context<Self>) -> Self {
        let mut vault = Self {
            store,
            key: None,
            problem: None,
        };
        if let Err(err) = vault.open_on_device() {
            vault.problem = Some(err.to_string());
        }
        vault
    }

    /// Opens with the key kept on this device, or makes one for a new vault.
    /// A vault made with a master password stays closed until it is given
    /// once (see [`Self::unlock`]).
    fn open_on_device(&mut self) -> Result<()> {
        let meta = self.store.vault_meta()?;
        if let Some(sealed) = self.store.setting(DEVICE_KEY)? {
            let bytes = crate::device::from_hex(&sealed)
                .ok_or_else(|| anyhow!("the saved vault key is damaged"))?;
            let plain = crate::device::unprotect(&bytes)?;
            let key: [u8; 32] = plain
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("the saved vault key is damaged"))?;
            let key = Zeroizing::new(key);
            if let Some(meta) = &meta {
                match crypto::open(&key, &meta.check) {
                    Ok(check) if crypto::is_check(&check) => {}
                    _ => bail!("the saved vault key does not match this vault"),
                }
            }
            self.store.set_field_key(*key)?;
            self.key = Some(key);
            return Ok(());
        }
        if meta.is_none() {
            let key = crypto::random_key();
            let check = crypto::seal(&key, CHECK_PLAINTEXT)?;
            self.store.set_vault_meta(&VaultMeta {
                salt: crypto::random_salt().to_vec(),
                check,
            })?;
            self.keep_on_device(&key)?;
            self.store.set_field_key(*key)?;
            self.key = Some(key);
        }
        Ok(())
    }

    fn keep_on_device(&self, key: &VaultKey) -> Result<()> {
        let sealed = crate::device::protect(key.as_ref())?;
        self.store
            .set_setting(DEVICE_KEY, Some(&crate::device::to_hex(&sealed)))?;
        Ok(())
    }

    pub fn store(&self) -> &Rc<Store> {
        &self.store
    }

    /// Open: saved secrets can be read and new ones added.
    pub fn is_unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// Why the vault is closed, when it is not waiting for an old master
    /// password.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Opens a vault made by an older Hexa with a master password, once:
    /// its key is then kept on this device and the password is never asked
    /// for again.
    pub fn unlock(&mut self, password: &str, cx: &mut Context<Self>) -> Result<()> {
        let meta = self.store.vault_meta()?.ok_or_else(|| {
            anyhow!(hexa_i18n::t(
                "The vault is not set up yet",
                "Vault belum disiapkan"
            ))
        })?;
        let key = crypto::derive_key(password, &meta.salt)?;
        match crypto::open(&key, &meta.check) {
            Ok(plain) if crypto::is_check(&plain) => {}
            _ => bail!(hexa_i18n::t(
                "Wrong master password",
                "Master password salah"
            )),
        }
        self.keep_on_device(&key)?;
        self.store.set_field_key(*key)?;
        self.key = Some(key);
        self.problem = None;
        cx.emit(VaultEvent::Changed);
        cx.notify();
        Ok(())
    }

    /// A backup file of everything Hexa keeps, sealed with `password`.
    /// It carries the vault key, so saved passwords and keys open on
    /// another computer too.
    pub fn backup(&self, password: &str) -> Result<Vec<u8>> {
        let db = self.store.snapshot()?;
        let mut payload = Zeroizing::new(Vec::with_capacity(db.len() + 33));
        match &self.key {
            Some(key) => {
                payload.push(1);
                payload.extend_from_slice(key.as_ref());
            }
            None => payload.push(0),
        }
        payload.extend_from_slice(&db);
        let salt = crypto::random_salt();
        let sealing = crypto::derive_key(password, &salt)?;
        let sealed = crypto::seal(&sealing, &payload)?;
        let mut out = Vec::with_capacity(BACKUP_MAGIC.len() + salt.len() + sealed.len());
        out.extend_from_slice(BACKUP_MAGIC);
        out.extend_from_slice(&salt);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Replaces everything with a backup made by [`Self::backup`].
    pub fn restore(&mut self, file: &[u8], password: &str, cx: &mut Context<Self>) -> Result<()> {
        let rest = file
            .strip_prefix(BACKUP_MAGIC.as_slice())
            .or_else(|| file.strip_prefix(LEGACY_BACKUP_MAGIC.as_slice()))
            .ok_or_else(|| {
                anyhow!(hexa_i18n::t(
                    "This is not a Hexa backup",
                    "Ini bukan file backup Hexa"
                ))
            })?;
        if rest.len() < crypto::SALT_LEN {
            bail!(hexa_i18n::t(
                "The backup file is damaged",
                "File backup rusak"
            ));
        }
        let (salt, sealed) = rest.split_at(crypto::SALT_LEN);
        let sealing = crypto::derive_key(password, salt)?;
        let payload = crypto::open(&sealing, sealed).map_err(|_| {
            anyhow!(hexa_i18n::t(
                "Wrong backup password",
                "Password backup salah"
            ))
        })?;
        let (key, db) = match payload.split_first() {
            Some((1, rest)) if rest.len() >= 32 => {
                let (key, db) = rest.split_at(32);
                let key: [u8; 32] = key.try_into().expect("32 bytes");
                (Some(Zeroizing::new(key)), db)
            }
            Some((0, db)) => (None, db),
            _ => bail!(hexa_i18n::t(
                "The backup file is damaged",
                "File backup rusak"
            )),
        };
        self.store.restore_from(db)?;
        self.store.set_setting(DEVICE_KEY, None)?;
        self.key = None;
        self.problem = None;
        match key {
            Some(key) => {
                self.keep_on_device(&key)?;
                self.store.set_field_key(*key)?;
                self.key = Some(key);
            }
            None => {
                if let Err(err) = self.open_on_device() {
                    self.problem = Some(err.to_string());
                }
            }
        }
        cx.emit(VaultEvent::Changed);
        cx.notify();
        Ok(())
    }

    fn key(&self) -> Result<&VaultKey> {
        self.key
            .as_ref()
            .ok_or_else(|| anyhow!(hexa_i18n::t("The vault is not open", "Vault belum terbuka")))
    }

    /// Readable without unlocking: names and public keys are not secret.
    pub fn identities(&self) -> Vec<Identity> {
        self.store
            .identities()
            .map(|all| all.iter().map(Identity::from).collect())
            .unwrap_or_default()
    }

    pub fn identity(&self, id: i64) -> Option<Identity> {
        self.identities().into_iter().find(|i| i.id == id)
    }

    fn insert(
        &mut self,
        name: &str,
        kind: IdentityKind,
        username: Option<String>,
        public_key: Option<String>,
        secret: &[u8],
        cx: &mut Context<Self>,
    ) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() {
            bail!(hexa_i18n::t(
                "Identity name is required",
                "Nama identitas wajib diisi"
            ));
        }
        let sealed = crypto::seal(self.key()?, secret)?;
        let mut record = IdentityRecord {
            id: 0,
            name: name.to_string(),
            kind,
            username: username.filter(|u| !u.trim().is_empty()),
            public_key,
            sealed,
        };
        self.store.save_identity(&mut record)?;
        cx.emit(VaultEvent::Changed);
        cx.notify();
        Ok(record.id)
    }

    pub fn add_password(
        &mut self,
        name: &str,
        username: Option<String>,
        password: &str,
        cx: &mut Context<Self>,
    ) -> Result<i64> {
        if password.is_empty() {
            bail!(hexa_i18n::t("Password is required", "Password wajib diisi"));
        }
        self.insert(
            name,
            IdentityKind::Password,
            username,
            None,
            password.as_bytes(),
            cx,
        )
    }

    /// Imports a private key; an encrypted key is stored decrypted inside the
    /// vault so connecting never asks for its passphrase again.
    pub fn add_key(
        &mut self,
        name: &str,
        username: Option<String>,
        key_text: &str,
        passphrase: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<i64> {
        let parsed = keys::import(key_text, passphrase)?;
        self.insert(
            name,
            IdentityKind::Key,
            username,
            Some(parsed.public),
            parsed.openssh.as_bytes(),
            cx,
        )
    }

    pub fn generate_ed25519(
        &mut self,
        name: &str,
        username: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<i64> {
        self.key()?;
        let parsed = keys::generate_ed25519(&format!("hexa:{}", name.trim()))?;
        self.insert(
            name,
            IdentityKind::Key,
            username,
            Some(parsed.public),
            parsed.openssh.as_bytes(),
            cx,
        )
    }

    /// Stores a key made by `keys::generate` (run off the main thread).
    pub(crate) fn add_generated(
        &mut self,
        name: &str,
        username: Option<String>,
        parsed: keys::ParsedKey,
        cx: &mut Context<Self>,
    ) -> Result<i64> {
        self.insert(
            name,
            IdentityKind::Key,
            username,
            Some(parsed.public),
            parsed.openssh.as_bytes(),
            cx,
        )
    }

    pub fn secret(&mut self, id: i64) -> Result<Secret> {
        let record = self
            .store
            .identities()?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| {
                anyhow!(hexa_i18n::t(
                    "Identity not found",
                    "Identitas tidak ditemukan"
                ))
            })?;
        let plain = crypto::open(self.key()?, &record.sealed)?;
        let text = Zeroizing::new(String::from_utf8(plain.to_vec()).map_err(|_| {
            anyhow!(hexa_i18n::t(
                "The identity data is damaged",
                "Isi identitas rusak"
            ))
        })?);
        Ok(match record.kind {
            IdentityKind::Password => Secret::Password(text),
            IdentityKind::Key => Secret::Key(text),
        })
    }

    pub fn delete(&mut self, id: i64, cx: &mut Context<Self>) -> Result<()> {
        self.store.delete_identity(id)?;
        cx.emit(VaultEvent::Changed);
        cx.notify();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Explicit imports: the `gpui_kit::*` glob carries GPUI's `test` macro,
    // which would shadow the built-in one.
    use std::rc::Rc;

    use gpui_kit::{AppContext as _, Entity, TestAppContext};
    use hexa_store::{IdentityKind, Store};

    use super::{Secret, Vault};

    fn vault(cx: &mut TestAppContext) -> Entity<Vault> {
        let store = Rc::new(Store::open_in_memory().unwrap());
        cx.new(|cx| Vault::new(store, cx))
    }

    #[gpui_kit::test]
    fn a_new_vault_opens_without_a_password(cx: &mut TestAppContext) {
        let store = Rc::new(Store::open_in_memory().unwrap());
        let first = cx.new(|cx| Vault::new(store.clone(), cx));
        let id = first.update(cx, |v, cx| {
            assert!(v.is_unlocked());
            v.add_password("prod", Some("deploy".into()), "hunter2", cx)
                .unwrap()
        });
        // Next start: the key kept on this device opens it again.
        let again = cx.new(|cx| Vault::new(store, cx));
        again.update(cx, |v, _| {
            assert!(v.is_unlocked());
            let Secret::Password(p) = v.secret(id).unwrap() else {
                panic!("expected a password");
            };
            assert_eq!(p.as_str(), "hunter2");
        });
    }

    #[gpui_kit::test]
    fn an_old_master_password_is_asked_once(cx: &mut TestAppContext) {
        use crate::crypto;
        let store = Rc::new(Store::open_in_memory().unwrap());
        // A vault made by an older Hexa, with a master password.
        let salt = crypto::random_salt();
        let key = crypto::derive_key("correct horse battery", &salt).unwrap();
        let check = crypto::seal(&key, crypto::CHECK_PLAINTEXT).unwrap();
        store
            .set_vault_meta(&hexa_store::VaultMeta {
                salt: salt.to_vec(),
                check,
            })
            .unwrap();

        let vault = cx.new(|cx| Vault::new(store.clone(), cx));
        vault.update(cx, |v, cx| {
            assert!(!v.is_unlocked());
            assert!(v.unlock("wrong password", cx).is_err());
            v.unlock("correct horse battery", cx).unwrap();
            assert!(v.is_unlocked());
        });
        let again = cx.new(|cx| Vault::new(store, cx));
        again.update(cx, |v, _| assert!(v.is_unlocked()));
    }

    #[gpui_kit::test]
    fn generated_key_has_a_public_half(cx: &mut TestAppContext) {
        let vault = vault(cx);
        vault.update(cx, |v, cx| {
            let id = v.generate_ed25519("laptop", None, cx).unwrap();
            let identity = v.identity(id).unwrap();
            assert_eq!(identity.kind, IdentityKind::Key);
            assert!(identity.public_key.unwrap().starts_with("ssh-ed25519 "));
            assert!(matches!(v.secret(id).unwrap(), Secret::Key(_)));
        });
    }
}
