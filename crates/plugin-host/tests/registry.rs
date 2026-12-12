//! Installing plugins from folders and `.hexa-plugin` files, and finding
//! them again on the next start.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use hexa_plugin_host::{Permission, Registry, dev_wasm};
use hexa_store::Store;

fn hello_wasm() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plugin-runtime/tests/fixtures/hello.wasm")
}

/// A plugin folder with the given version and permissions.
fn source(root: &Path, version: &str, permissions: &[&str]) -> PathBuf {
    let dir = root.join(format!("src-{version}-{}", permissions.join("-")));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let perms: String = permissions
        .iter()
        .map(|p| format!("{p} = true\n"))
        .collect();
    std::fs::write(
        dir.join("plugin.toml"),
        format!(
            "id = \"dev.test.hello\"\nname = \"Hello\"\nversion = \"{version}\"\napi = \"0.6\"\n\n[permissions]\n{perms}"
        ),
    )
    .unwrap();
    std::fs::copy(hello_wasm(), dir.join("plugin.wasm")).unwrap();
    std::fs::write(dir.join("assets/readme.txt"), "hi").unwrap();
    dir
}

fn all(p: &[Permission]) -> BTreeSet<Permission> {
    p.iter().copied().collect()
}

#[test]
fn install_from_folder_then_scan_finds_it() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry
        .prepare_install(&source(tmp.path(), "1.0.0", &["commands"]))
        .unwrap();
    assert_eq!(pending.manifest.id, "dev.test.hello");
    assert_eq!(pending.needs_approval, all(&[Permission::Commands]));
    registry
        .commit_install(pending, all(&[Permission::Commands]), &store)
        .unwrap();

    let plugin_dir = tmp.path().join("data/plugins/dev.test.hello");
    assert!(plugin_dir.join("plugin.wasm").exists());
    assert!(plugin_dir.join("assets/readme.txt").exists());

    let mut again = Registry::new(tmp.path().join("data"));
    assert!(again.scan(&store).is_empty());
    let installed = again.installed();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].manifest.version, "1.0.0");
    assert!(installed[0].record.enabled);
    assert_eq!(installed[0].record.granted, vec!["commands".to_string()]);
    assert_eq!(installed[0].record.wasm_hash.len(), 64);
    assert!(
        !tmp.path()
            .join("data/plugins/.staging")
            .read_dir()
            .unwrap()
            .any(|_| true)
    );
}

#[test]
fn reinstall_newer_version_replaces() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    for version in ["1.0.0", "1.1.0"] {
        let pending = registry
            .prepare_install(&source(tmp.path(), version, &["commands"]))
            .unwrap();
        registry
            .commit_install(pending, all(&[Permission::Commands]), &store)
            .unwrap();
    }
    assert_eq!(registry.installed().len(), 1);
    assert_eq!(registry.installed()[0].manifest.version, "1.1.0");
    assert_eq!(store.plugins().unwrap()[0].version, "1.1.0");
}

#[test]
fn reinstall_with_more_permissions_needs_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry
        .prepare_install(&source(tmp.path(), "1.0.0", &["commands"]))
        .unwrap();
    registry
        .commit_install(pending, all(&[Permission::Commands]), &store)
        .unwrap();
    let pending = registry
        .prepare_install(&source(tmp.path(), "2.0.0", &["commands", "decorations"]))
        .unwrap();
    assert_eq!(pending.needs_approval, all(&[Permission::Decorations]));
}

#[test]
fn remove_deletes_folder_and_records() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry
        .prepare_install(&source(tmp.path(), "1.0.0", &[]))
        .unwrap();
    registry
        .commit_install(pending, BTreeSet::new(), &store)
        .unwrap();
    store
        .set_plugin_kv("dev.test.hello", "k", Some("v"))
        .unwrap();
    registry.remove("dev.test.hello", &store).unwrap();
    assert!(registry.installed().is_empty());
    assert!(!tmp.path().join("data/plugins/dev.test.hello").exists());
    assert!(store.plugins().unwrap().is_empty());
    assert!(store.plugin_kv("dev.test.hello").unwrap().is_empty());
}

