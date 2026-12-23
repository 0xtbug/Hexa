//! `cargo hexa keygen` and `cargo hexa index`: the catalog's signing key,
//! and adding a released package to its signed `index.json`.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hexa_plugin_runtime::{
    CatalogEntry, CatalogPage, Category, Index, Manifest, PACKAGE_MAX, PAGE_MAX, newer, public_key,
    sha256_hex, sign_index, verify_index,
};
use rand::RngExt as _;
use zeroize::Zeroizing;

/// The environment variable holding the catalog's secret key.
pub const KEY_VAR: &str = "HEXA_CATALOG_KEY";

/// Writes a new secret key to `file` (never over an existing one) and
/// returns its public key.
pub fn keygen(file: &Path) -> Result<String> {
    anyhow::ensure!(
        !file.exists(),
        "{} already exists; a new key would orphan the old one",
        file.display()
    );
    let seed: Zeroizing<[u8; 32]> = Zeroizing::new(rand::rng().random());
    let secret = Zeroizing::new(BASE64.encode(*seed));
    std::fs::write(file, format!("{}\n", secret.as_str()))
        .with_context(|| format!("writing {}", file.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))?;
    }
    public_key(&secret)
}

/// The entry for a `.hexa-plugin` file to be downloaded from `url`.
pub fn entry_for(package: &Path, url: &str) -> Result<CatalogEntry> {
    anyhow::ensure!(url.starts_with("https://"), "the URL must be https");
    let bytes = std::fs::read(package).with_context(|| format!("reading {}", package.display()))?;
    anyhow::ensure!(bytes.len() <= PACKAGE_MAX, "the package is over 32 MB");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes))
        .with_context(|| format!("{} isn't a .hexa-plugin file", package.display()))?;
    let manifest = Manifest::parse(
        &String::from_utf8(read_entry(&mut zip, "plugin.toml")?)
            .context("plugin.toml isn't UTF-8")?,
    )?;
    let wasm = read_entry(&mut zip, "plugin.wasm")?;
    Ok(CatalogEntry {
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        api: manifest.api.as_str().to_string(),
        description: manifest.description,
        author: manifest.author.unwrap_or_default(),
        url: url.to_string(),
        sha256: sha256_hex(&bytes),
        wasm_sha256: sha256_hex(&wasm),
        size: bytes.len() as u64,
        category: manifest
            .category
            .map(Category::as_str)
            .unwrap_or_default()
            .to_string(),
        icon: manifest.icon.unwrap_or_default(),
        homepage: manifest.homepage.unwrap_or_default(),
        permissions: manifest
            .permissions
            .iter()
            .map(|p| p.as_str().to_string())
            .collect(),
        network: manifest.network,
        programs: manifest.programs,
        page: None,
    })
}

/// The listing of a `.hexa-page` file to be downloaded from `url`.
pub fn page_for(page: &Path, url: &str) -> Result<CatalogPage> {
    anyhow::ensure!(url.starts_with("https://"), "the page's URL must be https");
    let bytes = std::fs::read(page).with_context(|| format!("reading {}", page.display()))?;
    anyhow::ensure!(bytes.len() <= PAGE_MAX, "the page is over 8 MB");
    Ok(CatalogPage {
        url: url.to_string(),
        sha256: sha256_hex(&bytes),
        size: bytes.len() as u64,
    })
}

fn read_entry(zip: &mut zip::ZipArchive<std::io::Cursor<&Vec<u8>>>, name: &str) -> Result<Vec<u8>> {
    let mut file = zip
        .by_name(name)
        .with_context(|| format!("the package has no {name}"))?;
    let mut out = Vec::new();
    file.read_to_end(&mut out)?;
    Ok(out)
}

