# Builds a plugin folder (with Cargo.toml and plugin.toml) for wasm32-wasip2
# and packs it as <id>-<version>.hexa-plugin in that folder.
# Usage: scripts\pack-plugin.ps1 <plugin folder>
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = "Stop"
$dir = (Resolve-Path $Dir).Path
$target = Join-Path $dir "target"
cargo build --quiet --release --target wasm32-wasip2 --manifest-path (Join-Path $dir "Cargo.toml") --target-dir $target
if ($LASTEXITCODE -ne 0) { throw "build failed" }
$crate = ((Select-String -Path (Join-Path $dir "Cargo.toml") -Pattern '^name = "(.*)"').Matches[0].Groups[1].Value) -replace "-", "_"
$id = (Select-String -Path (Join-Path $dir "plugin.toml") -Pattern '^id = "(.*)"').Matches[0].Groups[1].Value
$version = (Select-String -Path (Join-Path $dir "plugin.toml") -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$stage = Join-Path ([IO.Path]::GetTempPath()) ("hexa-pack-" + [Guid]::NewGuid())
New-Item -ItemType Directory $stage | Out-Null
Copy-Item (Join-Path $dir "plugin.toml") $stage
Copy-Item (Join-Path $target "wasm32-wasip2/release/$crate.wasm") (Join-Path $stage "plugin.wasm")
if (Test-Path (Join-Path $dir "assets")) { Copy-Item (Join-Path $dir "assets") $stage -Recurse }
$out = Join-Path $dir "$id-$version.hexa-plugin"
Remove-Item $out -ErrorAction SilentlyContinue
# Compress-Archive only writes .zip; pack to a .zip and rename it.
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath "$out.zip"
Move-Item "$out.zip" $out
Remove-Item $stage -Recurse
$out
