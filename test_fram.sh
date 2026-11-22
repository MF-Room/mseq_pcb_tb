#!/usr/bin/env bash
# Tests the MB85RS256B FRAM: firmware writes and verifies the whole memory and checks the address lines.
# Prints PASS if the firmware's checks pass at every SPI speed. Destructive for the whole FRAM.
set -euo pipefail
command -v timeout >/dev/null || { echo "timeout not found: install GNU coreutils (macOS: brew install coreutils)" >&2; exit 2; }

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FW_PID=""

cleanup() {
    [[ -n "$FW_PID" ]] && kill "$FW_PID" 2>/dev/null || true
    [[ -n "$FW_PID" ]] && wait "$FW_PID" 2>/dev/null || true
}
trap cleanup EXIT

echo "=== Building firmware (fram mode) ==="
cd "$REPO/firmware"
MODE=fram cargo build --release

echo "=== Flashing firmware ==="
# probe-rs run exits with the firmware's result: 0 if every speed passes, 1 if one fails or the
# firmware panics. The timeout covers a hang
timeout 60 probe-rs run --chip STM32F413CHUx \
    target/thumbv7em-none-eabihf/release/firmware &
FW_PID=$!
FW_STATUS=0
wait "$FW_PID" || FW_STATUS=$?
FW_PID=""

echo ""
if [[ $FW_STATUS -eq 0 ]]; then
    echo "PASS"
else
    echo "FAIL"
    exit 1
fi
