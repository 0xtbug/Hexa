//! Installed plugins: the folders under `<data dir>/plugins`, what the
//! store remembers about each, and installing, enabling and removing them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use hexa_store::{PluginRecord, Store};

use crate::dev::{DEV_FOLDERS_KEY, dev_wasm};
use crate::{Manifest, Permission, folder_files, key_fingerprint, new_permissions, verify_package};

/// A plugin found on disk.
#[derive(Clone, Debug)]
pub struct Installed {
    pub manifest: Manifest,
    pub dir: PathBuf,
    /// The module to run: `plugin.wasm` in the folder, or a development
    /// folder's build.
    pub wasm: PathBuf,
    pub record: PluginRecord,
    /// Loaded from a development folder; shadows an installed plugin with
    /// the same id while it is loaded.
    pub dev: bool,
}

impl Installed {
    /// The permissions the user approved, as values.
    pub fn granted(&self) -> BTreeSet<Permission> {
        self.record
            .granted
            .iter()
            .filter_map(|p| Permission::parse(p))
            .collect()
    }
}

/// A plugin unpacked and checked, waiting for the user's approval.
#[derive(Debug)]
pub struct Pending {
    pub manifest: Manifest,
    /// Permissions it asks for that the user hasn't approved before.
    pub needs_approval: BTreeSet<Permission>,
    /// It wants more than the installed version was allowed: permissions,
    /// servers or programs. Such an update never installs on its own.
    pub wants_more: bool,
    /// SHA-256 of its `plugin.wasm`, to check against the catalog.
    pub wasm_hash: String,
    /// The key (base64) that signed the package, when one did.
    pub author_key: Option<String>,
    /// Signed with the same key as the installed version.
    pub same_author: bool,
    staging: PathBuf,
}

impl Pending {
    /// Throws the unpacked copy away (the user cancelled).
    pub fn discard(self) {
        let _ = std::fs::remove_dir_all(&self.staging);
    }
}

pub struct Registry {
    data_dir: PathBuf,
    installed: Vec<Installed>,
}

impl Registry {
    pub fn new(data_dir: PathBuf) -> Registry {
        Registry {
            data_dir,
            installed: Vec::new(),
        }
    }

    /// `<data dir>/plugins`.
    pub fn plugins_dir(&self) -> PathBuf {
        self.data_dir.join("plugins")
    }

    /// Where compiled plugins are cached.
    pub fn cache_dir(&self) -> PathBuf {
        self.plugins_dir().join(".cache")
    }

    /// `<data dir>/logs/plugin-<id>.log`.
    pub fn log_path(&self, id: &str) -> PathBuf {
        self.data_dir.join("logs").join(format!("plugin-{id}.log"))
    }

    pub fn installed(&self) -> &[Installed] {
        &self.installed
    }

    pub fn get(&self, id: &str) -> Option<&Installed> {
        self.installed.iter().find(|p| p.manifest.id == id)
    }

