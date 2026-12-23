//! Updating plugins on their own. A newer release of a plugin that came from
//! the catalog is downloaded and checked while Hexa runs, and installed when
//! Hexa next starts, so an update never interrupts a plugin at work. One
//! that wants more than the user allowed is left for the Plugins page.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use gpui_kit::*;
use hexa_i18n::tf;
use hexa_plugin_runtime::Level;

use super::PluginHost;
use super::event::PluginHostEvent;
use crate::registry::Pending;

/// Lets Hexa finish starting before the first check.
const FIRST_CHECK: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default)]
pub(super) struct Updates {
    /// Being downloaded for an update nobody clicked.
    fetching: BTreeSet<String>,
    /// Checked and waiting for the next start.
    kept: BTreeSet<String>,
    /// What was updated at startup, told once a window listens.
    news: Option<String>,
}

/// Set for a plugin whose installed build came from the catalog.
fn from_catalog_key(id: &str) -> String {
    format!("plugins.from_catalog.{id}")
}

/// The version the user was told needs their approval.
fn told_key(id: &str) -> String {
    format!("plugins.update_told.{id}")
}

impl PluginHost {
    /// Installs the updates kept from the last run, then looks for new ones
    /// now and then.
    pub fn start_updates(&mut self, cx: &mut Context<Self>) {
        self.install_updates(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_CHECK).await;
            loop {
                if this
                    .update(cx, |host, cx| host.look_for_updates(cx))
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        })
        .detach();
    }

    /// Fetches the index when an installed plugin could update from it.
    fn look_for_updates(&mut self, cx: &mut Context<Self>) {
        let any = self
            .registry
            .installed()
            .iter()
            .any(|p| !p.dev && self.came_from_catalog(&p.manifest.id));
        if any && self.store.auto_update_plugins() {
            self.refresh_catalog(cx);
        }
    }

    fn came_from_catalog(&self, id: &str) -> bool {
        matches!(self.store.setting(&from_catalog_key(id)), Ok(Some(_)))
    }

    /// Remembers whether the build of `id` now installed is the catalog's.
    pub(super) fn note_source(&self, id: &str, catalog: bool) {
        let saved = self
            .store
            .set_setting(&from_catalog_key(id), catalog.then_some("1"))
            .and_then(|()| self.store.set_setting(&told_key(id), None));
        if let Err(err) = saved {
            eprintln!("hexa: remembering where plugin {id} came from: {err:#}");
        }
    }

    /// Whether an update of `id` is waiting for the next start.
    pub fn update_kept(&self, id: &str) -> bool {
        self.updates.kept.contains(id)
    }

    /// Drops a kept update of `id`, which was installed or removed by hand.
    pub(super) fn forget_update(&mut self, id: &str) {
        self.updates.kept.remove(id);
        self.catalog.drop_update(id);
    }

    /// The user takes the download of `id` over from the updater.
    pub(super) fn user_wants(&mut self, id: &str) {
        self.updates.fetching.remove(id);
    }

    /// A fresh index: downloads the updates it has.
    pub(super) fn index_refreshed(&mut self, _cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .registry
            .installed()
            .iter()
            .filter(|p| !p.dev)
            .map(|p| p.manifest.id.clone())
            .collect();
        for id in ids {
            if self.verified(&id) && !self.came_from_catalog(&id) {
                // Installed from a file that is the catalog's own build.
                self.note_source(&id, true);
            }
            if !self.store.auto_update_plugins() || !self.came_from_catalog(&id) {
                continue;
            }
            let Some(entry) = self.update_for(&id) else {
                continue;
            };
            let told = self.store.setting(&told_key(&id)).ok().flatten();
            if told.as_deref() == Some(entry.version.as_str()) || self.catalog.is_downloading(&id) {
                continue;
            }
            if self.catalog.kept_update(&id).is_some() {
                self.updates.kept.insert(id);
            } else if self.catalog.download(&id).is_ok() {
                self.updates.fetching.insert(id);
            }
        }
    }

    /// Whether the finished download of `id` was the updater's, which then
    /// deals with it.
    pub(super) fn update_arrived(
        &mut self,
        id: &str,
        result: std::result::Result<&Path, &str>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.updates.fetching.remove(id) {
            return false;
        }
        let checked = result.map_err(|e| anyhow::anyhow!("{e}")).and_then(|path| {
            let pending = self.check_update(id, path)?;
            let (more, version) = (pending.wants_more, pending.manifest.version.clone());
            pending.discard();
            if more {
                let _ = std::fs::remove_file(path);
                self.store.set_setting(&told_key(id), Some(&version))?;
                cx.emit(PluginHostEvent::Notify(
                    Level::Info,
                    tf!(
                        "{} {} asks for more permissions. Update it on the Plugins page.",
                        "{} {} meminta izin tambahan. Perbarui di halaman Plugins.",
                        self.name_of(id),
                        version
                    ),
                ));
                return Ok(());
            }
            self.catalog.keep_update(id, path)?;
            self.updates.kept.insert(id.to_string());
            Ok(())
        });
        if let Err(err) = checked {
            // The next check tries again; nobody asked, so nobody is told.
            eprintln!("hexa: updating plugin {id}: {err:#}");
        }
        true
    }

    /// Unpacks the package at `path`, which must be the catalog's newer
    /// release of the installed plugin `id`.
    fn check_update(&self, id: &str, path: &Path) -> Result<Pending> {
        let pending = self.registry.prepare_install(path)?;
        let right = pending.manifest.id == id
            && self.update_for(id).is_some()
            && self.catalog_vouches(&pending);
        if !right {
            pending.discard();
            anyhow::bail!("the package isn't the update the catalog lists");
        }
        Ok(pending)
    }

    /// Installs the updates kept from an earlier run, unless the user has
    /// since turned updating off.
    pub fn install_updates(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .registry
            .installed()
            .iter()
            .filter(|p| !p.dev)
            .map(|p| p.manifest.id.clone())
            .collect();
        let mut updated = Vec::new();
        if self.store.auto_update_plugins() {
            for id in ids {
                let Some(path) = self.catalog.kept_update(&id) else {
                    continue;
                };
                match self.install_update(&id, path) {
                    Ok(Some(version)) => {
                        updated.push(format!("{} {version}", self.name_of(&id)));
                    }
                    Ok(None) => {}
                    Err(err) => eprintln!("hexa: updating plugin {id}: {err:#}"),
                }
            }
        }
        self.catalog.drop_updates();
        self.updates.kept.clear();
        if !updated.is_empty() {
            self.updates.news = Some(tf!(
                "Plugins updated: {}",
                "Plugin diperbarui: {}",
                updated.join(", ")
            ));
            cx.notify();
        }
    }

    /// The version installed, or `None` when it wants more than before.
    fn install_update(&mut self, id: &str, path: PathBuf) -> Result<Option<String>> {
        if !self.came_from_catalog(id) {
            return Ok(None);
        }
        let pending = self.check_update(id, &path)?;
        if pending.wants_more {
            pending.discard();
            return Ok(None);
        }
        let version = pending.manifest.version.clone();
        self.stop(id);
        let done = self.registry.commit_update(pending, &self.store);
        // After a failure this starts the version that is still there.
        if self.registry.get(id).is_some_and(|p| p.record.enabled) {
            self.start(id);
        }
        done?;
        Ok(Some(version))
    }

    pub(super) fn tell_update_news(&mut self, cx: &mut Context<Self>) {
        if let Some(news) = self.updates.news.take() {
            cx.emit(PluginHostEvent::Notify(Level::Success, news));
        }
    }
}
