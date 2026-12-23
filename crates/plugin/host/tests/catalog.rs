//! Installing and updating from the catalog through a real host, against a
//! fake download server and an index signed with a test key.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

mod common;

use std::collections::{BTreeSet, HashMap};
use std::io::Write as _;
use std::sync::Arc;

use common::{ID, Rig, rig};
use gpui_kit::{AppContext as _, TestAppContext};
use hexa_plugin_host::{
    CatalogEntry, CatalogPage, CatalogStatus, Downloader, Index, PageState, PluginHost,
    PluginHostEvent, public_key, sha256_hex, sign_index,
};

const SECRET: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
const INDEX: &str = "https://catalog.test/index.json";
const PACKAGE: &str = "https://catalog.test/events-1.1.0.hexa-plugin";

/// The rig's plugin packed again as version 1.1.0.
fn package(rig: &Rig) -> Vec<u8> {
    package_with(rig, "")
}

/// Version 1.1.0 with `top` added to the manifest.
fn package_with(rig: &Rig, top: &str) -> Vec<u8> {
    let source = rig.data.parent().unwrap().join("src");
    let manifest = std::fs::read_to_string(source.join("plugin.toml"))
        .unwrap()
        .replace(
            "version = \"1.0.0\"",
            &format!("version = \"1.1.0\"\n{top}"),
        );
    let mut bytes = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("plugin.toml", options).unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        zip.start_file("plugin.wasm", options).unwrap();
        zip.write_all(&std::fs::read(source.join("plugin.wasm")).unwrap())
            .unwrap();
        zip.finish().unwrap();
    }
    bytes
}

fn wasm_hash(rig: &Rig) -> String {
    let source = rig.data.parent().unwrap().join("src");
    sha256_hex(&std::fs::read(source.join("plugin.wasm")).unwrap())
}

/// A server with the signed index (listing `package` as it is, unless
/// `listed` says other bytes) and the package.
fn server(index_sig: Option<&str>, package: Vec<u8>, listed: &[u8], wasm: String) -> Downloader {
    let index = Index {
        format: 1,
        plugins: vec![CatalogEntry {
            id: ID.into(),
            name: "Events".into(),
            version: "1.1.0".into(),
            api: "0.9".into(),
            url: PACKAGE.into(),
            sha256: sha256_hex(listed),
            wasm_sha256: wasm,
            size: listed.len() as u64,
            ..CatalogEntry::default()
        }],
    };
    let json = index.to_json().unwrap();
    let sig = index_sig
        .map(str::to_string)
        .unwrap_or_else(|| sign_index(&json, SECRET).unwrap());
    let files: HashMap<String, Vec<u8>> = HashMap::from([
        (INDEX.to_string(), json),
        (format!("{INDEX}.sig"), sig.into_bytes()),
        (PACKAGE.to_string(), package),
    ]);
    Arc::new(move |url: &str, max: usize| {
        let body = files.get(url).cloned().ok_or("404")?;
        if body.len() > max {
            return Err("too big".into());
        }
        Ok(body)
    })
}

fn use_server(rig: &Rig, cx: &mut TestAppContext, server: Downloader) {
    let key = public_key(SECRET).unwrap();
    rig.host
        .update(cx, |host, _| host.set_catalog_source(INDEX, &key, server));
}

fn refresh(rig: &Rig, cx: &mut TestAppContext) {
    rig.host.update(cx, |host, cx| host.refresh_catalog(cx));
    for _ in 0..500 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        if rig.host.read_with(cx, |h, _| h.catalog().status().clone()) != CatalogStatus::Loading {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the catalog never finished loading");
}

#[gpui_kit::test]
fn update_from_the_catalog_is_verified(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let package = package(&rig);
    use_server(
        &rig,
        cx,
        server(None, package.clone(), &package, wasm_hash(&rig)),
    );
    refresh(&rig, cx);
    let (verified, update) = rig
        .host
        .read_with(cx, |h, _| (h.verified(ID), h.update_for(ID)));
    assert!(!verified, "1.0.0 isn't the listed build");
    assert_eq!(update.unwrap().version, "1.1.0");

    rig.host
        .update(cx, |host, cx| host.download_from_catalog(ID, cx))
        .unwrap();
    let PluginHostEvent::PackageReady { id, path } =
        rig.wait_for(cx, |e| matches!(e, PluginHostEvent::PackageReady { .. }))
    else {
        unreachable!()
    };
    assert_eq!(id, ID);
    assert_eq!(std::fs::read(&path).unwrap(), package);
    rig.host.update(cx, |host, cx| {
        let pending = host.prepare_install(&path).unwrap();
        assert!(host.catalog_vouches(&pending));
        host.commit_install(pending, BTreeSet::new(), cx).unwrap();
        assert!(host.verified(ID));
        assert!(host.update_for(ID).is_none());
    });
}

#[gpui_kit::test]
fn a_package_that_differs_is_refused(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let package = package(&rig);
    let mut other = package.clone();
    other.push(0);
    use_server(&rig, cx, server(None, package, &other, wasm_hash(&rig)));
    refresh(&rig, cx);
    rig.host
        .update(cx, |host, cx| host.download_from_catalog(ID, cx))
        .unwrap();
    rig.wait_note(cx, "doesn't match the catalog");
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::PackageReady { .. })));
}

