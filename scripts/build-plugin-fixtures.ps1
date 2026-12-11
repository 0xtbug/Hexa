# Rebuilds the test plugins in crates/plugin-runtime/tests/fixtures and copies each
# .wasm next to its folder. Needs: rustup target add wasm32-wasip2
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
# The snow-cat example doubles as the decorations fixture.
cargo build --quiet --release --target wasm32-wasip2 `
    --manifest-path (Join-Path $root "plugins/examples/snow-cat/Cargo.toml") --target-dir $target
if ($LASTEXITCODE -ne 0) { throw "building snow-cat failed" }
Copy-Item (Join-Path $target "wasm32-wasip2/release/snow_cat.wasm") (Join-Path $fixtures "snow-cat.wasm")
