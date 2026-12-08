# Hexa dev environment: keep the Rust toolchain, cargo cache and temp files
# on D: (C: is nearly full). Load it with `. .\env.ps1` in each new terminal.
$root = $PSScriptRoot
$env:CARGO_HOME = Join-Path $root '.cache\cargo'
$env:RUSTUP_HOME = Join-Path $root '.cache\rustup'
$env:TMP = Join-Path $root '.cache\tmp'
$env:TEMP = $env:TMP
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
