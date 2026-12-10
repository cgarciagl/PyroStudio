#!/usr/bin/env bash
# Reproducible desktop E2E smoke runner using tauri-driver + Xvfb on Linux.
# Prerequisites:
#   - cargo install tauri-driver
#   - sudo apt-get install -y xvfb webkit2gtk-driver
#   - pnpm run build && cargo build --manifest-path src-tauri/Cargo.toml
set -euo pipefail

BIN="${PYRO_E2E_BINARY:-src-tauri/target/debug/pyro-studio}"
if [ ! -x "$BIN" ]; then
  echo "Binary not found at $BIN. Build first with: pnpm run build && cargo build --manifest-path src-tauri/Cargo.toml" >&2
  exit 1
fi

if ! command -v tauri-driver >/dev/null 2>&1; then
  echo "tauri-driver is not installed. Run: cargo install tauri-driver" >&2
  exit 1
fi

PORT="${TAURI_DRIVER_PORT:-4444}"
echo "Starting tauri-driver on port $PORT under Xvfb..."
xvfb-run -a tauri-driver --port "$PORT" &
DRIVER_PID=$!
trap 'kill "$DRIVER_PID" 2>/dev/null || true' EXIT

for _ in $(seq 1 30); do
  if curl -fsS "http://127.0.0.1:${PORT}/status" >/dev/null 2>&1; then
    echo "tauri-driver ready on 127.0.0.1:${PORT}"
    break
  fi
  sleep 0.5
done

echo "Creating WebDriver session for $BIN..."
SESSION_JSON=$(curl -fsS -X POST "http://127.0.0.1:${PORT}/session" \
  -H 'Content-Type: application/json' \
  -d "{\"capabilities\":{\"alwaysMatch\":{\"tauri:options\":{\"application\":\"$(realpath "$BIN")\"}}}}")
SESSION_ID=$(node -e "const d = JSON.parse(process.argv[1]); console.log(d.value?.sessionId || '');" "$SESSION_JSON")

if [ -z "$SESSION_ID" ]; then
  echo "Failed to open WebDriver session: $SESSION_JSON" >&2
  exit 1
fi

echo "Session opened: $SESSION_ID"
TITLE_JSON=$(curl -fsS "http://127.0.0.1:${PORT}/session/${SESSION_ID}/title")
echo "Window title: $TITLE_JSON"

curl -fsS -X DELETE "http://127.0.0.1:${PORT}/session/${SESSION_ID}" >/dev/null
echo "Desktop E2E smoke passed."
