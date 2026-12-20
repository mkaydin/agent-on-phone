#!/usr/bin/env bash
# Build the static file + model server.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT/server"
cargo build --release
echo "==> server binary: $ROOT/server/target/release/llm-chat-server"
