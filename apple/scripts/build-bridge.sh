#!/usr/bin/env bash
# Build the Rust bridge and generate its Swift bindings.
#
#   bridge/target/release/librtime_apple.a   linked into the app
#   Generated/rtime_apple.swift              compiled with the app's sources
#   Generated/include/                       C header + module map for the FFI
#
# Runs as a pre-build step of the Xcode project and works on its own, too.
set -euo pipefail

APPLE="$(cd "$(dirname "$0")/.." && pwd)"
BRIDGE="$APPLE/bridge"
OUT="$APPLE/Generated"

# Xcode runs build scripts with a minimal PATH.
export PATH="$HOME/.cargo/bin:$PATH"

cd "$BRIDGE"
cargo build --release --locked

rm -rf "$OUT"
mkdir -p "$OUT/include"
cargo run --release --locked --quiet --bin uniffi-bindgen -- generate \
  --library target/release/librtime_apple.dylib \
  --language swift \
  --out-dir "$OUT"

mv "$OUT"/*.h "$OUT/include/"
mv "$OUT/rtime_appleFFI.modulemap" "$OUT/include/module.modulemap"