#[test]
fn set_enabled_is_stored() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry
        .prepare_install(&source(tmp.path(), "1.0.0", &[]))
        .unwrap();
    registry
        .commit_install(pending, BTreeSet::new(), &store)
        .unwrap();
    registry
        .set_enabled("dev.test.hello", false, &store)
        .unwrap();
    assert!(!registry.installed()[0].record.enabled);
    assert!(!store.plugins().unwrap()[0].enabled);
}

#[test]
fn scan_reports_broken_manifest_and_keeps_others() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry
        .prepare_install(&source(tmp.path(), "1.0.0", &[]))
        .unwrap();
    registry
        .commit_install(pending, BTreeSet::new(), &store)
        .unwrap();
    let broken = tmp.path().join("data/plugins/broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("plugin.toml"), "not toml [").unwrap();

    let mut again = Registry::new(tmp.path().join("data"));
    let problems = again.scan(&store);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, broken);
    assert_eq!(again.installed().len(), 1);
}

#[test]
fn install_from_hexa_plugin_file() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let src = source(tmp.path(), "1.0.0", &["commands"]);
    let file = tmp.path().join("hello.hexa-plugin");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for name in ["plugin.toml", "plugin.wasm", "assets/readme.txt"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(&std::fs::read(src.join(name)).unwrap())
            .unwrap();
    }
    zip.finish().unwrap();

    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry.prepare_install(&file).unwrap();
    registry
        .commit_install(pending, all(&[Permission::Commands]), &store)
        .unwrap();
    assert!(
        tmp.path()
            .join("data/plugins/dev.test.hello/assets/readme.txt")
            .exists()
    );
}

#[test]
fn install_rejects_zip_slip() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("evil.hexa-plugin");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for name in ["../../evil.txt", "/abs.txt"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(b"x").unwrap();
    }
    zip.finish().unwrap();

    let registry = Registry::new(tmp.path().join("data"));
    assert!(registry.prepare_install(&file).is_err());
    assert!(!tmp.path().join("evil.txt").exists());
    assert!(!tmp.path().join("data/evil.txt").exists());
    assert!(!Path::new("/abs.txt").exists());
}

#[test]
fn install_refuses_wrong_api() {
    let tmp = tempfile::tempdir().unwrap();
    let src = source(tmp.path(), "1.0.0", &[]);
    let manifest = std::fs::read_to_string(src.join("plugin.toml"))
        .unwrap()
        .replace("api = \"0.6\"", "api = \"9.0\"");
    std::fs::write(src.join("plugin.toml"), manifest).unwrap();
    let registry = Registry::new(tmp.path().join("data"));
    let err = format!("{:#}", registry.prepare_install(&src).unwrap_err());
    assert!(
        err.contains("built for plugin API 9.0, this Hexa supports 0.6"),
        "{err}"
    );
}

#[test]
fn install_needs_plugin_wasm() {
    let tmp = tempfile::tempdir().unwrap();
    let src = source(tmp.path(), "1.0.0", &[]);
    std::fs::remove_file(src.join("plugin.wasm")).unwrap();
    let registry = Registry::new(tmp.path().join("data"));
    assert!(registry.prepare_install(&src).is_err());
}

/// A plugin folder copied in by hand, with no store record yet.
fn copied_in(tmp: &Path) -> PathBuf {
    let src = source(tmp, "1.0.0", &["commands", "decorations"]);
    let dir = tmp.join("data/plugins/dev.test.hello");
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::fs::rename(src, &dir).unwrap();
    dir
}

