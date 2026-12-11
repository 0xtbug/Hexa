# Rebuilds the test plugins in crates/plugin-runtime/tests/fixtures and copies
# each .wasm next to its folder. Needs: rustup target add wasm32-wasip2
# snow-cat.wasm has no folder here: it is the Hexa-plugins examples/snow-cat
# build, copied in by hand when that example changes.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$fixtures = Join-Path $root "crates/plugin-runtime/tests/fixtures"
$target = Join-Path $root "target/plugin-fixtures"
foreach ($dir in Get-ChildItem $fixtures -Directory) {
    cargo build --quiet --release --target wasm32-wasip2 `
        --manifest-path (Join-Path $dir.FullName "Cargo.toml") --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw "building $($dir.Name) failed" }
    $wasm = "fixture_" + ($dir.Name -replace "-", "_") + ".wasm"
    Copy-Item (Join-Path $target "wasm32-wasip2/release/$wasm") (Join-Path $fixtures "$($dir.Name).wasm")
}
