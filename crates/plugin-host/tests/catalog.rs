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
    CatalogEntry, CatalogStatus, Downloader, Index, PluginHost, PluginHostEvent, public_key,
    sha256_hex, sign_index,
};

const SECRET: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
const INDEX: &str = "https://catalog.test/index.json";
const PACKAGE: &str = "https://catalog.test/events-1.1.0.hexa-plugin";

/// The rig's plugin packed again as version 1.1.0.
fn package(rig: &Rig) -> Vec<u8> {
    let source = rig.data.parent().unwrap().join("src");
    let manifest = std::fs::read_to_string(source.join("plugin.toml"))
        .unwrap()
        .replace("version = \"1.0.0\"", "version = \"1.1.0\"");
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
            api: "0.5".into(),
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