/// Adds `package`, with its `page` file and URL when it has one, to the index at `index` (made if missing) and signs it
/// with `secret`. An existing index must carry a valid signature by the
/// same key. Returns the path of the signature.
pub fn add_to_index(
    index: &Path,
    package: &Path,
    url: &str,
    page: Option<(&Path, &str)>,
    secret: &str,
) -> Result<PathBuf> {
    let sig_path = PathBuf::from(format!("{}.sig", index.display()));
    let key = public_key(secret)?;
    let mut current = if index.exists() {
        let json = std::fs::read(index)?;
        let sig = std::fs::read_to_string(&sig_path)
            .with_context(|| format!("{} has no {}", index.display(), sig_path.display()))?;
        verify_index(&json, &sig, &key).context("the existing index")?
    } else {
        Index {
            format: 1,
            plugins: Vec::new(),
        }
    };
    let mut entry = entry_for(package, url)?;
    entry.page = page.map(|(file, url)| page_for(file, url)).transpose()?;
    if let Some(listed) = current.entry(&entry.id) {
        // A re-run of an old release must not take users back a version.
        anyhow::ensure!(
            !newer(&listed.version, &entry.version),
            "the index already lists {} {}, newer than {}",
            entry.id,
            listed.version,
            entry.version
        );
    }
    current.upsert(entry);
    let json = current.to_json()?;
    let sig = sign_index(&json, secret)?;
    std::fs::write(index, &json)?;
    std::fs::write(&sig_path, format!("{sig}\n"))?;
    Ok(sig_path)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn package(dir: &Path, version: &str) -> PathBuf {
        let file = dir.join(format!("p-{version}.hexa-plugin"));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("plugin.toml", options).unwrap();
        write!(
            zip,
            "id = \"dev.test.p\"\nname = \"P\"\nversion = \"{version}\"\napi = \"0.9\"\n"
        )
        .unwrap();
        zip.start_file("plugin.wasm", options).unwrap();
        zip.write_all(b"\0asm").unwrap();
        zip.finish().unwrap();
        file
    }

    #[test]
    fn keygen_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key");
        let public = keygen(&file).unwrap();
        let secret = std::fs::read_to_string(&file).unwrap();
        assert_eq!(public_key(&secret).unwrap(), public);
        assert!(keygen(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), secret);
    }

    #[test]
    fn index_grows_and_stays_signed() {
        let dir = tempfile::tempdir().unwrap();
        let secret = std::fs::read_to_string({
            let f = dir.path().join("key");
            keygen(&f).unwrap();
            f
        })
        .unwrap();
        let index = dir.path().join("index.json");
        let url = "https://example.com/p.hexa-plugin";
        add_to_index(&index, &package(dir.path(), "1.0.0"), url, None, &secret).unwrap();
        let sig = add_to_index(&index, &package(dir.path(), "1.1.0"), url, None, &secret).unwrap();
        let read = verify_index(
            &std::fs::read(&index).unwrap(),
            &std::fs::read_to_string(sig).unwrap(),
            &public_key(&secret).unwrap(),
        )
        .unwrap();
        assert_eq!(read.plugins.len(), 1);
        let entry = &read.plugins[0];
        assert_eq!(
            (entry.id.as_str(), entry.version.as_str()),
            ("dev.test.p", "1.1.0")
        );
        assert_eq!(entry.wasm_sha256, sha256_hex(b"\0asm"));
    }

    #[test]
    fn the_index_describes_the_plugin_and_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        keygen(&key).unwrap();
        let secret = std::fs::read_to_string(&key).unwrap();
        let file = dir.path().join("p.hexa-plugin");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("plugin.toml", options).unwrap();
        zip.write_all(
            b"id = \"dev.test.p\"\nname = \"P\"\nversion = \"1.0.0\"\napi = \"0.9\"\n\
              category = \"files\"\nicon = \"file\"\nprograms = [\"git\"]\n\
              [permissions]\nui = true\nprograms = true\n",
        )
        .unwrap();
        zip.start_file("plugin.wasm", options).unwrap();
        zip.write_all(b"\0asm").unwrap();
        zip.finish().unwrap();
        let page = dir.path().join("p.hexa-page");
        std::fs::write(&page, b"page").unwrap();
        let index = dir.path().join("index.json");
        let sig = add_to_index(
            &index,
            &file,
            "https://example.com/p",
            Some((&page, "https://example.com/page")),
            &secret,
        )
        .unwrap();
        let read = verify_index(
            &std::fs::read(&index).unwrap(),
            &std::fs::read_to_string(sig).unwrap(),
            &public_key(&secret).unwrap(),
        )
        .unwrap();
        let entry = &read.plugins[0];
        assert_eq!(
            (entry.category.as_str(), entry.icon.as_str()),
            ("files", "file")
        );
        assert_eq!(entry.programs, ["git"]);
        assert_eq!(entry.permissions, ["ui", "programs"]);
        let listed = entry.page.as_ref().unwrap();
        assert_eq!((listed.size, &listed.sha256), (4, &sha256_hex(b"page")));
    }

    #[test]
    fn a_tampered_index_is_not_extended() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        keygen(&key).unwrap();
        let secret = std::fs::read_to_string(&key).unwrap();
        let index = dir.path().join("index.json");
        let url = "https://example.com/p.hexa-plugin";
        add_to_index(&index, &package(dir.path(), "1.0.0"), url, None, &secret).unwrap();
        let text = std::fs::read_to_string(&index)
            .unwrap()
            .replace("1.0.0", "9.0.0");
        std::fs::write(&index, text).unwrap();
        assert!(add_to_index(&index, &package(dir.path(), "1.1.0"), url, None, &secret).is_err());
        assert!(entry_for(&package(dir.path(), "1.2.0"), "http://example.com/p").is_err());
    }

    #[test]
    fn an_older_release_never_replaces_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        keygen(&key).unwrap();
        let secret = std::fs::read_to_string(&key).unwrap();
        let index = dir.path().join("index.json");
        let url = "https://example.com/p.hexa-plugin";
        add_to_index(&index, &package(dir.path(), "1.2.0"), url, None, &secret).unwrap();
        let err =
            add_to_index(&index, &package(dir.path(), "1.1.0"), url, None, &secret).unwrap_err();
        assert!(
            err.to_string().contains("1.2.0, newer than 1.1.0"),
            "{err:#}"
        );
        add_to_index(&index, &package(dir.path(), "1.2.0"), url, None, &secret).unwrap();
    }
}
