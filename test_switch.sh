#!/usr/bin/env bash
# Tests the MASTER/SLAVE switch (SW3 on PA1): firmware logs the level, the user flips the
# switch and back, and firmware checks both changes. Prints PASS if the firmware sees both.
set -euo pipefail
command -v timeout >/dev/null || { echo "timeout not found: install GNU coreutils (macOS: brew install coreutils)" >&2; exit 2; }

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FW_PID=""

cleanup() {
    [[ -n "$FW_PID" ]] && kill "$FW_PID" 2>/dev/null || true
    [[ -n "$FW_PID" ]] && wait "$FW_PID" 2>/dev/null || true
}
trap cleanup EXIT

echo "=== Building firmware (switch mode) ==="
cd "$REPO/firmware"
MODE=switch cargo build --release

echo "=== Flashing firmware ==="
echo "When asked, flip the MASTER/SLAVE switch, then flip it back (30 s per flip)."
echo ""
# Output is shown live so the prompts are visible. probe-rs run exits with the firmware's result:
# 0 if both changes are seen, 1 if not or if the firmware panics. The timeout covers a hang
timeout 90 probe-rs run --chip STM32F413CHUx \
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