    /// Reads every plugin folder again. Folders that can't be read are
    /// returned with the reason and left out; the rest still load.
    pub fn scan(&mut self, store: &Store) -> Vec<(PathBuf, anyhow::Error)> {
        self.installed.clear();
        let mut problems = Vec::new();
        let records = store.plugins().unwrap_or_default();
        let entries = std::fs::read_dir(self.plugins_dir()).into_iter().flatten();
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            match read_installed(&dir, &records) {
                Ok(installed) => self.installed.push(installed),
                Err(err) => problems.push((dir, err)),
            }
        }
        self.scan_dev(store, &mut problems);
        problems
    }

    /// Adds the development folders to what [`Self::scan`] found.
    fn scan_dev(&mut self, store: &Store, problems: &mut Vec<(PathBuf, anyhow::Error)>) {
        for folder in dev_folders(store) {
            match read_dev(&folder, store) {
                Ok(dev) => {
                    self.installed.retain(|p| p.manifest.id != dev.manifest.id);
                    self.installed.push(dev);
                }
                Err(err) => problems.push((folder, err)),
            }
        }
        self.installed
            .sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    }

    /// Remembers a development folder and returns its plugin's id. The
    /// next [`Self::scan`] loads it.
    pub fn add_dev(&mut self, folder: &Path, store: &Store) -> Result<String> {
        let manifest = Manifest::load(folder)?;
        if dev_wasm(folder).is_none() {
            anyhow::bail!(hexa_i18n::t(
                "no built plugin.wasm: build it first (cargo hexa build)",
                "belum ada plugin.wasm: build dulu (cargo hexa build)"
            ));
        }
        let mut folders = dev_folders(store);
        if !folders.iter().any(|f| f == folder) {
            folders.push(folder.to_path_buf());
        }
        save_dev_folders(store, &folders)?;
        Ok(manifest.id)
    }

    /// Stops loading the development folder of `id`; an installed plugin it
    /// shadowed comes back on the next [`Self::scan`].
    pub fn remove_dev(&mut self, id: &str, store: &Store) -> Result<()> {
        let folders: Vec<PathBuf> = dev_folders(store)
            .into_iter()
            .filter(|f| Manifest::load(f).map_or(true, |m| m.id != id))
            .collect();
        save_dev_folders(store, &folders)?;
        store.set_setting(&dev_grants_key(id), None)?;
        self.installed.retain(|p| !(p.dev && p.manifest.id == id));
        Ok(())
    }

    /// Unpacks a `.hexa-plugin` file or copies a folder into a staging
    /// folder and checks it.
    pub fn prepare_install(&self, source: &Path) -> Result<Pending> {
        let staging = self.plugins_dir().join(".staging").join(unique_name());
        let result = (|| {
            if source.is_dir() {
                copy_dir(source, &staging)?;
            } else {
                unzip(source, &staging)?;
            }
            let manifest = Manifest::load(&staging)?;
            if !staging.join("plugin.wasm").is_file() {
                anyhow::bail!(hexa_i18n::t(
                    "the plugin has no plugin.wasm",
                    "plugin ini tidak punya plugin.wasm"
                ));
            }
            let granted = self
                .get(&manifest.id)
                .map(Installed::granted)
                .unwrap_or_default();
            let needs_approval = new_permissions(&manifest.permissions, &granted);
            let wasm_hash =
                hexa_plugin_runtime::sha256_hex(&std::fs::read(staging.join("plugin.wasm"))?);
            let files = folder_files(&staging)?;
            let author_key = verify_package(&manifest.id, &manifest.version, &files)?;
            let installed_key = self
                .get(&manifest.id)
                .filter(|p| !p.dev)
                .and_then(|p| p.record.author_key.clone());
            // Once an author signed a plugin, only that author may update
            // it: someone else's build has to be installed fresh.
            if let Some(known) = &installed_key
                && author_key.as_ref() != Some(known)
            {
                anyhow::bail!(hexa_i18n::tf!(
                    "this package isn't signed by the author of the installed version (key {}); to install it anyway, remove the plugin first",
                    "paket ini tidak ditandatangani pembuat versi yang terpasang (kunci {}); untuk tetap memasangnya, hapus plugin dulu",
                    key_fingerprint(known)
                ));
            }
            let wants_more = !needs_approval.is_empty()
                || self
                    .get(&manifest.id)
                    .is_none_or(|p| reaches_more(&p.manifest, &manifest));
            Ok(Pending {
                wants_more,
                manifest,
                needs_approval,
                wasm_hash,
                same_author: installed_key.is_some(),
                author_key,
                staging: staging.clone(),
            })
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        result
    }

    /// Moves an approved plugin into place, replacing an older version,
    /// and enables it. `approved` are the permissions the user just
    /// allowed; ones approved for an earlier version are kept.
    pub fn commit_install(
        &mut self,
        pending: Pending,
        approved: BTreeSet<Permission>,
        store: &Store,
    ) -> Result<()> {
        self.put_in_place(pending, approved, true, store)
    }

    /// Replaces the installed version with one that wants nothing new; a
    /// plugin that was off stays off.
    pub fn commit_update(&mut self, pending: Pending, store: &Store) -> Result<()> {
        let enabled = self
            .get(&pending.manifest.id)
            .is_some_and(|p| p.record.enabled);
        self.put_in_place(pending, BTreeSet::new(), enabled, store)
    }

    fn put_in_place(
        &mut self,
        pending: Pending,
        approved: BTreeSet<Permission>,
        enabled: bool,
        store: &Store,
    ) -> Result<()> {
        let id = pending.manifest.id.clone();
        let target = self.plugins_dir().join(&id);
        let earlier = self.get(&id).map(Installed::granted).unwrap_or_default();
        let granted: Vec<String> = pending
            .manifest
            .permissions
            .iter()
            .filter(|p| approved.contains(p) || earlier.contains(p))
            .map(|p| p.as_str().to_string())
            .collect();
        // The old version steps aside until the new one is in place, so a
        // failed update leaves it working.
        let old = self.plugins_dir().join(".staging").join(unique_name());
        let had_old = target.exists();
        if had_old {
            std::fs::rename(&target, &old)
                .with_context(|| format!("replacing {}", target.display()))?;
        }
        if let Err(err) = std::fs::rename(&pending.staging, &target) {
            if had_old {
                let _ = std::fs::rename(&old, &target);
            }
            pending.discard();
            return Err(err).with_context(|| format!("moving the plugin to {}", target.display()));
        }
        if had_old {
            let _ = std::fs::remove_dir_all(&old);
        }
        let record = PluginRecord {
            id: id.clone(),
            version: pending.manifest.version.clone(),
            enabled,
            granted,
            wasm_hash: pending.wasm_hash.clone(),
            author_key: pending.author_key.clone(),
        };
        store.save_plugin(&record)?;
        self.installed.retain(|p| p.manifest.id != id);
        self.installed.push(Installed {
            manifest: pending.manifest,
            wasm: target.join("plugin.wasm"),
            dir: target,
            record,
            dev: false,
        });
        self.installed
            .sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        Ok(())
    }

    /// Deletes the plugin's folder and everything stored for it.
    pub fn remove(&mut self, id: &str, store: &Store) -> Result<()> {
        if self.get(id).is_some_and(|p| p.dev) {
            return self.remove_dev(id, store);
        }
        if let Some(plugin) = self.get(id) {
            std::fs::remove_dir_all(&plugin.dir)
                .with_context(|| format!("removing {}", plugin.dir.display()))?;
        }
        store.remove_plugin(id)?;
        self.installed.retain(|p| p.manifest.id != id);
        Ok(())
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool, store: &Store) -> Result<()> {
        self.update_record(id, store, |record| record.enabled = enabled)
    }

    /// Permissions the plugin asks for that the user hasn't approved.
    pub fn ungranted(&self, id: &str) -> BTreeSet<Permission> {
        self.get(id)
            .map(|p| new_permissions(&p.manifest.permissions, &p.granted()))
            .unwrap_or_default()
    }

    /// Records the user's approval of `approved`; permissions the plugin
    /// doesn't ask for are ignored.
    pub fn grant(&mut self, id: &str, approved: BTreeSet<Permission>, store: &Store) -> Result<()> {
        let Some(plugin) = self.get(id) else {
            return Ok(());
        };
        let granted = plugin.granted();
        let names: Vec<String> = plugin
            .manifest
            .permissions
            .iter()
            .filter(|p| granted.contains(p) || approved.contains(p))
            .map(|p| p.as_str().to_string())
            .collect();
        self.update_record(id, store, |record| record.granted = names)
    }

    /// Changes the plugin's record and saves all of it, so a plugin copied
    /// in by hand gets a record the first time it changes.
    fn update_record(
        &mut self,
        id: &str,
        store: &Store,
        change: impl FnOnce(&mut PluginRecord),
    ) -> Result<()> {
        let Some(plugin) = self.installed.iter_mut().find(|p| p.manifest.id == id) else {
            return Ok(());
        };
        let mut record = plugin.record.clone();
        change(&mut record);
        if plugin.dev {
            // A development plugin keeps its approvals apart, so the
            // installed plugin's record stays as it was.
            store.set_setting(&dev_grants_key(id), Some(&record.granted.join(",")))?;
            plugin.record = record;
            return Ok(());
        }
        if record.wasm_hash.is_empty() {
            let wasm = std::fs::read(&plugin.wasm)?;
            record.wasm_hash = hexa_plugin_runtime::sha256_hex(&wasm);
        }
        store.save_plugin(&record)?;
        plugin.record = record;
        Ok(())
    }
}

/// Whether `new` may reach servers or run programs `old` couldn't.
fn reaches_more(old: &Manifest, new: &Manifest) -> bool {
    (new.network_ask && !old.network_ask)
        || new.network.iter().any(|h| !old.network.contains(h))
        || new.programs.iter().any(|p| !old.programs.contains(p))
}

/// A plugin folder and its stored record. A folder copied in by hand has
/// no record yet: it starts disabled with only the default permissions.
fn read_installed(dir: &Path, records: &[PluginRecord]) -> Result<Installed> {
    let manifest = Manifest::load(dir)?;
    if dir.file_name().and_then(|n| n.to_str()) != Some(manifest.id.as_str()) {
        anyhow::bail!(hexa_i18n::tf!(
            "the folder name must be the plugin id {}",
            "nama folder harus sama dengan id plugin {}",
            manifest.id
        ));
    }
    let record = match records.iter().find(|r| r.id == manifest.id) {
        Some(record) => record.clone(),
        None => PluginRecord {
            id: manifest.id.clone(),
            version: manifest.version.clone(),
            enabled: false,
            granted: manifest
                .permissions
                .iter()
                .filter(|p| p.granted_by_default())
                .map(|p| p.as_str().to_string())
                .collect(),
            wasm_hash: String::new(),
            author_key: None,
        },
    };
    Ok(Installed {
        manifest,
        dir: dir.to_path_buf(),
        wasm: dir.join("plugin.wasm"),
        record,
        dev: false,
    })
}

/// The development folders, as saved.
fn dev_folders(store: &Store) -> Vec<PathBuf> {
    store
        .setting(DEV_FOLDERS_KEY)
        .ok()
        .flatten()
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(PathBuf::from)
        .collect()
}

fn save_dev_folders(store: &Store, folders: &[PathBuf]) -> Result<()> {
    let joined: Vec<String> = folders
        .iter()
        .map(|f| f.to_string_lossy().into_owned())
        .collect();
    let value = joined.join("\n");
    store.set_setting(
        DEV_FOLDERS_KEY,
        (!value.is_empty()).then_some(value.as_str()),
    )?;
    Ok(())
}

/// Where a development plugin's approved permissions are kept.
fn dev_grants_key(id: &str) -> String {
    format!("{DEV_FOLDERS_KEY}.granted.{id}")
}

/// A development folder as a plugin: always enabled, with the permissions
/// approved for it in development (the defaults at first).
fn read_dev(folder: &Path, store: &Store) -> Result<Installed> {
    if !folder.is_dir() {
        anyhow::bail!(hexa_i18n::t(
            "the development folder is gone",
            "folder development sudah tidak ada"
        ));
    }
    let manifest = Manifest::load(folder)?;
    let wasm = dev_wasm(folder).ok_or_else(|| {
        anyhow::anyhow!(hexa_i18n::t(
            "no built plugin.wasm: build it first (cargo hexa build)",
            "belum ada plugin.wasm: build dulu (cargo hexa build)"
        ))
    })?;
    let granted = match store.setting(&dev_grants_key(&manifest.id))? {
        Some(saved) => saved
            .split(',')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
        None => manifest
            .permissions
            .iter()
            .filter(|p| p.granted_by_default())
            .map(|p| p.as_str().to_string())
            .collect(),
    };
    let record = PluginRecord {
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        enabled: true,
        granted,
        wasm_hash: String::new(),
        author_key: None,
    };
    Ok(Installed {
        manifest,
        dir: folder.to_path_buf(),
        wasm,
        record,
        dev: true,
    })
}

fn unique_name() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
        // Links are skipped so a plugin can't point outside its folder.
    }
    Ok(())
}

