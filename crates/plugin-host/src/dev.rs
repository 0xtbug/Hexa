//! Development mode: plugins loaded straight from their source folder and
//! restarted when they are built again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The setting that lists development folders, one per line.
pub const DEV_FOLDERS_KEY: &str = "plugins.dev";

/// The built plugin in a development folder: what `cargo hexa build`
/// writes, or else a `plugin.wasm` beside the manifest.
pub fn dev_wasm(folder: &Path) -> Option<PathBuf> {
    [
        folder.join("target").join("hexa").join("plugin.wasm"),
        folder.join("plugin.wasm"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

/// Watches development plugins' files for a new build. Pure: the caller
/// says how to read a file's modification time.
#[derive(Default)]
pub struct DevWatcher {
    /// Per plugin: each file and the time last seen (`None` before the
    /// first look).
    plugins: HashMap<String, Vec<(PathBuf, Option<SystemTime>)>>,
}

impl DevWatcher {
    pub fn watch(&mut self, id: &str, files: Vec<PathBuf>) {
        self.plugins.insert(
            id.to_string(),
            files.into_iter().map(|f| (f, None)).collect(),
        );
    }

    pub fn unwatch(&mut self, id: &str) {
        self.plugins.remove(id);
    }

    /// The plugins with a file whose time moved since the last call. A
    /// missing file keeps its old time, so a build in progress (which may
    /// delete the output first) only counts once the file is back.
    pub fn changed(&mut self, stat: impl Fn(&Path) -> Option<SystemTime>) -> Vec<String> {
        let mut changed = Vec::new();
        for (id, files) in &mut self.plugins {
            let mut moved = false;
            for (path, seen) in files.iter_mut() {
                let Some(now) = stat(path) else {
                    continue;
                };
                if seen.is_some_and(|seen| seen != now) {
                    moved = true;
                }
                *seen = Some(now);
            }
            if moved {
                changed.push(id.clone());
            }
        }
        changed.sort();
        changed
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn dev_watcher_reports_changed_wasm_once() {
        let wasm = PathBuf::from("dev/target/hexa/plugin.wasm");
        let manifest = PathBuf::from("dev/plugin.toml");
        let mut watcher = DevWatcher::default();
        watcher.watch("p", vec![wasm.clone(), manifest.clone()]);
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        let t1 = t0 + Duration::from_secs(1);
        // The first look only learns the times.
        assert!(watcher.changed(|_| Some(t0)).is_empty());
        assert!(watcher.changed(|_| Some(t0)).is_empty());
        let built = |p: &Path| Some(if p == wasm { t1 } else { t0 });
        assert_eq!(watcher.changed(built), vec!["p".to_string()]);
        assert!(watcher.changed(built).is_empty());
        // A file that goes away (mid-build) is not a change by itself.
        assert!(watcher.changed(|p| (p != wasm).then_some(t0)).is_empty());
        watcher.unwatch("p");
        assert!(
            watcher
                .changed(|_| Some(t1 + Duration::from_secs(5)))
                .is_empty()
        );
    }
}