#[test]
fn enabling_unrecorded_plugin_saves_record() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    copied_in(tmp.path());
    let mut registry = Registry::new(tmp.path().join("data"));
    assert!(registry.scan(&store).is_empty());
    assert!(!registry.installed()[0].record.enabled);
    registry
        .set_enabled("dev.test.hello", true, &store)
        .unwrap();
    let records = store.plugins().unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].enabled);
    assert_eq!(records[0].wasm_hash.len(), 64);
}

#[test]
fn grant_adds_only_wanted_permissions() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    copied_in(tmp.path());
    let mut registry = Registry::new(tmp.path().join("data"));
    registry.scan(&store);
    assert_eq!(
        registry.ungranted("dev.test.hello"),
        all(&[Permission::Decorations])
    );
    registry
        .grant(
            "dev.test.hello",
            all(&[Permission::Decorations, Permission::Storage]),
            &store,
        )
        .unwrap();
    assert!(registry.ungranted("dev.test.hello").is_empty());
    let granted = &store.plugins().unwrap()[0].granted;
    assert_eq!(
        granted,
        &vec!["commands".to_string(), "decorations".to_string()]
    );
}

/// A development folder for `dev.test.hello`, built into `target/hexa`.
fn dev_folder(root: &Path, version: &str) -> PathBuf {
    let dir = root.join(format!("dev-{version}"));
    std::fs::create_dir_all(dir.join("target/hexa")).unwrap();
    std::fs::write(
        dir.join("plugin.toml"),
        format!(
            "id = \"dev.test.hello\"\nname = \"Hello dev\"\nversion = \"{version}\"\napi = \"0.6\"\n\n[permissions]\ncommands = true\n"
        ),
    )
    .unwrap();
    std::fs::copy(hello_wasm(), dir.join("target/hexa/plugin.wasm")).unwrap();
    dir
}

#[test]
fn dev_plugin_shadows_installed_without_touching_it() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry
        .prepare_install(&source(tmp.path(), "1.0.0", &["commands"]))
        .unwrap();
    registry
        .commit_install(pending, all(&[Permission::Commands]), &store)
        .unwrap();
    let record = store.plugins().unwrap();

    let dev = dev_folder(tmp.path(), "2.0.0-dev");
    assert_eq!(registry.add_dev(&dev, &store).unwrap(), "dev.test.hello");
    assert!(registry.scan(&store).is_empty());
    let plugin = registry.get("dev.test.hello").unwrap();
    assert!(plugin.dev);
    assert_eq!(plugin.dir, dev);
    assert_eq!(plugin.wasm, dev.join("target/hexa/plugin.wasm"));
    assert_eq!(plugin.manifest.version, "2.0.0-dev");
    assert_eq!(registry.installed().len(), 1);
    // The installed copy and its record are as they were.
    assert!(
        tmp.path()
            .join("data/plugins/dev.test.hello/plugin.wasm")
            .exists()
    );
    assert_eq!(store.plugins().unwrap(), record);

    registry.remove_dev("dev.test.hello", &store).unwrap();
    assert!(registry.scan(&store).is_empty());
    let plugin = registry.get("dev.test.hello").unwrap();
    assert!(!plugin.dev);
    assert_eq!(plugin.manifest.version, "1.0.0");
}

#[test]
fn missing_dev_folder_is_a_problem_not_a_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let dev = dev_folder(tmp.path(), "1.0.0");
    registry.add_dev(&dev, &store).unwrap();
    std::fs::remove_dir_all(&dev).unwrap();
    let problems = registry.scan(&store);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, dev);
    assert!(registry.installed().is_empty());
}

#[test]
fn dev_folder_without_build_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let dev = dev_folder(tmp.path(), "1.0.0");
    std::fs::remove_dir_all(dev.join("target")).unwrap();
    let err = registry.add_dev(&dev, &store).unwrap_err();
    assert!(format!("{err:#}").contains("plugin.wasm"), "{err:#}");
}

