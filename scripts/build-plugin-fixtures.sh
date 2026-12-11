#!/bin/sh
# Rebuilds the test plugins in crates/plugin-runtime/tests/fixtures and copies each
# .wasm next to its folder. Needs: rustup target add wasm32-wasip2
set -e
cd "$(dirname "$0")/.."
fixtures=crates/plugin-runtime/tests/fixtures
target="$PWD/target/plugin-fixtures"
for dir in "$fixtures"/*/; do
    name=$(basename "$dir")
    cargo build --quiet --release --target wasm32-wasip2 \
        --manifest-path "$dir/Cargo.toml" --target-dir "$target"
    cp "$target/wasm32-wasip2/release/fixture_$(echo "$name" | tr - _).wasm" "$fixtures/$name.wasm"
done
# The snow-cat example doubles as the decorations fixture.
cargo build --quiet --release --target wasm32-wasip2 \
    --manifest-path plugins/examples/snow-cat/Cargo.toml --target-dir "$target"
cp "$target/wasm32-wasip2/release/snow_cat.wasm" "$fixtures/snow-cat.wasm"
