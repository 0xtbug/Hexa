//! `cargo hexa check`: everything wrong with a plugin's manifest at once.

use std::path::Path;

use hexa_plugin_runtime::Manifest;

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
        Ok(text) => report.problems = Manifest::problems(&text),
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
            "id = \"Bad Id\"\nname = \"X\"\nversion = \"1.0.0\"\napi = \"0.3\"\n\n[permissions]\nnetwork = true\n",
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

    #[test]
    fn check_warns_without_cdylib() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("plugin.toml"),
            "id = \"a\"\nname = \"A\"\nversion = \"1.0.0\"\napi = \"0.3\"\n",
        )
        .unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "[package]\nname = \"a\"\n").unwrap();
        let report = check(tmp.path());
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        assert_eq!(report.warnings.len(), 1);
    }
}
