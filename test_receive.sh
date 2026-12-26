#!/usr/bin/env bash
# Tests MCU receive path: host sends COUNT MIDI messages into the MIDI input under test, MCU receives,
# both compute CRC32-ISO/HDLC. Prints PASS if they match.
# Usage: ./test_receive.sh [sync|in|usb]   MIDI input under test (default sync): MIDI SYNC, MIDI IN, or
# USB MIDI through the USB MIDI interface plugged into the board. The host port feeding it comes from
# midi_ports.conf.
set -euo pipefail
command -v timeout >/dev/null || { echo "timeout not found: install GNU coreutils (macOS: brew install coreutils)" >&2; exit 2; }
COUNT=3000
INPUT=${1:-sync}

case "$INPUT" in
    sync) MODE=midi_sync; NAME="MIDI SYNC"; PORT_KEY=MIDI_SYNC ;;
    in)   MODE=midi_in;   NAME="MIDI IN";   PORT_KEY=MIDI_IN ;;
    usb)  MODE=usb_midi;  NAME="USB MIDI";  PORT_KEY=USB_MIDI_IN ;;
    *) echo "Usage: $0 [sync|in|usb]"; exit 2 ;;
esac

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Host MIDI ports, written by ./setup_midi_ports.sh
if [[ ! -f "$REPO/midi_ports.conf" ]]; then
    echo "$REPO/midi_ports.conf not found: run ./setup_midi_ports.sh to select the host MIDI ports" >&2
    exit 2
fi
# shellcheck source=/dev/null
source "$REPO/midi_ports.conf"
HOST_PORT=${!PORT_KEY:-}
: "${HOST_PORT:?$PORT_KEY not set in midi_ports.conf, rerun ./setup_midi_ports.sh}"

FW_OUT=$(mktemp /tmp/fw_out.XXXXXX)
FW_PID=""

cleanup() {
    [[ -n "$FW_PID" ]] && kill "$FW_PID" 2>/dev/null || true
    [[ -n "$FW_PID" ]] && wait "$FW_PID" 2>/dev/null || true
    rm -f "$FW_OUT"
}
trap cleanup EXIT

echo "=== Building firmware (receive on $NAME) and midi-tester ==="
cd "$REPO/firmware"
MODE=$MODE LOG_LEVEL=info cargo build --release 2>&1
cd "$REPO/midi-tester"
cargo build --release 2>&1

echo "=== Flashing firmware ==="
cd "$REPO/firmware"
# probe-rs run exits with 0 once the MCU logs its CRC, 2 s after the last byte, or 1 if it panics or
# a USB MIDI check fails. The timeout covers nothing arriving, in which case it never stops
timeout 90 probe-rs run --chip STM32F413CHUx \
    target/thumbv7em-none-eabihf/release/firmware \
    > "$FW_OUT" &
FW_PID=$!
if [[ $INPUT == usb ]]; then
    # The firmware waits up to 30 s for the interface, then enumerates it
    echo "=== Waiting for the board to open the USB MIDI interface ==="
    for _ in $(seq 90); do
        grep -q "USB MIDI ready" "$FW_OUT" && break
        kill -0 "$FW_PID" 2>/dev/null || break
        sleep 0.5
    done
    if ! grep -q "USB MIDI ready" "$FW_OUT"; then
        wait "$FW_PID" || true
        FW_PID=""
        cat "$FW_OUT"
        echo ""
        echo "FAIL (the board did not open the USB MIDI interface)"
        exit 1
    fi
else
    sleep 8   # covers flash + probe init
fi

echo ""
echo "=== Sending MIDI messages into $NAME (host port '$HOST_PORT', count $COUNT) ==="
cd "$REPO/midi-tester"
HOST_CRC=$(cargo run -q --release -- send --count "$COUNT" --port "$HOST_PORT" | grep -oE '0x[0-9A-Fa-f]{8}' || true)

echo "=== Waiting for MCU watchdog to fire and probe-rs to exit ==="
FW_STATUS=0
wait "$FW_PID" || FW_STATUS=$?
FW_PID=""

FW_CRC=$(grep "bytes)" "$FW_OUT" | grep -oE '0x[0-9A-Fa-f]{8}' | head -1 || true)

echo ""
echo "Host CRC : ${HOST_CRC:-NOT FOUND}"
echo "MCU  CRC : ${FW_CRC:-NOT FOUND}"
echo ""

if [[ $FW_STATUS -ne 0 ]]; then
    cat "$FW_OUT"
    echo ""
    echo "FAIL (the firmware did not finish: probe-rs exited with $FW_STATUS)"
    exit 1
fi

if [[ -n "$HOST_CRC" && "$HOST_CRC" == "$FW_CRC" ]]; then
    echo "PASS"
else
    echo "FAIL"
    exit 1
fi
