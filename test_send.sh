#!/usr/bin/env bash
# Tests MCU send path: MCU sends COUNT MIDI messages to the output under test, host receives them,
# both compute CRC32-ISO/HDLC. Prints PASS if they match.
# Usage: ./test_send.sh [out|usb]   output under test (default out): MIDI OUT, or USB MIDI, to the USB MIDI
# interface plugged into the board, which plays the messages, SysEx included, out of its MIDI 1 OUT.
# The host port receiving them comes from midi_ports.conf.
set -euo pipefail
command -v timeout >/dev/null || { echo "timeout not found: install GNU coreutils (macOS: brew install coreutils)" >&2; exit 2; }
COUNT=3000
OUTPUT=${1:-out}

case "$OUTPUT" in
    out) MODE=send;          NAME="MIDI OUT"; PORT_KEY=MIDI_OUT ;;
    usb) MODE=usb_midi_send; NAME="USB MIDI"; PORT_KEY=USB_MIDI_OUT ;;
    *) echo "Usage: $0 [out|usb]"; exit 2 ;;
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
RECEIVE=(receive --port "$HOST_PORT")
# The USB MIDI send test sends SysEx too
[[ $OUTPUT == usb ]] && RECEIVE+=(--sysex)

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

echo "=== Building firmware (send on $NAME, COUNT=$COUNT) and midi-tester ==="
cd "$REPO/firmware"
COUNT=$COUNT MODE=$MODE cargo build --release
cd "$REPO/midi-tester"
cargo build --release 2>&1

echo "=== Starting host receiver on $NAME (host port '$HOST_PORT') ==="
cargo run --release -- "${RECEIVE[@]}" > "$HOST_OUT" 2>&1 &
HOST_PID=$!

echo "=== Flashing and attaching RTT (send on $NAME) ==="
cd "$REPO/firmware"
# probe-rs run exits with 0 once the MCU has sent COUNT messages (about 15 s), or 1 if it panics or
# a USB MIDI check fails. The timeout covers a hang, and the USB MIDI firmware's 30 s wait for the interface
timeout 90 probe-rs run --chip STM32F413CHUx \
    target/thumbv7em-none-eabihf/release/firmware \
    > "$FW_OUT" &
FW_PID=$!

echo "=== Waiting for MCU to finish sending and probe-rs to exit ==="
FW_STATUS=0
wait "$FW_PID" || FW_STATUS=$?
FW_PID=""

# The receiver prints its CRC when its watchdog_ms (config.toml) deadline passes; killing it earlier loses it
echo "=== Waiting for the host receiver watchdog ==="
wait "$HOST_PID" || true
HOST_PID=""

# The CRC is on the firmware's "Sent" line
FW_CRC=$(grep -E "Sent 0x" "$FW_OUT" | grep -oE '0x[0-9A-Fa-f]{8}' | head -1 || true)
HOST_CRC=$(grep "CRC32" "$HOST_OUT" | grep -oE '0x[0-9A-Fa-f]{8}' | tail -1 || true)
# Without a CRC, the receiver's output says why, e.g. a port it could not open
[[ -n "$HOST_CRC" ]] || cat "$HOST_OUT"

echo ""
echo "MCU  CRC : ${FW_CRC:-NOT FOUND}"
echo "Host CRC : ${HOST_CRC:-NOT FOUND}"
echo ""

if [[ $FW_STATUS -ne 0 ]]; then
    cat "$FW_OUT"
    echo ""
    echo "FAIL (the firmware did not finish: probe-rs exited with $FW_STATUS)"
    exit 1
fi

if [[ -n "$FW_CRC" && "$FW_CRC" == "$HOST_CRC" ]]; then
    echo "PASS"
else
    echo "FAIL"
    exit 1
fi
