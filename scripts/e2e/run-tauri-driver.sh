#!/usr/bin/env bash
# Reproducible desktop E2E smoke runner using tauri-driver + Xvfb on Linux.
# Prerequisites:
#   - cargo install tauri-driver
#   - sudo apt-get install -y xvfb webkit2gtk-driver
#   - pnpm run tauri:build --debug --no-bundle
# Usage: scripts/e2e/run-tauri-driver.sh [script]   (default scripts/e2e/desktop-e2e.mjs)
#   e.g. PYRO_E2E_ENGINE=sqlserver scripts/e2e/run-tauri-driver.sh scripts/e2e/plans-e2e.mjs
set -euo pipefail

SCRIPT="${1:-scripts/e2e/desktop-e2e.mjs}"

BIN="${PYRO_E2E_BINARY:-src-tauri/target/debug/pyro-studio}"
if [ ! -x "$BIN" ]; then
  echo "Binary not found at $BIN. Build first with: pnpm run tauri:build --debug --no-bundle" >&2
  exit 1
fi

if ! command -v tauri-driver >/dev/null 2>&1; then
  echo "tauri-driver is not installed. Run: cargo install tauri-driver" >&2
  exit 1
fi

PORT="${TAURI_DRIVER_PORT:-4444}"
echo "Starting tauri-driver on port $PORT under Xvfb..."
# Its own process group, so that Xvfb, tauri-driver and WebKitWebDriver all end with it.
setsid xvfb-run -a tauri-driver --port "$PORT" &
DRIVER_PID=$!
trap 'kill -- "-$DRIVER_PID" 2>/dev/null || true' EXIT

for _ in $(seq 1 30); do
  if curl -fsS "http://127.0.0.1:${PORT}/status" >/dev/null 2>&1; then
    echo "tauri-driver ready on 127.0.0.1:${PORT}"
    break
  fi
  sleep 0.5
done

echo "Running $SCRIPT against $BIN..."
TAURI_DRIVER_URL="http://127.0.0.1:${PORT}" PYRO_E2E_BINARY="$BIN" node "$SCRIPT"
