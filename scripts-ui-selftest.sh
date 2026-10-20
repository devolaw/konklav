#!/bin/bash
# Drives the REAL window's DOM (clicks/typing via the webview) against the throwaway hosted room.
# Sends ONE short message to pp-throwaway-hosted, arms/pauses/stops there. Uses a throwaway data dir.
# Usage: ./scripts-ui-selftest.sh [path-to-pp-app]   (default: target/debug/pp-app; pass the bundle binary to test it)
set -u
cd "$(dirname "$0")"
BIN="${1:-./target/debug/pp-app}"
export PP_DATA_DIR="$(mktemp -d)/pp"
"$BIN" --allow-sends pp-throwaway-hosted >/dev/null || exit 2
PP_UI_SELFTEST="Throwaway (hosted)" "$BIN"
