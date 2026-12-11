//! `cargo hexa dev`: build again on every save, for Hexa's development mode
//! to pick up.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::Result;

/// How often sources are checked for changes.
const POLL: Duration = Duration::from_millis(500);

/// Builds, then rebuilds whenever `src/`, `Cargo.toml` or `plugin.toml`
/// change. Runs until stopped with Ctrl+C.
pub fn watch(dir: &Path) -> Result<()> {
    let dir = std::fs::canonicalize(dir)?;
    println!(
        "In Hexa: Plugins → Load from folder (development) → {}",
        dir.display()
    );
    rebuild(&dir);
    let mut seen = sources(&dir);
    loop {
        std::thread::sleep(POLL);
        let now = sources(&dir);
        if now != seen {
            seen = now;
            rebuild(&dir);
        }
    }
}

fn rebuild(dir: &Path) {
    match crate::build::build(dir) {
        Ok(out) => println!("built {}", out.display()),
        Err(err) => eprintln!("error: {err:#}"),
    }
}

/// Every watched file and when it last changed.
fn sources(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mut files = vec![dir.join("Cargo.toml"), dir.join("plugin.toml")];
    walk(&dir.join("src"), &mut files);
    files.sort();
    files
        .into_iter()
        .map(|f| {
            let modified = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
            (f, modified)
        })
        .collect()
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, files);
        } else {
            files.push(path);
        }
    }
}
