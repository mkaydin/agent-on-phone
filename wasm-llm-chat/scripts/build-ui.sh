#!/usr/bin/env bash
# Build the Rust/WASM chat UI into web/pkg.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# wasm-bindgen reads local module files from the crate root; keep bridge.js in sync.
cp "$ROOT/web/bridge.js" "$ROOT/ui/bridge.js"
cd "$ROOT/ui"
wasm-pack build --target web --release --out-dir ../web/pkg
echo "==> UI built: $(du -h "$ROOT/web/pkg/llm_chat_ui_bg.wasm" | cut -f1) wasm"
