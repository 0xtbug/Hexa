# Rebuilds the 0.2 test plugins in crates/plugin-runtime/tests/fixtures and
# copies each .wasm next to its folder. Needs: rustup target add wasm32-wasip2
# The 0.1 fixtures (and snow-cat.wasm) are frozen: their committed .wasm files
# prove 0.1 plugins keep loading, so they are never rebuilt.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$fixtures = Join-Path $root "crates/plugin-runtime/tests/fixtures"
$target = Join-Path $root "target/plugin-fixtures"
$frozen = @("hello", "hog", "panic", "spin")
foreach ($dir in Get-ChildItem $fixtures -Directory) {
    if ($frozen -contains $dir.Name) { continue }
    cargo build --quiet --release --target wasm32-wasip2 `
        --manifest-path (Join-Path $dir.FullName "Cargo.toml") --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw "building $($dir.Name) failed" }
    $wasm = "fixture_" + ($dir.Name -replace "-", "_") + ".wasm"
    Copy-Item (Join-Path $target "wasm32-wasip2/release/$wasm") (Join-Path $fixtures "$($dir.Name).wasm")
}
