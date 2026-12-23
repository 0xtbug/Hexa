//! Installing, updating, turning on and removing plugins, development mode,
//! and the catalog: what the Plugins page does.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui_kit::*;
use hexa_plugin_runtime::{CatalogEntry, Level, SUPPORTED_APIS, TraceEntry, newer};

use super::PluginHost;
use super::event::PluginHostEvent;
use crate::Permission;
use crate::catalog::{Catalog, Downloader};
use crate::registry::{Installed, Pending};
use crate::worker::{Stats, Status, Worker};

impl PluginHost {
    pub fn installed(&self) -> &[Installed] {
        self.registry.installed()
    }

    /// Folders that couldn't be read as plugins, with the reason.
    pub fn problems(&self) -> &[(PathBuf, String)] {
        &self.problems
    }

    /// `None` for a disabled plugin.
    pub fn status(&self, id: &str) -> Option<Status> {
        self.workers.get(id).map(Worker::status)
    }

    pub fn stats(&self, id: &str) -> Option<Stats> {
        self.workers.get(id).map(Worker::stats)
    }

    pub fn prepare_install(&self, source: &Path) -> Result<Pending> {
        self.registry.prepare_install(source)
    }

    /// Installs an approved plugin and starts it.
    pub fn commit_install(
        &mut self,
        pending: Pending,
        approved: BTreeSet<Permission>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let id = pending.manifest.id.clone();
        let catalog = self.catalog_vouches(&pending);
        self.stop(&id);
        self.registry
            .commit_install(pending, approved, &self.store)?;
        self.note_source(&id, catalog);
        self.forget_update(&id);
        self.start(&id);
        cx.notify();
        Ok(())
    }

