//! `plugin.toml`: who a plugin is, which API it was built for, and what it
//! asks to do.

use std::collections::BTreeSet;
use std::path::Path;

use std::collections::BTreeMap;

use anyhow::{Context as _, Result};
use serde::Deserialize;

use crate::Permission;

/// The plugin API versions this Hexa runs, as `api` in the manifest.
pub const SUPPORTED_APIS: &[&str] = &["0.1", "0.2"];

/// Which plugin API, and so which WIT world, a plugin was built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ApiVersion {
    V0_1,
    V0_2,
}

impl ApiVersion {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "0.1" => Some(Self::V0_1),
            "0.2" => Some(Self::V0_2),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::V0_1 => "0.1",
            Self::V0_2 => "0.2",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    /// Lowercase letters, digits, dots and dashes; also the folder name.
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: ApiVersion,
    pub description: String,
    pub author: Option<String>,
    pub homepage: Option<String>,
    pub min_hexa: Option<String>,
    pub permissions: BTreeSet<Permission>,
}

/// `plugin.toml` as written, before checking.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    version: String,
    api: String,
    #[serde(default)]
    description: String,
    author: Option<String>,
    homepage: Option<String>,
    min_hexa: Option<String>,
    #[serde(default)]
    permissions: BTreeMap<String, bool>,
}

/// Ids become folder names, so only a safe, plain set of characters.
fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest> {
        let raw: Raw = toml::from_str(text).context("reading plugin.toml")?;
        if !valid_id(&raw.id) {
            anyhow::bail!(hexa_i18n::tf!(
                "invalid plugin id {:?}: use lowercase letters, digits, dots and dashes",
                "id plugin {:?} tidak valid: pakai huruf kecil, angka, titik, dan tanda hubung",
                raw.id
            ));
        }
        let Some(api) = ApiVersion::parse(&raw.api) else {
            anyhow::bail!(hexa_i18n::tf!(
                "built for plugin API {}, this Hexa supports {}",
                "dibuat untuk API plugin {}, Hexa ini mendukung {}",
                raw.api,
                SUPPORTED_APIS.join(", ")
            ));
        };
        let mut permissions = BTreeSet::new();
        for (name, wanted) in raw.permissions {
            let permission = Permission::parse(&name).with_context(|| {
                hexa_i18n::tf!("unknown permission {:?}", "izin tidak dikenal {:?}", name)
            })?;
            if wanted {
                permissions.insert(permission);
            }
        }
        Ok(Manifest {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            api,
            description: raw.description,
            author: raw.author,
            homepage: raw.homepage,
            min_hexa: raw.min_hexa,
            permissions,
        })
    }

    /// Everything wrong with a `plugin.toml`, each as one line; empty when
    /// [`Self::parse`] would accept it. A file that isn't valid TOML (or has
    /// an unknown key) is one problem, since nothing after it can be read.
    pub fn problems(text: &str) -> Vec<String> {
        let raw: Raw = match toml::from_str(text) {
            Ok(raw) => raw,
            Err(err) => return vec![format!("reading plugin.toml: {}", err.message())],
        };
        let mut problems = Vec::new();
        if !valid_id(&raw.id) {
            problems.push(format!(
                "invalid plugin id {:?}: use lowercase letters, digits, dots and dashes",
                raw.id
            ));
        }
        if ApiVersion::parse(&raw.api).is_none() {
            problems.push(format!(
                "built for plugin API {}, this Hexa supports {}",
                raw.api,
                SUPPORTED_APIS.join(", ")
            ));
        }
        for name in raw.permissions.keys() {
            if Permission::parse(name).is_none() {
                problems.push(format!("unknown permission {name:?}"));
            }
        }
        problems
    }

    /// Reads `plugin.toml` in `dir`.
    pub fn load(dir: &Path) -> Result<Manifest> {
        let path = dir.join("plugin.toml");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
id = "dev.example.snow-cat"
name = "Snow Cat"
version = "1.0.0"
api = "0.1"
description = "Falling snow and a pixel cat."
author = "Example"
homepage = "https://example.dev"
min-hexa = "0.4.0"

[permissions]
decorations = true
storage = false
"#;

    fn with_id(id: &str) -> String {
        FULL.replace("dev.example.snow-cat", id)
    }

    #[test]
    fn parses_full_manifest() {
        let m = Manifest::parse(FULL).unwrap();
        assert_eq!(m.id, "dev.example.snow-cat");
        assert_eq!(m.name, "Snow Cat");
        assert_eq!(m.version, "1.0.0");
        assert_eq!(m.api, ApiVersion::V0_1);
        assert_eq!(m.description, "Falling snow and a pixel cat.");
        assert_eq!(m.author.as_deref(), Some("Example"));
        assert_eq!(m.homepage.as_deref(), Some("https://example.dev"));
        assert_eq!(m.min_hexa.as_deref(), Some("0.4.0"));
        assert_eq!(m.permissions, BTreeSet::from([Permission::Decorations]));
    }

    #[test]
    fn rejects_other_api_version() {
        let err = Manifest::parse(&FULL.replace("api = \"0.1\"", "api = \"9.0\""))
            .unwrap_err()
            .to_string();
        assert!(err.contains("9.0") && err.contains("0.1, 0.2"), "{err}");
    }

    #[test]
    fn manifest_rejects_path_like_ids() {
        for id in ["../x", "a/b", "a\\\\b", "", ".", "Upper", "-x"] {
            assert!(Manifest::parse(&with_id(id)).is_err(), "{id:?} accepted");
        }
        assert!(Manifest::parse(&with_id("a")).is_ok());
    }

    #[test]
    fn rejects_unknown_permission() {
        let err = Manifest::parse(&format!("{FULL}network = true\n"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("network"), "{err}");
    }

    #[test]
    fn missing_permissions_table_is_empty() {
        let text = FULL.split("[permissions]").next().unwrap();
        assert!(Manifest::parse(text).unwrap().permissions.is_empty());
    }
}
