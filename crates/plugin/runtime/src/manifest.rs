//! `plugin.toml`: who a plugin is, which API it was built for, and what it
//! asks to do.

use std::collections::BTreeSet;
use std::path::Path;

use std::collections::BTreeMap;

use anyhow::{Context as _, Result};
use serde::Deserialize;

use crate::{Category, Permission, valid_icon_name};

/// The plugin API versions this Hexa runs, as `api` in the manifest.
pub const SUPPORTED_APIS: &[&str] = &["0.9"];

/// Which plugin API, and so which WIT world, a plugin was built for. A new
/// API version adds a variant here and a folder under `wit/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ApiVersion {
    V0_9,
}

impl ApiVersion {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "0.9" => Some(Self::V0_9),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::V0_9 => "0.9",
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
    /// What it is for, to find it by in the catalog.
    pub category: Option<Category>,
    /// The Lucide icon shown with it, such as `cpu`.
    pub icon: Option<String>,
    pub permissions: BTreeSet<Permission>,
    /// Terminal color schemes the plugin adds, as paths under `assets/` in
    /// the `themes/terminal.json` format. Needs the `appearance` permission.
    pub themes: Vec<String>,
    /// The hosts `http.fetch` may reach, such as `api.github.com` or
    /// `*.example.com`. Goes with the `network` permission.
    pub network: Vec<String>,
    /// `network-ask`: the plugin may also reach servers the user approves
    /// one by one, such as a LAN address. Goes with `network`.
    pub network_ask: bool,
    /// The programs on this PC the plugin may run, such as `git`. Goes with
    /// the `programs` permission.
    pub programs: Vec<String>,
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
    category: Option<String>,
    icon: Option<String>,
    #[serde(default)]
    themes: Vec<String>,
    #[serde(default)]
    network: Vec<String>,
    #[serde(default)]
    network_ask: bool,
    #[serde(default)]
    programs: Vec<String>,
    #[serde(default)]
    permissions: BTreeMap<String, bool>,
}

/// What is wrong with a `themes` entry, if anything: it must be a `.json`
/// file under `assets/`, written with forward slashes and no `..`.
fn theme_path_problem(path: &str) -> Option<String> {
    let inside = path
        .strip_prefix("assets/")
        .filter(|rest| !rest.is_empty() && !rest.contains('\\'))
        .filter(|rest| {
            rest.split('/')
                .all(|part| !part.is_empty() && part != ".." && part != ".")
        });
    let json = path.to_ascii_lowercase().ends_with(".json");
    if inside.is_some() && json {
        None
    } else {
        Some(format!(
            "theme {path:?} must be a .json file under assets/, such as \"assets/ocean.json\""
        ))
    }
}

/// Whether `host` is a plain lowercase host name with a dot, optionally
/// after `*.` for its subdomains: `api.github.com`, `*.example.com`.
fn valid_network_host(host: &str) -> bool {
    let name = host.strip_prefix("*.").unwrap_or(host);
    let label_ok = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    name.contains('.') && name.len() <= 253 && name.split('.').all(label_ok)
}

/// The problems with `raw`'s network list: it and the `network`
/// permission go together, and each entry is a host name.
fn network_problems(raw: &Raw) -> Vec<String> {
    let mut problems: Vec<String> = raw
        .network
        .iter()
        .filter(|h| !valid_network_host(h))
        .map(|h| format!("network host {h:?} must be a host name such as \"api.github.com\" or \"*.example.com\""))
        .collect();
    let permission = raw.permissions.get(Permission::Network.as_str()) == Some(&true);
    if permission && raw.network.is_empty() && !raw.network_ask {
        problems.push(
            "the \"network\" permission needs a network list of hosts, or network-ask = true"
                .into(),
        );
    }
    if !permission && !raw.network.is_empty() {
        problems.push("a network list needs the \"network\" permission".into());
    }
    if !permission && raw.network_ask {
        problems.push("network-ask needs the \"network\" permission".into());
    }
    problems
}

/// The problems with `raw`'s program list: it and the `programs`
/// permission go together, and each entry is a plain name.
fn program_problems(raw: &Raw) -> Vec<String> {
    let mut problems: Vec<String> = raw
        .programs
        .iter()
        .filter(|p| !crate::valid_program_name(p))
        .map(|p| {
            format!("program {p:?} must be a plain name such as \"git\", without a folder or .exe")
        })
        .collect();
    let permission = raw.permissions.get(Permission::Programs.as_str()) == Some(&true);
    if permission && raw.programs.is_empty() {
        problems.push("the \"programs\" permission needs a programs list".into());
    }
    if !permission && !raw.programs.is_empty() {
        problems.push("a programs list needs the \"programs\" permission".into());
    }
    problems
}

