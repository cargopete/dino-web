#!/bin/sh
# Builds the sensitive-chat masker to wasm. The output is committed, so a web
# build needs no Rust: run this after changing crates/dancho-sensitive.
set -eu
web=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
crate="$web/../crates/dancho-sensitive"

# rustup's toolchain has the wasm target; a Homebrew rustc earlier on PATH does not.
toolchain=$(dirname "$(cd "$crate" && rustup which rustc)")
export PATH="$toolchain:$PATH"
export CARGO_TARGET_DIR="$crate/target/wasm"

cd "$crate"
cargo build --release --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir "$web/src/wasm" --out-name sensitive \
    "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/dancho_sensitive.wasm"
# The glue names the wasm beside it, and the bundler serves it from there.
out="$web/src/wasm/sensitive_bg.wasm"
wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int "$out" -o "$out"
printf 'sensitive_bg.wasm %s bytes, gzip -9 %s\n' \
    "$(wc -c < "$out" | tr -d ' ')" "$(gzip -9 -c "$out" | wc -c | tr -d ' ')"
