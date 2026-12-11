#!/bin/sh
# Builds a plugin folder (with Cargo.toml and plugin.toml) for wasm32-wasip2
# and packs it as <id>-<version>.hexa-plugin in that folder.
# Usage: scripts/pack-plugin.sh <plugin folder>
set -e
dir=$(cd "${1:?usage: pack-plugin.sh <plugin folder>}" && pwd)
target="$dir/target"
cargo build --quiet --release --target wasm32-wasip2 --manifest-path "$dir/Cargo.toml" --target-dir "$target"
crate=$(sed -n 's/^name = "\(.*\)"/\1/p' "$dir/Cargo.toml" | head -1 | tr - _)
id=$(sed -n 's/^id = "\(.*\)"/\1/p' "$dir/plugin.toml" | head -1)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$dir/plugin.toml" | head -1)
stage=$(mktemp -d)
cp "$dir/plugin.toml" "$stage/"
cp "$target/wasm32-wasip2/release/$crate.wasm" "$stage/plugin.wasm"
[ -d "$dir/assets" ] && cp -r "$dir/assets" "$stage/"
out="$dir/$id-$version.hexa-plugin"
rm -f "$out"
(cd "$stage" && zip -qr "$out" .)
rm -rf "$stage"
echo "$out"