/// The problems with `raw`'s theme list: bad paths, and themes without the
/// `appearance` permission.
fn theme_problems(raw: &Raw) -> Vec<String> {
    let mut problems: Vec<String> = raw
        .themes
        .iter()
        .filter_map(|t| theme_path_problem(t))
        .collect();
    let appearance = raw.permissions.get(Permission::Appearance.as_str()) == Some(&true);
    if !raw.themes.is_empty() && !appearance {
        problems.push("themes need the \"appearance\" permission".into());
    }
    problems
}

/// The problems with how `raw` shows in the catalog.
fn listing_problems(raw: &Raw) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(category) = &raw.category
        && Category::parse(category).is_none()
    {
        problems.push(format!(
            "unknown category {category:?}: use one of {}",
            Category::ALL.map(Category::as_str).join(", ")
        ));
    }
    if let Some(icon) = &raw.icon
        && !valid_icon_name(icon)
    {
        problems.push(format!("{icon:?} is not a Lucide icon name"));
    }
    problems
}

/// Ids become folder names, so only a safe, plain set of characters.
pub(crate) fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

impl Manifest {
    /// Where the plugin's `http.fetch` may go.
    pub fn network_rules(&self) -> crate::NetworkRules {
        crate::NetworkRules {
            hosts: self.network.clone(),
            ask: self.network_ask,
        }
    }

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
        if let Some(problem) = network_problems(&raw).into_iter().next() {
            anyhow::bail!(hexa_i18n::tf!(
                "the plugin's network list is invalid: {}",
                "daftar jaringan plugin ini tidak valid: {}",
                problem
            ));
        }
        if let Some(problem) = program_problems(&raw).into_iter().next() {
            anyhow::bail!(hexa_i18n::tf!(
                "the plugin's programs list is invalid: {}",
                "daftar program plugin ini tidak valid: {}",
                problem
            ));
        }
        if let Some(problem) = theme_problems(&raw).into_iter().next() {
            anyhow::bail!(hexa_i18n::tf!(
                "the plugin's themes are invalid: {}",
                "tema plugin ini tidak valid: {}",
                problem
            ));
        }
        if let Some(problem) = listing_problems(&raw).into_iter().next() {
            anyhow::bail!(problem);
        }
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
            category: raw.category.as_deref().and_then(Category::parse),
            icon: raw.icon,
            permissions,
            themes: raw.themes,
            network: raw.network,
            network_ask: raw.network_ask,
            programs: raw.programs,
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
        problems.extend(theme_problems(&raw));
        problems.extend(network_problems(&raw));
        problems.extend(program_problems(&raw));
        problems.extend(listing_problems(&raw));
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
api = "0.9"
description = "Falling snow and a pixel cat."
author = "Example"
homepage = "https://example.dev"
min-hexa = "0.4.0"

[permissions]
decorations = true
storage = false
"#;

    #[test]
    fn category_and_icon_are_checked() {
        let with = |line: &str| FULL.replace("[permissions]", &format!("{line}\n[permissions]"));
        let m = Manifest::parse(&with("category = \"fun\"\nicon = \"cat\"")).unwrap();
        assert_eq!(
            (m.category, m.icon.as_deref()),
            (Some(Category::Fun), Some("cat"))
        );
        let problems = Manifest::problems(&with("category = \"games\"\nicon = \"Cat!\""));
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(Manifest::parse(&with("category = \"games\"")).is_err());
    }

    fn with_id(id: &str) -> String {
        FULL.replace("dev.example.snow-cat", id)
    }

    #[test]
    fn parses_full_manifest() {
        let m = Manifest::parse(FULL).unwrap();
        assert_eq!(m.id, "dev.example.snow-cat");
        assert_eq!(m.name, "Snow Cat");
        assert_eq!(m.version, "1.0.0");
        assert_eq!(m.api, ApiVersion::V0_9);
        assert_eq!(m.description, "Falling snow and a pixel cat.");
        assert_eq!(m.author.as_deref(), Some("Example"));
        assert_eq!(m.homepage.as_deref(), Some("https://example.dev"));
        assert_eq!(m.min_hexa.as_deref(), Some("0.4.0"));
        assert_eq!(m.permissions, BTreeSet::from([Permission::Decorations]));
    }

