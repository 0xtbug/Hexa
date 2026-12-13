//! `cargo hexa build`: the plugin built for wasm32-wasip2, copied to
//! `target/hexa/plugin.wasm` where Hexa and the test harness look for it.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result};

/// Where the built plugin goes.
pub fn output(dir: &Path) -> PathBuf {
    dir.join("target").join("hexa").join("plugin.wasm")
}

/// The crate's `[package] name`.
fn crate_name(dir: &Path) -> Result<String> {
    let text = std::fs::read_to_string(dir.join("Cargo.toml")).context("reading Cargo.toml")?;
    let cargo: toml::Table = text.parse().context("reading Cargo.toml")?;
    cargo
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .map(str::to_string)
        .context("Cargo.toml has no [package] name")
}

pub fn build(dir: &Path) -> Result<PathBuf> {
    let name = crate_name(dir)?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let result = Command::new(cargo)
        .current_dir(dir)
        .args(["build", "--release", "--target", "wasm32-wasip2"])
        .output()
        .context("running cargo build")?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        eprint!("{stderr}");
        if stderr.contains("wasm32-wasip2") && stderr.contains("target may not be installed") {
            anyhow::bail!("the WebAssembly target is missing: rustup target add wasm32-wasip2");
        }
        anyhow::bail!("cargo build failed");
    }
    let built = target_dir(dir)
        .join("wasm32-wasip2")
        .join("release")
        .join(format!("{}.wasm", name.replace('-', "_")));
    let out = output(dir);
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(&built, &out).with_context(|| format!("copying {}", built.display()))?;
    Ok(out)
}

/// The crate's target folder, honouring `CARGO_TARGET_DIR`.
fn target_dir(dir: &Path) -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) => {
            let target = PathBuf::from(target);
            if target.is_absolute() {
                target
            } else {
                dir.join(target)
            }
        }
        None => dir.join("target"),
    }
}