#[gpui_kit::test]
fn an_unsigned_index_is_not_used(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let package = package(&rig);
    let forged = sign_index(b"something else", SECRET).unwrap();
    use_server(
        &rig,
        cx,
        server(Some(&forged), package.clone(), &package, wasm_hash(&rig)),
    );
    refresh(&rig, cx);
    let (status, has_index) = rig.host.read_with(cx, |h, _| {
        (h.catalog().status().clone(), h.catalog().index().is_some())
    });
    assert!(
        matches!(&status, CatalogStatus::Failed(why) if why.contains("signature")),
        "{status:?}"
    );
    assert!(!has_index);
    assert!(
        rig.host
            .update(cx, |host, cx| host.download_from_catalog(ID, cx))
            .is_err()
    );
}

#[gpui_kit::test]
fn the_cached_index_works_offline(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let package = package(&rig);
    use_server(
        &rig,
        cx,
        server(None, package.clone(), &package, wasm_hash(&rig)),
    );
    refresh(&rig, cx);
    let offline: Downloader = Arc::new(|_: &str, _: usize| Err("offline".to_string()));
    let store = rig.store.clone();
    let data = rig.data.clone();
    let again = cx.new(|cx| PluginHost::new(store, data, cx));
    let key = public_key(SECRET).unwrap();
    again.update(cx, |host, _| host.set_catalog_source(INDEX, &key, offline));
    let listed = again.read_with(cx, |h, _| h.catalog().index().map(|i| i.plugins.len()));
    assert_eq!(listed, Some(1));
}

/// Marks the installed 1.0.0 as the catalog's, as installing it from there
/// does.
fn from_catalog(rig: &Rig) {
    rig.store
        .set_setting(&format!("plugins.from_catalog.{ID}"), Some("1"))
        .unwrap();
}

fn version(rig: &Rig, cx: &mut TestAppContext) -> (String, bool) {
    rig.host.read_with(cx, |h, _| {
        let p = h.installed().iter().find(|p| p.manifest.id == ID).unwrap();
        (p.manifest.version.clone(), p.record.enabled)
    })
}

