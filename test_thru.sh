#!/usr/bin/env bash
# Tests MIDI THRU: host sends COUNT MIDI messages into MIDI SYNC, the PCB copies them in hardware
# to MIDI THRU, and the host receives them from there. Both sides compute CRC32-ISO/HDLC.
# Prints PASS if they match. The host ports wired to MIDI SYNC and THRU come from midi_ports.conf.
# The MIDI SYNC receive firmware is flashed first so PB3, which shares the MIDI SYNC line with THRU,
# is an input.
set -euo pipefail
command -v timeout >/dev/null || { echo "timeout not found: install GNU coreutils (macOS: brew install coreutils)" >&2; exit 2; }
COUNT=3000

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Host MIDI ports, written by ./setup_midi_ports.sh
if [[ ! -f "$REPO/midi_ports.conf" ]]; then
    echo "$REPO/midi_ports.conf not found: run ./setup_midi_ports.sh to select the host MIDI ports" >&2
    exit 2
fi
# shellcheck source=/dev/null
source "$REPO/midi_ports.conf"
: "${MIDI_SYNC:?not set in midi_ports.conf, rerun ./setup_midi_ports.sh}"
: "${MIDI_THRU:?not set in midi_ports.conf, rerun ./setup_midi_ports.sh}"

FW_OUT=$(mktemp /tmp/fw_out.XXXXXX)
HOST_OUT=$(mktemp /tmp/host_out.XXXXXX)
FW_PID=""
HOST_PID=""

cleanup() {
    [[ -n "$FW_PID" ]]   && kill "$FW_PID"   2>/dev/null || true
    [[ -n "$HOST_PID" ]] && kill "$HOST_PID" 2>/dev/null || true
    [[ -n "$FW_PID" ]]   && wait "$FW_PID"   2>/dev/null || true
    [[ -n "$HOST_PID" ]] && wait "$HOST_PID" 2>/dev/null || true
    rm -f "$FW_OUT" "$HOST_OUT"
}
trap cleanup EXIT

echo "=== Building firmware (receive on MIDI SYNC) and midi-tester ==="
cd "$REPO/firmware"
MODE=midi_sync LOG_LEVEL=info cargo build --release 2>&1
cd "$REPO/midi-tester"
cargo build --release 2>&1

echo "=== Flashing firmware ==="
cd "$REPO/firmware"
# probe-rs run exits with 0 once the MCU logs its CRC, 2 s after the last byte, or 1 if it panics.
# The timeout covers MIDI SYNC receiving nothing, in which case the firmware never stops
timeout 90 probe-rs run --chip STM32F413CHUx \
    target/thumbv7em-none-eabihf/release/firmware \
    > "$FW_OUT" &
FW_PID=$!
sleep 8   # covers flash + probe init

echo "=== Starting host receiver on MIDI THRU (host port '$MIDI_THRU') ==="
cd "$REPO/midi-tester"
# Stops on its own after watchdog_ms (config.toml), which covers COUNT x interval_ms
cargo run --release -- receive --port "$MIDI_THRU" > "$HOST_OUT" 2>&1 &
HOST_PID=$!
sleep 1

echo "=== Sending MIDI messages into MIDI SYNC (host port '$MIDI_SYNC', count $COUNT) ==="
SENT_CRC=$(cargo run -q --release -- send --count "$COUNT" --port "$MIDI_SYNC" | grep -oE '0x[0-9A-Fa-f]{8}' || true)

echo "=== Waiting for the host receiver watchdog ==="
wait "$HOST_PID" || true
HOST_PID=""
FW_STATUS=0
wait "$FW_PID" || FW_STATUS=$?
FW_PID=""

THRU_CRC=$(grep "CRC32" "$HOST_OUT" | grep -oE '0x[0-9A-Fa-f]{8}' | tail -1 || true)
# Without a CRC, the receiver's output says why, e.g. a port it could not open
[[ -n "$THRU_CRC" ]] || cat "$HOST_OUT"

echo ""
echo "Sent CRC : ${SENT_CRC:-NOT FOUND}"
echo "THRU CRC : ${THRU_CRC:-NOT FOUND}"
echo ""

if [[ $FW_STATUS -ne 0 ]]; then
    cat "$FW_OUT"
    echo ""
    echo "FAIL (the firmware did not finish: probe-rs exited with $FW_STATUS)"
    exit 1
fi

if [[ -n "$SENT_CRC" && "$SENT_CRC" == "$THRU_CRC" ]]; then
    echo "PASS"
else
    echo "FAIL"
    exit 1
fi