/// The most a `.hexa-plugin` file may unpack to.
const MAX_UNPACKED: u64 = hexa_plugin_runtime::PLUGIN_SIZE_LIMIT;

/// Unpacks a zip, refusing entries that would land outside `to`.
fn unzip(file: &Path, to: &Path) -> Result<()> {
    unzip_limited(file, to, MAX_UNPACKED)
}

/// Like [`unzip`], stopping once more than `limit` bytes were written. The
/// bytes are counted as they are read, since sizes in the zip can lie.
fn unzip_limited(file: &Path, to: &Path, limit: u64) -> Result<()> {
    let reader =
        std::fs::File::open(file).with_context(|| format!("opening {}", file.display()))?;
    let mut archive = zip::ZipArchive::new(reader).context(hexa_i18n::t(
        "not a .hexa-plugin file",
        "bukan file .hexa-plugin",
    ))?;
    std::fs::create_dir_all(to)?;
    let mut left = limit;
    for ix in 0..archive.len() {
        let mut entry = archive.by_index(ix)?;
        let name = entry.name().to_string();
        let relative = entry
            .enclosed_name()
            .filter(|p| p.is_relative())
            .with_context(|| {
                hexa_i18n::tf!(
                    "unsafe path in the plugin file: {}",
                    "path tidak aman di file plugin: {}",
                    name
                )
            })?;
        let path = to.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&path)?;
        let written = std::io::copy(&mut std::io::Read::take(&mut entry, left + 1), &mut out)?;
        if written > left {
            anyhow::bail!(hexa_i18n::tf!(
                "the plugin file is too large: it unpacks to more than {} MB",
                "file plugin terlalu besar: isinya lebih dari {} MB",
                limit / (1024 * 1024)
            ));
        }
        left -= written;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn zip_of(dir: &Path, entries: &[(&str, usize)]) -> PathBuf {
        let file = dir.join("p.hexa-plugin");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, size) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(&vec![0u8; *size]).unwrap();
        }
        zip.finish().unwrap();
        file
    }

    #[test]
    fn unzip_refuses_more_than_the_size_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let file = zip_of(tmp.path(), &[("a", 600), ("b", 600)]);
        let err = unzip_limited(&file, &tmp.path().join("out"), 1000).unwrap_err();
        assert!(format!("{err:#}").contains("too large"), "{err:#}");
    }

    #[test]
    fn unzip_accepts_files_within_the_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let file = zip_of(tmp.path(), &[("a", 400), ("dir/b", 600)]);
        unzip_limited(&file, &tmp.path().join("out"), 1000).unwrap();
        assert_eq!(
            std::fs::read(tmp.path().join("out/dir/b")).unwrap().len(),
            600
        );
    }
}
