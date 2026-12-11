//! `cargo hexa new`: a new plugin from the template in `plugins/template`.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

/// The template's files, built into the tool.
const TEMPLATE: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        include_str!("../../../plugins/template/Cargo.toml"),
    ),
    (
        "plugin.toml",
        include_str!("../../../plugins/template/plugin.toml"),
    ),
    (
        "README.md",
        include_str!("../../../plugins/template/README.md"),
    ),
    (
        ".gitignore",
        include_str!("../../../plugins/template/.gitignore"),
    ),
    (
        "src/lib.rs",
        include_str!("../../../plugins/template/src/lib.rs"),
    ),
    (
        "src/logic.rs",
        include_str!("../../../plugins/template/src/logic.rs"),
    ),
    (
        "tests/plugin.rs",
        include_str!("../../../plugins/template/tests/plugin.rs"),
    ),
    (
        ".github/workflows/ci.yml",
        include_str!("../../../plugins/template/.github/workflows/ci.yml"),
    ),
];

/// "disk-watch" as a display name: "Disk Watch".
fn display_name(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |c| {
                c.to_uppercase().collect::<String>() + chars.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Writes the template into `parent/name` and returns that folder. The
/// id defaults to `com.example.<name>`.
pub fn new_plugin(parent: &Path, name: &str, id: Option<&str>) -> Result<PathBuf> {
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        anyhow::bail!("use lowercase letters, digits and dashes for the name, like disk-watch");
    }
    let dir = parent.join(name);
    if dir.exists() {
        anyhow::bail!("{} already exists", dir.display());
    }
    let id = id.map_or_else(|| format!("com.example.{name}"), str::to_string);
    let title = display_name(name);
    for (path, text) in TEMPLATE {
        let text = text
            .replace("com.example.my-plugin", &id)
            .replace("My Plugin", &title)
            .replace("my-plugin", name);
        let target = dir.join(path);
        if let Some(folder) = target.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&target, text).with_context(|| format!("writing {}", target.display()))?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_replaces_names_and_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = new_plugin(tmp.path(), "disk-watch", Some("dev.me.disk-watch")).unwrap();
        assert_eq!(dir, tmp.path().join("disk-watch"));
        let manifest = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
        assert!(
            manifest.contains("id = \"dev.me.disk-watch\""),
            "{manifest}"
        );
        assert!(manifest.contains("name = \"Disk Watch\""), "{manifest}");
        let cargo = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("name = \"disk-watch\""), "{cargo}");
        assert!(!cargo.contains("my-plugin"), "{cargo}");
        assert!(dir.join("src/lib.rs").is_file());
        assert!(dir.join("tests/plugin.rs").is_file());
        assert!(dir.join(".github/workflows/ci.yml").is_file());
        // It never writes over an existing folder.
        assert!(new_plugin(tmp.path(), "disk-watch", None).is_err());
    }

    #[test]
    fn default_id_comes_from_the_name() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = new_plugin(tmp.path(), "cpu", None).unwrap();
        let manifest = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
        assert!(manifest.contains("id = \"com.example.cpu\""), "{manifest}");
    }
}
