#!/usr/bin/env bash
# Build the cera WebGPU inference engine (Rust -> WASM) and vendor it into web/vendor/cera.
# Requires: rustup with target wasm32-unknown-unknown, wasm-pack (https://rustwasm.github.io/wasm-pack/).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${CERA_VERSION:-0.7.6}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/cera-build.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
echo "==> downloading cera-wasm $VERSION source from crates.io"
curl -sL "https://static.crates.io/crates/cera-wasm/cera-wasm-${VERSION}.crate" | tar xz -C "$WORK"
cd "$WORK/cera-wasm-${VERSION}"
echo "==> wasm-pack build (features: wgpu)"
wasm-pack build --target web --release --out-dir pkg-web -- --features wgpu
mkdir -p "$ROOT/web/vendor/cera"
cp pkg-web/cera_wasm.js pkg-web/cera_wasm_bg.wasm pkg-web/cera_wasm.d.ts \
   pkg-web/cera_wasm_bg.wasm.d.ts pkg-web/LICENSE-APACHE pkg-web/LICENSE-MIT \
   "$ROOT/web/vendor/cera/"
echo "==> installed into web/vendor/cera ($(du -h "$ROOT/web/vendor/cera/cera_wasm_bg.wasm" | cut -f1))"
