#!/usr/bin/env bash
# Download the GGUF models listed by the catalogue (from Hugging Face, Apache-2.0).
# Usage: scripts/get-models.sh [--small-only]
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT/models"
BASE_135="https://huggingface.co/bartowski/SmolLM2-135M-Instruct-GGUF/resolve/main"
BASE_360="https://huggingface.co/bartowski/SmolLM2-360M-Instruct-GGUF/resolve/main"
BASE_QWEN="https://huggingface.co/bartowski/Qwen2.5-0.5B-Instruct-GGUF/resolve/main"
fetch() { # url file
  if [ -f "$2" ] && [ -s "$2" ]; then echo "  ✓ $2 ($(du -h "$2" | cut -f1)) already present"; return; fi
  echo "  ↓ $2"
  curl -L -C - --fail --progress-bar -o "$2" "$1" || { echo "  ✗ download failed: $2"; return 1; }
}
echo "Downloading models into $ROOT/models …"
fetch "$BASE_135/SmolLM2-135M-Instruct-Q4_0.gguf" SmolLM2-135M-Instruct-Q4_0.gguf
fetch "$BASE_135/SmolLM2-135M-Instruct-Q8_0.gguf" SmolLM2-135M-Instruct-Q8_0.gguf
if [ "${1:-}" != "--small-only" ]; then
  fetch "$BASE_360/SmolLM2-360M-Instruct-Q8_0.gguf" SmolLM2-360M-Instruct-Q8_0.gguf
  fetch "$BASE_360/SmolLM2-360M-Instruct-Q4_0.gguf" SmolLM2-360M-Instruct-Q4_0.gguf
  fetch "$BASE_QWEN/Qwen2.5-0.5B-Instruct-Q8_0.gguf" Qwen2.5-0.5B-Instruct-Q8_0.gguf
fi
echo "Done. Served by the server under /models/ (see models/catalog.json)."