/// Lets downloads finish until `done`, or for a while when it never is.
fn settle(rig: &Rig, cx: &mut TestAppContext, done: impl Fn(&PluginHost) -> bool) -> bool {
    for _ in 0..100 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        if rig.host.read_with(cx, |h, _| done(h)) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

#[gpui_kit::test]
fn an_update_installs_itself_at_the_next_start(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let package = package(&rig);
    from_catalog(&rig);
    rig.host
        .update(cx, |host, cx| host.set_enabled(ID, false, cx))
        .unwrap();
    use_server(
        &rig,
        cx,
        server(None, package.clone(), &package, wasm_hash(&rig)),
    );
    refresh(&rig, cx);
    assert!(settle(&rig, cx, |h| h.update_kept(ID)));
    assert_eq!(
        version(&rig, cx).0,
        "1.0.0",
        "nothing changes while it runs"
    );
    assert!(!rig.saw(|e| matches!(e, PluginHostEvent::PackageReady { .. })));

    let granted = rig.store.plugins().unwrap()[0].granted.clone();
    rig.host.update(cx, |host, cx| host.install_updates(cx));
    assert_eq!(version(&rig, cx), ("1.1.0".into(), false), "off stays off");
    assert_eq!(rig.store.plugins().unwrap()[0].granted, granted);
    assert!(rig.host.read_with(cx, |h, _| h.verified(ID)));
    rig.wait_note(cx, "Plugins updated: Events 1.1.0");
}

#[gpui_kit::test]
fn an_update_that_wants_more_waits_for_the_user(cx: &mut TestAppContext) {
    for more in [
        "programs = [\"git\"]\n[permissions]\nprograms = true\n",
        "[permissions]\n\"remote.exec\" = true\n",
    ] {
        let rig = rig(cx);
        // The rig's manifest has its own [permissions]; join the two.
        let (top, permission) = more.split_once("[permissions]\n").unwrap();
        let package = {
            let source = rig.data.parent().unwrap().join("src/plugin.toml");
            let text = std::fs::read_to_string(&source).unwrap();
            std::fs::write(&source, format!("{text}{permission}")).unwrap();
            package_with(&rig, top)
        };
        from_catalog(&rig);
        use_server(
            &rig,
            cx,
            server(None, package.clone(), &package, wasm_hash(&rig)),
        );
        refresh(&rig, cx);
        rig.wait_note(cx, "asks for more permissions");
        rig.host.update(cx, |host, cx| {
            assert!(!host.update_kept(ID));
            host.install_updates(cx);
        });
        assert_eq!(version(&rig, cx).0, "1.0.0");
        assert!(rig.host.read_with(cx, |h, _| h.update_for(ID).is_some()));
    }
}

#[gpui_kit::test]
fn only_catalog_plugins_update_and_only_when_on(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let package = package(&rig);
    use_server(
        &rig,
        cx,
        server(None, package.clone(), &package, wasm_hash(&rig)),
    );
    refresh(&rig, cx);
    assert!(!settle(&rig, cx, |h| h.update_kept(ID)), "from a file");
    from_catalog(&rig);
    rig.store.set_auto_update_plugins(false).unwrap();
    refresh(&rig, cx);
    assert!(!settle(&rig, cx, |h| h.update_kept(ID)), "turned off");

    // Turning it on fetches; turning it off again keeps the old version.
    rig.host
        .update(cx, |host, cx| host.set_auto_update(true, cx))
        .unwrap();
    assert!(settle(&rig, cx, |h| h.update_kept(ID)));
    rig.store.set_auto_update_plugins(false).unwrap();
    rig.host.update(cx, |host, cx| host.install_updates(cx));
    assert_eq!(version(&rig, cx).0, "1.0.0");
}

fn page(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
    for (name, content) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
    bytes
}

/// The page of a plugin whose page file is `bytes`, listed as `listed`.
fn load_page(cx: &mut TestAppContext, bytes: Vec<u8>, listed: &[u8]) -> PageState {
    const PAGE: &str = "https://catalog.test/page";
    let rig = rig(cx);
    let index = Index {
        format: 1,
        plugins: vec![CatalogEntry {
            id: "dev.test.other".into(),
            version: "1.0.0".into(),
            api: "0.9".into(),
            url: PACKAGE.into(),
            sha256: "a".repeat(64),
            wasm_sha256: "b".repeat(64),
            page: Some(CatalogPage {
                url: PAGE.into(),
                sha256: sha256_hex(listed),
                size: listed.len() as u64,
            }),
            ..CatalogEntry::default()
        }],
    };
    let json = index.to_json().unwrap();
    let sig = sign_index(&json, SECRET).unwrap();
    let files: HashMap<String, Vec<u8>> = HashMap::from([
        (INDEX.to_string(), json),
        (format!("{INDEX}.sig"), sig.into_bytes()),
        (PAGE.to_string(), bytes),
    ]);
    use_server(
        &rig,
        cx,
        Arc::new(move |url: &str, _| files.get(url).cloned().ok_or("404".into())),
    );
    refresh(&rig, cx);
    rig.host
        .update(cx, |host, cx| host.load_page("dev.test.other", cx));
    let ended =
        |h: &PluginHost| !matches!(h.catalog().page("dev.test.other"), Some(PageState::Loading));
    assert!(settle(&rig, cx, ended));
    let state = rig
        .host
        .read_with(cx, |h, _| h.catalog().page("dev.test.other").cloned())
        .unwrap();
    if let PageState::Ready(files) = &state {
        assert!(files.screenshots.iter().all(|p| p.is_file()));
    }
    state
}

#[gpui_kit::test]
fn a_page_shows_its_text_and_pictures(cx: &mut TestAppContext) {
    let bytes = page(&[
        ("README.md", b"# Other"),
        ("screenshots/2.png", b"two"),
        ("screenshots/1.png", b"one"),
    ]);
    let PageState::Ready(files) = load_page(cx, bytes.clone(), &bytes) else {
        panic!("the page didn't load");
    };
    assert_eq!(
        (files.readme.as_str(), files.changelog.as_str()),
        ("# Other", "")
    );
    let names: Vec<_> = files
        .screenshots
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(names, ["1.png", "2.png"]);
}

#[gpui_kit::test]
fn a_page_with_anything_else_is_refused(cx: &mut TestAppContext) {
    let odd = page(&[("README.md", b"x"), ("../evil.txt", b"x")]);
    assert!(matches!(
        load_page(cx, odd.clone(), &odd),
        PageState::Failed(_)
    ));
    let good = page(&[("README.md", b"x")]);
    let state = load_page(cx, good, &page(&[("README.md", b"y")]));
    assert!(matches!(state, PageState::Failed(why) if why.contains("doesn't match")));
}
