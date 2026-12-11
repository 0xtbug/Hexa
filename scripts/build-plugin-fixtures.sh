#!/bin/sh
# Rebuilds the 0.2 test plugins in crates/plugin-runtime/tests/fixtures and
# copies each .wasm next to its folder. Needs: rustup target add wasm32-wasip2
# The 0.1 fixtures (and snow-cat.wasm) are frozen: their committed .wasm files
# prove 0.1 plugins keep loading, so they are never rebuilt.
set -e
cd "$(dirname "$0")/.."
fixtures=crates/plugin-runtime/tests/fixtures
target="$PWD/target/plugin-fixtures"
for dir in "$fixtures"/*/; do
    name=$(basename "$dir")
    case "$name" in hello|hog|panic|spin) continue ;; esac
    cargo build --quiet --release --target wasm32-wasip2 \
        --manifest-path "$dir/Cargo.toml" --target-dir "$target"
    cp "$target/wasm32-wasip2/release/fixture_$(echo "$name" | tr - _).wasm" "$fixtures/$name.wasm"
done
