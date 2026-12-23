//! `cargo hexa pack`: a built plugin as a `.hexa-plugin` file, and its
//! catalog page as a `.hexa-page` file.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use hexa_plugin_runtime::{
    Manifest, PAGE_CHANGELOG, PAGE_MAX, PAGE_README, PAGE_SCREENSHOTS, PAGE_TEXT_MAX,
    SCREENSHOTS_MAX, SIGNATURE_FILE, sign_package, valid_page_file,
};
use zip::write::SimpleFileOptions;

/// Writes `<id>-<version>.hexa-plugin` in `dir` from `plugin.toml`, the
/// built `plugin.wasm` and `assets/`, signed with the author's `secret` key
/// (from `cargo hexa keygen`) when one is given: Hexa then only takes
/// updates signed with the same key. Refuses when the files add up to more
/// than `limit` bytes, the most Hexa unpacks.
pub fn pack(dir: &Path, limit: u64, secret: Option<&str>) -> Result<PathBuf> {
    let manifest = Manifest::load(dir)?;
    let mut files: Vec<(String, PathBuf)> = vec![
        ("plugin.toml".into(), dir.join("plugin.toml")),
        ("plugin.wasm".into(), crate::build::output(dir)),
    ];
    let assets = dir.join("assets");
    if assets.is_dir() {
        collect(&assets, "assets", &mut files)?;
    }
    let mut total = 0u64;
    for (_, path) in &files {
        total += std::fs::metadata(path)
            .with_context(|| format!("reading {}", path.display()))?
            .len();
    }
    if total > limit {
        anyhow::bail!("the plugin unpacks to {total} bytes; Hexa installs at most {limit}");
    }
    let out = dir.join(format!("{}-{}.hexa-plugin", manifest.id, manifest.version));
    let file = std::fs::File::create(&out).with_context(|| format!("writing {}", out.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut contents = BTreeMap::new();
    for (name, path) in &files {
        contents.insert(name.clone(), std::fs::read(path)?);
    }
    if let Some(secret) = secret {
        let sig = sign_package(&manifest.id, &manifest.version, &contents, secret)?;
        contents.insert(SIGNATURE_FILE.to_string(), sig.into_bytes());
    }
    for (name, bytes) in &contents {
        zip.start_file(name.as_str(), options)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(out)
}

/// Writes `<id>-<version>.hexa-page` in `dir` from `README.md`,
/// `CHANGELOG.md` and `screenshots/`: what the catalog shows before
/// installing. `None` when there is nothing to show.
pub fn pack_page(dir: &Path) -> Result<Option<PathBuf>> {
    let manifest = Manifest::load(dir)?;
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for name in [PAGE_README, PAGE_CHANGELOG] {
        let path = dir.join(name);
        if path.is_file() {
            let size = std::fs::metadata(&path)?.len();
            anyhow::ensure!(size <= PAGE_TEXT_MAX as u64, "{name} is over 128 KB");
            files.push((name.to_string(), path));
        }
    }
    let texts = files.len();
    let folder = PAGE_SCREENSHOTS.trim_end_matches('/');
    if dir.join(folder).is_dir() {
        collect(&dir.join(folder), folder, &mut files)?;
    }
    anyhow::ensure!(
        files.len() - texts <= SCREENSHOTS_MAX,
        "a page shows at most {SCREENSHOTS_MAX} screenshots"
    );
    if files.is_empty() {
        return Ok(None);
    }
    let mut contents = Vec::new();
    for (name, path) in files {
        anyhow::ensure!(
            valid_page_file(&name),
            "{name}: screenshots are .png or .jpg files named with letters, digits, - and _"
        );
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        contents.push((name, bytes));
    }
    let total: usize = contents.iter().map(|(_, bytes)| bytes.len()).sum();
    anyhow::ensure!(
        total <= PAGE_MAX,
        "the README, changelog and screenshots are {total} bytes; a page holds at most {PAGE_MAX}"
    );
    let out = dir.join(format!("{}-{}.hexa-page", manifest.id, manifest.version));
    let file = std::fs::File::create(&out).with_context(|| format!("writing {}", out.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in &contents {
        zip.start_file(name.as_str(), options)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(Some(out))
}

/// Every file under `dir`, named with forward slashes under `prefix`.
fn collect(dir: &Path, prefix: &str, files: &mut Vec<(String, PathBuf)>) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
        let path = entry.path();
        if path.is_dir() {
            collect(&path, &name, files)?;
        } else {
            files.push((name, path));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built(dir: &Path) {
        std::fs::write(
            dir.join("plugin.toml"),
            "id = \"dev.me.x\"\nname = \"X\"\nversion = \"1.2.0\"\napi = \"0.9\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("target/hexa")).unwrap();
        std::fs::write(dir.join("target/hexa/plugin.wasm"), vec![0u8; 1000]).unwrap();
        std::fs::create_dir_all(dir.join("assets/img")).unwrap();
        std::fs::write(dir.join("assets/img/cat.png"), vec![1u8; 500]).unwrap();
    }

    #[test]
    fn pack_writes_manifest_wasm_and_assets() {
        let tmp = tempfile::tempdir().unwrap();
        built(tmp.path());
        let out = pack(tmp.path(), 1 << 20, None).unwrap();
        assert_eq!(out, tmp.path().join("dev.me.x-1.2.0.hexa-plugin"));
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let mut names: Vec<String> = (0..zip.len())
            .map(|i| zip.by_index(i).unwrap().name().to_string())
            .collect();
        names.sort();
        assert_eq!(names, ["assets/img/cat.png", "plugin.toml", "plugin.wasm"]);
    }

    #[test]
    fn a_key_signs_the_package() {
        let tmp = tempfile::tempdir().unwrap();
        built(tmp.path());
        let secret = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
        let out = pack(tmp.path(), 1 << 20, Some(secret)).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let mut files = std::collections::BTreeMap::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            files.insert(entry.name().to_string(), bytes);
        }
        assert!(files.contains_key(hexa_plugin_runtime::SIGNATURE_FILE));
        let key = hexa_plugin_runtime::verify_package("dev.me.x", "1.2.0", &files).unwrap();
        assert_eq!(key, Some(hexa_plugin_runtime::public_key(secret).unwrap()));
    }

    #[test]
    fn a_page_has_the_readme_and_screenshots() {
        let tmp = tempfile::tempdir().unwrap();
        built(tmp.path());
        assert_eq!(pack_page(tmp.path()).unwrap(), None);
        std::fs::write(tmp.path().join("README.md"), "# X").unwrap();
        std::fs::create_dir_all(tmp.path().join("screenshots")).unwrap();
        std::fs::write(tmp.path().join("screenshots/1.png"), b"png").unwrap();
        let out = pack_page(tmp.path()).unwrap().unwrap();
        assert_eq!(out, tmp.path().join("dev.me.x-1.2.0.hexa-page"));
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|i| zip.by_index(i).unwrap().name().to_string())
            .collect();
        assert_eq!(names, ["README.md", "screenshots/1.png"]);
        std::fs::write(tmp.path().join("screenshots/a.svg"), b"svg").unwrap();
        assert!(pack_page(tmp.path()).is_err());
    }

    #[test]
    fn pack_refuses_over_limit() {
        let tmp = tempfile::tempdir().unwrap();
        built(tmp.path());
        let err = pack(tmp.path(), 1200, None).unwrap_err();
        assert!(format!("{err:#}").contains("1200"), "{err:#}");
        assert!(!tmp.path().join("dev.me.x-1.2.0.hexa-plugin").exists());
    }
}
