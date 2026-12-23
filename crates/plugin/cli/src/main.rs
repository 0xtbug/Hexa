//! `cargo hexa`: make, check, build, pack and live-reload Hexa plugins.

mod build;
mod catalog;
mod check;
mod dev;
mod new;
mod pack;

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context as _, Result};

/// The environment variable holding an author's secret key, for `pack`.
const AUTHOR_KEY_ENV: &str = "HEXA_AUTHOR_KEY";

const USAGE: &str = "\
cargo hexa: make and build Hexa plugins

Usage:
  cargo hexa new <name> [--id <id>]   make a plugin from the template
  cargo hexa check                    list every problem in plugin.toml
  cargo hexa build                    build target/hexa/plugin.wasm
  cargo hexa pack [--key <file>]      build, then write <id>-<version>.hexa-plugin,
                                      signed with your author key (or $HEXA_AUTHOR_KEY)
                                      and its catalog page, <id>-<version>.hexa-page
  cargo hexa keygen <file>            write a new signing key, print its public key
  cargo hexa dev                      rebuild on every save, for Hexa's development mode

For the catalog's release workflow:
  cargo hexa index <index.json> <package> <url> [<page> <page url>]
                                      add a package, and its page, to the index and sign it with $HEXA_CATALOG_KEY";

fn main() -> ExitCode {
    // Run as `cargo hexa ...`, cargo passes "hexa" first.
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("hexa") {
        args.remove(0);
    }
    match run(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode> {
    let here = Path::new(".");
    match args.first().map(String::as_str) {
        Some("new") => {
            let Some(name) = args.get(1) else {
                anyhow::bail!("usage: cargo hexa new <name> [--id <id>]");
            };
            let id = match args.get(2).map(String::as_str) {
                Some("--id") => Some(
                    args.get(3)
                        .map(String::as_str)
                        .ok_or_else(|| anyhow::anyhow!("--id needs a value"))?,
                ),
                Some(other) => anyhow::bail!("unknown option {other}"),
                None => None,
            };
            let dir = new::new_plugin(here, name, id)?;
            println!("made {}", dir.display());
            println!("next: cd {name} && cargo hexa build && cargo test");
            Ok(ExitCode::SUCCESS)
        }
        Some("check") => {
            let report = check::check(here);
            for warning in &report.warnings {
                println!("warning: {warning}");
            }
            for problem in &report.problems {
                println!("error: {problem}");
            }
            if report.problems.is_empty() {
                println!("plugin.toml is fine");
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::FAILURE)
            }
        }
        Some("build") => {
            let out = build::build(here)?;
            println!("built {}", out.display());
            Ok(ExitCode::SUCCESS)
        }
        Some("pack") => {
            // The author key: `--key <file>`, or its contents in
            // $HEXA_AUTHOR_KEY (for CI).
            let secret = match args.iter().position(|a| a == "--key") {
                Some(ix) => {
                    let Some(file) = args.get(ix + 1) else {
                        anyhow::bail!("usage: cargo hexa pack [--key <file>]");
                    };
                    Some(zeroize::Zeroizing::new(
                        std::fs::read_to_string(file)
                            .with_context(|| format!("reading the key {file}"))?,
                    ))
                }
                None => std::env::var(AUTHOR_KEY_ENV)
                    .ok()
                    .map(zeroize::Zeroizing::new),
            };
            build::build(here)?;
            let out = pack::pack(
                here,
                hexa_plugin_runtime::PLUGIN_SIZE_LIMIT,
                secret.as_deref().map(String::as_str),
            )?;
            println!("packed {}", out.display());
            if let Some(page) = pack::pack_page(here)? {
                println!("packed {}", page.display());
            }
            if let Some(secret) = &secret {
                let key = hexa_plugin_runtime::public_key(secret)?;
                println!(
                    "signed with the author key {}",
                    hexa_plugin_runtime::key_fingerprint(&key)
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Some("keygen") => {
            let Some(file) = args.get(1) else {
                anyhow::bail!("usage: cargo hexa keygen <file>");
            };
            let public = catalog::keygen(Path::new(file))?;
            println!("wrote the secret key to {file}; keep it secret");
            println!("public key: {public}");
            Ok(ExitCode::SUCCESS)
        }
        Some("index") => {
            let (Some(index), Some(package), Some(url)) = (args.get(1), args.get(2), args.get(3))
            else {
                anyhow::bail!(
                    "usage: cargo hexa index <index.json> <package> <url> [<page> <page url>]"
                );
            };
            let page = match (args.get(4), args.get(5)) {
                (Some(page), Some(url)) => Some((Path::new(page.as_str()), url.as_str())),
                (None, _) => None,
                (Some(_), None) => anyhow::bail!("the page needs its URL too"),
            };
            let secret =
                zeroize::Zeroizing::new(std::env::var(catalog::KEY_VAR).map_err(|_| {
                    anyhow::anyhow!("set {} to the catalog's secret key", catalog::KEY_VAR)
                })?);
            let sig =
                catalog::add_to_index(Path::new(index), Path::new(package), url, page, &secret)?;
            println!("signed {index} ({})", sig.display());
            Ok(ExitCode::SUCCESS)
        }
        Some("dev") => {
            dev::watch(here)?;
            Ok(ExitCode::SUCCESS)
        }
        Some("help" | "--help" | "-h") | None => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        Some(other) => {
            eprintln!("unknown command {other}\n\n{USAGE}");
            Ok(ExitCode::FAILURE)
        }
    }
}