    /// Removes an installed plugin, or unloads a development one (an
    /// installed plugin it shadowed comes back).
    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        let dev = self.registry.get(id).is_some_and(|p| p.dev);
        self.stop(id);
        self.registry.remove(id, &self.store)?;
        if !dev {
            self.note_source(id, false);
            self.forget_update(id);
            // Its private folder goes with it; a dev unload keeps it for the
            // installed copy.
            let folder = self.plugin_data.join(id);
            if folder.exists() {
                std::fs::remove_dir_all(&folder)?;
            }
        }
        if dev {
            self.scan();
            if self.registry.get(id).is_some_and(|p| p.record.enabled) {
                self.start(id);
            }
        }
        cx.notify();
        Ok(())
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) -> Result<()> {
        self.registry.set_enabled(id, enabled, &self.store)?;
        if enabled {
            self.start(id);
        } else {
            self.stop(id);
        }
        cx.notify();
        Ok(())
    }

    /// Development plugins were built again: restart them. One that now
    /// asks for more permissions stays off until it is turned on again,
    /// which asks the user.
    pub(super) fn reload_dev(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.scan();
        for id in ids {
            let name = self.name_of(id);
            if self.registry.ungranted(id).is_empty() {
                self.start(id);
                cx.emit(PluginHostEvent::Notify(
                    Level::Info,
                    hexa_i18n::tf!("{} reloaded", "{} dimuat ulang", name),
                ));
                continue;
            }
            self.stop(id);
            let _ = self.registry.set_enabled(id, false, &self.store);
            cx.emit(PluginHostEvent::Notify(
                Level::Warning,
                hexa_i18n::tf!(
                    "{} asks for new permissions: turn it on again on the Plugins page",
                    "{} meminta izin baru: nyalakan lagi di halaman Plugins",
                    name
                ),
            ));
        }
    }

    /// Loads a plugin from its source folder (development mode) and
    /// returns its id. It doesn't start: turning it on asks for its
    /// permissions first.
    pub fn load_dev(&mut self, folder: &Path, cx: &mut Context<Self>) -> Result<String> {
        let id = self.registry.add_dev(folder, &self.store)?;
        self.stop(&id);
        self.scan();
        let _ = self.registry.set_enabled(&id, false, &self.store);
        cx.notify();
        Ok(id)
    }

    /// The plugin's recent calls, oldest first.
    pub fn trace(&self, id: &str) -> Vec<TraceEntry> {
        self.workers.get(id).map(Worker::trace).unwrap_or_default()
    }

    /// The last `lines` lines of the plugin's log.
    pub fn log_tail(&self, id: &str, lines: usize) -> Vec<String> {
        let text = std::fs::read_to_string(self.registry.log_path(id)).unwrap_or_default();
        let all: Vec<&str> = text.lines().collect();
        all[all.len().saturating_sub(lines)..]
            .iter()
            .map(|l| l.to_string())
            .collect()
    }

    /// Permissions the plugin asks for that the user hasn't approved.
    pub fn ungranted(&self, id: &str) -> BTreeSet<Permission> {
        self.registry.ungranted(id)
    }

    /// Records approved permissions; a running plugin restarts with them.
    pub fn grant(
        &mut self,
        id: &str,
        approved: BTreeSet<Permission>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.registry.grant(id, approved, &self.store)?;
        if self.workers.contains_key(id) {
            self.start(id);
        }
        cx.notify();
        Ok(())
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.registry.plugins_dir()
    }

    /// The catalog: its index, whether it is loading, and downloads.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Fetches the catalog's index again.
    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.catalog.refresh();
        cx.notify();
    }

    /// Fetches the index if it is over an hour old (the page opened).
    pub fn refresh_catalog_if_stale(&mut self, cx: &mut Context<Self>) {
        self.catalog.refresh_if_stale();
        cx.notify();
    }

    /// Downloads `id` from the catalog; [`PluginHostEvent::PackageReady`]
    /// follows.
    pub fn download_from_catalog(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        self.catalog.download(id).map_err(anyhow::Error::msg)?;
        self.user_wants(id);
        cx.notify();
        Ok(())
    }

    /// Fetches the catalog page of `id`; [`Catalog::page`] has it.
    pub fn load_page(&mut self, id: &str, cx: &mut Context<Self>) {
        self.catalog.load_page(id);
        cx.notify();
    }

    /// Whether catalog plugins update on their own.
    pub fn auto_update(&self) -> bool {
        self.store.auto_update_plugins()
    }

    pub fn set_auto_update(&mut self, on: bool, cx: &mut Context<Self>) -> Result<()> {
        self.store.set_auto_update_plugins(on)?;
        if on {
            self.refresh_catalog(cx);
        }
        cx.notify();
        Ok(())
    }

    /// Uses another index URL, key and downloader, for tests.
    pub fn set_catalog_source(&mut self, url: &str, key: &str, downloader: Downloader) {
        self.catalog.set_downloader(downloader);
        self.catalog.set_source(url, key);
    }

    /// Whether the catalog vouches for this pending install: same id,
    /// version and `plugin.wasm`.
    pub fn catalog_vouches(&self, pending: &Pending) -> bool {
        self.catalog.index().is_some_and(|index| {
            index.vouches_for(
                &pending.manifest.id,
                &pending.manifest.version,
                &pending.wasm_hash,
            )
        })
    }

    /// Whether the installed plugin `id` is the build the catalog lists.
    pub fn verified(&self, id: &str) -> bool {
        let Some(plugin) = self.registry.get(id) else {
            return false;
        };
        self.catalog.index().is_some_and(|index| {
            index.vouches_for(id, &plugin.manifest.version, &plugin.record.wasm_hash)
        })
    }

    /// The catalog's newer release of installed plugin `id`, if any.
    pub fn update_for(&self, id: &str) -> Option<CatalogEntry> {
        let plugin = self.registry.get(id)?;
        let entry = self.catalog.index()?.entry(id)?;
        (newer(&entry.version, &plugin.manifest.version)
            && SUPPORTED_APIS.contains(&entry.api.as_str()))
        .then(|| entry.clone())
    }

    /// The plugin's own folder, where its panel images are.
    pub fn plugin_dir(&self, id: &str) -> Option<PathBuf> {
        self.registry.get(id).map(|p| p.dir.clone())
    }

    pub fn log_path(&self, id: &str) -> PathBuf {
        self.registry.log_path(id)
    }
}
