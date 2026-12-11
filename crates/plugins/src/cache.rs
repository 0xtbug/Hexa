//! Compiled plugins kept on disk, so a plugin is compiled once rather than
//! on every start.

use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use sha2::{Digest as _, Sha256};
use wasmtime::component::Component;

/// The cache file for these wasm bytes on this engine: the name holds the
/// bytes' hash and the engine's compatibility hash, so a new wasmtime or
/// different settings never load an old file.
fn cache_file(engine: &wasmtime::Engine, cache_dir: &Path, wasm_hash: &str) -> PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut hasher);
    cache_dir.join(format!("{wasm_hash}-{:016x}.cwasm", hasher.finish()))
}

/// SHA-256 of the bytes, as lowercase hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn load(
    engine: &wasmtime::Engine,
    wasm: &Path,
    cache_dir: &Path,
) -> Result<(Component, String)> {
    let bytes = std::fs::read(wasm).with_context(|| format!("reading {}", wasm.display()))?;
    let hash = sha256_hex(&bytes);
    let file = cache_file(engine, cache_dir, &hash);
    if file.exists() {
        // SAFETY: only Hexa writes this folder, and the file name carries
        // the hash of the source and of the engine settings, so it holds
        // what `Component::serialize` wrote for exactly this plugin and
        // engine. A damaged file fails to deserialize and is rebuilt below.
        if let Ok(component) = unsafe { Component::deserialize_file(engine, &file) } {
            return Ok((component, hash));
        }
    }
    let component = Component::new(engine, &bytes)
        .map_err(|e| anyhow::anyhow!("compiling {}: {e}", wasm.display()))?;
    // The cache only saves time; a plugin still runs if it can't be written.
    let _ = write(&component, &file);
    Ok((component, hash))
}

/// Writes through a temporary file so a crash never leaves half a file.
fn write(component: &Component, file: &Path) -> Result<()> {
    let dir = file.parent().context("cache file has no folder")?;
    std::fs::create_dir_all(dir)?;
    let bytes = component.serialize().map_err(|e| anyhow::anyhow!("{e}"))?;
    let temp = file.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, file)?;
    Ok(())
}