#[test]
fn dev_wasm_prefers_target_hexa() {
    let tmp = tempfile::tempdir().unwrap();
    let dev = dev_folder(tmp.path(), "1.0.0");
    assert_eq!(dev_wasm(&dev), Some(dev.join("target/hexa/plugin.wasm")));
    std::fs::copy(hello_wasm(), dev.join("plugin.wasm")).unwrap();
    assert_eq!(dev_wasm(&dev), Some(dev.join("target/hexa/plugin.wasm")));
    std::fs::remove_dir_all(dev.join("target")).unwrap();
    assert_eq!(dev_wasm(&dev), Some(dev.join("plugin.wasm")));
    std::fs::remove_file(dev.join("plugin.wasm")).unwrap();
    assert_eq!(dev_wasm(&dev), None);
}

const AUTHOR: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
const STRANGER: &str = "ICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICA=";

/// `source` with a `plugin.sig` by `secret` over its files.
fn signed_source(root: &Path, version: &str, secret: &str) -> PathBuf {
    let dir = source(root, version, &["commands"]);
    let dir = {
        let to = root.join(format!("signed-{version}-{}", &secret[..4]));
        std::fs::rename(&dir, &to).unwrap();
        to
    };
    let files = hexa_plugin_host::folder_files(&dir).unwrap();
    let sig = hexa_plugin_host::sign_package("dev.test.hello", version, &files, secret).unwrap();
    std::fs::write(dir.join(hexa_plugin_host::SIGNATURE_FILE), sig).unwrap();
    dir
}

fn install(registry: &mut Registry, store: &Store, source: &Path) -> anyhow::Result<()> {
    let pending = registry.prepare_install(source)?;
    registry.commit_install(pending, all(&[Permission::Commands]), store)
}

#[test]
fn a_signed_package_remembers_its_author() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    let pending = registry
        .prepare_install(&signed_source(tmp.path(), "1.0.0", AUTHOR))
        .unwrap();
    let key = hexa_plugin_host::public_key(AUTHOR).unwrap();
    assert_eq!(pending.author_key.as_deref(), Some(key.as_str()));
    assert!(!pending.same_author, "nothing installed yet");
    registry
        .commit_install(pending, all(&[Permission::Commands]), &store)
        .unwrap();
    assert_eq!(store.plugins().unwrap()[0].author_key, Some(key.clone()));

    let update = registry
        .prepare_install(&signed_source(tmp.path(), "1.1.0", AUTHOR))
        .unwrap();
    assert!(update.same_author);
    update.discard();
}

#[test]
fn an_update_by_another_key_or_unsigned_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    install(
        &mut registry,
        &store,
        &signed_source(tmp.path(), "1.0.0", AUTHOR),
    )
    .unwrap();
    for source in [
        signed_source(tmp.path(), "1.1.0", STRANGER),
        source(tmp.path(), "1.2.0", &["commands"]),
    ] {
        let err = format!("{:#}", registry.prepare_install(&source).err().unwrap());
        assert!(err.contains("remove the plugin"), "{err}");
    }
    assert_eq!(registry.installed()[0].manifest.version, "1.0.0");
}

#[test]
fn a_tampered_package_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let registry = Registry::new(tmp.path().join("data"));
    let dir = signed_source(tmp.path(), "1.0.0", AUTHOR);
    std::fs::write(dir.join("assets/readme.txt"), "changed").unwrap();
    let err = format!("{:#}", registry.prepare_install(&dir).err().unwrap());
    assert!(err.contains("signature"), "{err}");
}

#[test]
fn an_unsigned_plugin_can_start_signing() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut registry = Registry::new(tmp.path().join("data"));
    install(
        &mut registry,
        &store,
        &source(tmp.path(), "1.0.0", &["commands"]),
    )
    .unwrap();
    assert_eq!(store.plugins().unwrap()[0].author_key, None);
    install(
        &mut registry,
        &store,
        &signed_source(tmp.path(), "1.1.0", AUTHOR),
    )
    .unwrap();
    assert!(store.plugins().unwrap()[0].author_key.is_some());
}
