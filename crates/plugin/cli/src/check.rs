//! `cargo hexa check`: everything wrong with a plugin's manifest at once.

use std::path::Path;

use hexa_plugin_runtime::{Manifest, parse_schemes};

#[derive(Debug, Default)]
pub struct Report {
    /// Each makes Hexa refuse the plugin.
    pub problems: Vec<String>,
    /// Each likely breaks the build or the plugin, but Hexa would load it.
    pub warnings: Vec<String>,
}

pub fn check(dir: &Path) -> Report {
    let mut report = Report::default();
    match std::fs::read_to_string(dir.join("plugin.toml")) {
        Ok(text) => {
            report.problems = Manifest::problems(&text);
            if let Ok(manifest) = Manifest::parse(&text) {
                for theme in &manifest.themes {
                    let read = std::fs::read_to_string(dir.join(theme))
                        .map_err(|err| err.to_string())
                        .and_then(|text| parse_schemes(&text));
                    if let Err(err) = read {
                        report.problems.push(format!("{theme}: {err}"));
                    }
                }
            }
        }
        Err(err) => report.problems.push(format!("reading plugin.toml: {err}")),
    }
    let cdylib = std::fs::read_to_string(dir.join("Cargo.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|cargo| {
            let types = cargo.get("lib")?.get("crate-type")?.as_array()?.clone();
            Some(types.iter().any(|t| t.as_str() == Some("cdylib")))
        })
        .unwrap_or(false);
    if !cdylib {
        report.warnings.push(
            "Cargo.toml has no crate-type = [\"cdylib\"] under [lib]: no plugin.wasm will be built"
                .to_string(),
        );
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_reports_every_problem() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("plugin.toml"),
            "id = \"Bad Id\"\nname = \"X\"\nversion = \"1.0.0\"\napi = \"0.7\"\n\n[permissions]\nnetwork = true\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("Cargo.toml"),
            "[package]\nname = \"x\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n",
        )
        .unwrap();
        let report = check(tmp.path());
        assert_eq!(report.problems.len(), 2, "{:?}", report.problems);
        assert!(report.problems[0].contains("Bad Id"));
        assert!(report.problems[1].contains("network"));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    fn themed(dir: &Path, theme: Option<&str>) {
        std::fs::write(
            dir.join("plugin.toml"),
            "id = \"a\"\nname = \"A\"\nversion = \"1.0.0\"\napi = \"0.7\"\nthemes = [\"assets/ocean.json\"]\n\n[permissions]\nappearance = true\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"a\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n",
        )
        .unwrap();
        if let Some(theme) = theme {
            std::fs::create_dir_all(dir.join("assets")).unwrap();
            std::fs::write(dir.join("assets/ocean.json"), theme).unwrap();
        }
    }

    #[test]
    fn check_reads_each_theme_file() {
        let tmp = tempfile::tempdir().unwrap();
        themed(tmp.path(), None);
        let report = check(tmp.path());
        assert!(
            report
                .problems
                .iter()
                .any(|p| p.contains("assets/ocean.json")),
            "{:?}",
            report.problems
        );

        themed(tmp.path(), Some("{\"schemes\":[]}"));
        let report = check(tmp.path());
        assert!(
            report
                .problems
                .iter()
                .any(|p| p.contains("assets/ocean.json") && p.contains("empty")),
            "{:?}",
            report.problems
        );

        let ansi = vec!["\"#000000\""; 16].join(",");
        themed(
            tmp.path(),
            Some(&format!(
                "{{\"schemes\":[{{\"name\":\"Ocean\",\"background\":\"#000000\",\"foreground\":\"#ffffff\",\"ansi\":[{ansi}]}}]}}"
            )),
        );
        let report = check(tmp.path());
        assert!(report.problems.is_empty(), "{:?}", report.problems);
    }

    #[test]
    fn check_warns_without_cdylib() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("plugin.toml"),
            "id = \"a\"\nname = \"A\"\nversion = \"1.0.0\"\napi = \"0.7\"\n",
        )
        .unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "[package]\nname = \"a\"\n").unwrap();
        let report = check(tmp.path());
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        assert_eq!(report.warnings.len(), 1);
    }
}
