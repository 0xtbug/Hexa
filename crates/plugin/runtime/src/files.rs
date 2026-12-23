//! A plugin's private folder for the `files` permission: paths are checked
//! so a plugin can't leave it, and sizes are capped.

use std::path::{Path, PathBuf};

/// Most bytes one file may hold, written or picked.
pub const FILE_MAX: usize = 8 * 1024 * 1024;
/// Most bytes the whole folder may hold.
pub const FOLDER_MAX: u64 = 64 * 1024 * 1024;

/// `path` inside `root`, if it is relative, `/`-separated, and free of
/// `..`, `.`, empty parts, backslashes and drive letters.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf, String> {
    let bad = || format!("bad path {path:?}: use a relative path such as \"notes/today.txt\"");
    if path.is_empty() || path.contains('\\') || path.contains(':') {
        return Err(bad());
    }
    let mut full = root.to_path_buf();
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(bad());
        }
        full.push(part);
    }
    Ok(full)
}

/// `dir` inside `root`, where "" is `root` itself.
fn dir_inside(root: &Path, dir: &str) -> Result<PathBuf, String> {
    let dir = dir.trim_end_matches('/');
    if dir.is_empty() {
        Ok(root.to_path_buf())
    } else {
        inside(root, dir)
    }
}

/// Bytes used under `dir`, counting every file below it.
fn used(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => used(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

pub fn read(root: &Path, path: &str) -> Result<Vec<u8>, String> {
    let file = inside(root, path)?;
    std::fs::read(&file).map_err(|e| format!("{path}: {e}"))
}

pub fn write(root: &Path, path: &str, data: &[u8]) -> Result<(), String> {
    let file = inside(root, path)?;
    if data.len() > FILE_MAX {
        return Err("a file may hold at most 8 MB".into());
    }
    let old = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    if used(root).saturating_sub(old) + data.len() as u64 > FOLDER_MAX {
        return Err("the plugin's folder may hold at most 64 MB".into());
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{path}: {e}"))?;
    }
    std::fs::write(&file, data).map_err(|e| format!("{path}: {e}"))
}

pub fn remove(root: &Path, path: &str) -> Result<(), String> {
    let file = inside(root, path)?;
    let meta = std::fs::metadata(&file).map_err(|e| format!("{path}: {e}"))?;
    if meta.is_dir() {
        std::fs::remove_dir_all(&file)
    } else {
        std::fs::remove_file(&file)
    }
    .map_err(|e| format!("{path}: {e}"))
}

/// Names in `dir`, sorted; folders end in `/`. A folder not made yet is
/// empty.
pub fn list(root: &Path, dir: &str) -> Result<Vec<String>, String> {
    let dir_path = dir_inside(root, dir)?;
    let entries = match std::fs::read_dir(&dir_path) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{dir}: {e}")),
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() {
                format!("{name}/")
            } else {
                name
            }
        })
        .collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_cap_counts_what_is_there() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let chunk = vec![0u8; FILE_MAX];
        for i in 0..8 {
            write(root, &format!("f{i}"), &chunk).unwrap();
        }
        let err = write(root, "f8", b"x").unwrap_err();
        assert!(err.contains("64 MB"), "{err}");
        // Replacing a file counts only the difference.
        write(root, "f0", &chunk).unwrap();
    }
}