    #[test]
    fn rejects_other_api_version() {
        let err = Manifest::parse(&FULL.replace("api = \"0.9\"", "api = \"9.0\""))
            .unwrap_err()
            .to_string();
        assert!(err.contains("9.0") && err.contains("0.9"), "{err}");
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
        let err = Manifest::parse(&format!("{FULL}telepathy = true\n"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("telepathy"), "{err}");
    }

    fn with_themes(themes: &str, appearance: bool) -> String {
        let text = FULL.replace(
            "[permissions]",
            &format!("themes = {themes}\n\n[permissions]"),
        );
        if appearance {
            format!("{text}appearance = true\n")
        } else {
            text
        }
    }

    #[test]
    fn parses_theme_list() {
        let m = Manifest::parse(&with_themes(
            r#"["assets/ocean.json", "assets/t/dusk.JSON"]"#,
            true,
        ))
        .unwrap();
        assert_eq!(m.themes, ["assets/ocean.json", "assets/t/dusk.JSON"]);
        assert!(Manifest::parse(FULL).unwrap().themes.is_empty());
    }

    #[test]
    fn themes_need_appearance_permission() {
        let text = with_themes(r#"["assets/ocean.json"]"#, false);
        let err = Manifest::parse(&text).unwrap_err().to_string();
        assert!(err.contains("appearance"), "{err}");
        assert!(
            Manifest::problems(&text)
                .iter()
                .any(|p| p.contains("appearance")),
            "{:?}",
            Manifest::problems(&text)
        );
    }

    #[test]
    fn theme_paths_stay_in_assets() {
        for bad in [
            "ocean.json",
            "assets/ocean.txt",
            "assets/../ocean.json",
            "assets\\..\\ocean.json",
            "/assets/ocean.json",
            "assets/",
        ] {
            let text = with_themes(&format!("[{bad:?}]"), true);
            assert!(Manifest::parse(&text).is_err(), "{bad:?} accepted");
            assert!(
                !Manifest::problems(&text).is_empty(),
                "{bad:?} not a problem"
            );
        }
    }

    fn with_network(list: Option<&str>, permission: bool) -> String {
        let mut text = FULL.to_string();
        if let Some(list) = list {
            text = text.replace(
                "[permissions]",
                &format!("network = {list}\n\n[permissions]"),
            );
        }
        if permission {
            text.push_str("network = true\n");
        }
        text
    }

    #[test]
    fn parses_network_hosts() {
        let m = Manifest::parse(&with_network(
            Some(r#"["api.github.com", "*.example.com"]"#),
            true,
        ))
        .unwrap();
        assert_eq!(m.network, ["api.github.com", "*.example.com"]);
        assert!(m.permissions.contains(&Permission::Network));
    }

    #[test]
    fn network_list_and_permission_go_together() {
        for text in [
            with_network(Some(r#"["api.github.com"]"#), false),
            with_network(None, true),
            with_network(Some("[]"), true),
        ] {
            assert!(Manifest::parse(&text).is_err(), "{text}");
            assert!(!Manifest::problems(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn network_ask_needs_the_permission_and_stands_for_a_list() {
        let ask = |list: Option<&str>, permission: bool| {
            with_network(list, permission)
                .replace("[permissions]", "network-ask = true\n\n[permissions]")
        };
        let m = Manifest::parse(&ask(None, true)).unwrap();
        assert!(m.network_ask && m.network.is_empty());
        assert_eq!(
            m.network_rules(),
            crate::NetworkRules {
                hosts: Vec::new(),
                ask: true
            }
        );
        let text = ask(None, false);
        assert!(Manifest::parse(&text).is_err(), "{text}");
        assert!(
            Manifest::problems(&text)
                .iter()
                .any(|p| p.contains("network-ask")),
            "{text}"
        );
    }

    #[test]
    fn network_hosts_are_plain_names() {
        for bad in [
            "https://x.com",
            "x.com/path",
            "*",
            "*.com",
            "x.com:443",
            "",
            "a b.com",
            "*x.com",
        ] {
            let text = with_network(Some(&format!("[{bad:?}]")), true);
            assert!(Manifest::parse(&text).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn missing_permissions_table_is_empty() {
        let text = FULL.split("[permissions]").next().unwrap();
        assert!(Manifest::parse(text).unwrap().permissions.is_empty());
    }
}
