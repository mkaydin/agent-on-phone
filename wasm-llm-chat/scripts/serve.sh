#!/usr/bin/env bash
# Start the local server. If a phone is attached over ADB, also set up `adb reverse`
# so http://localhost:8080 works on the phone (localhost is a secure context => WebGPU works).
# Usage: scripts/serve.sh [extra server args, e.g. --port 8080]
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/server/target/release/llm-chat-server"
if [ ! -x "$BIN" ]; then
  echo "==> building server first"
  "$ROOT/scripts/build-server.sh"
fi
if [ ! -f "$ROOT/certs/server.crt" ] || [ ! -f "$ROOT/certs/server.key" ]; then
  echo "==> generating local HTTPS certificates for LAN / iPhone"
  "$ROOT/scripts/gen-certs.sh" >/dev/null
fi
PORT=8080
args=("$@")
for ((i=0; i<${#args[@]}; i++)); do
  if [ "${args[$i]}" = "--port" ] && [ $((i+1)) -lt ${#args[@]} ]; then PORT="${args[$((i+1))]}"; fi
done
ADB="${ADB:-}"
if [ -z "$ADB" ] && command -v adb >/dev/null 2>&1; then ADB="$(command -v adb)"; fi
if [ -z "$ADB" ] && [ -x "$ROOT/../agent-on-phone/tools/platform-tools/adb" ]; then
  ADB="$ROOT/../agent-on-phone/tools/platform-tools/adb"
fi
if [ -n "$ADB" ] && "$ADB" devices 2>/dev/null | grep -qE '\bdevice$'; then
  if "$ADB" reverse "tcp:${PORT}" "tcp:${PORT}" >/dev/null 2>&1; then
    echo "==> adb reverse tcp:${PORT} tcp:${PORT} is set — open http://localhost:${PORT} in Chrome on the phone"
  fi
fi
exec "$BIN" --port "$PORT" "$@"
