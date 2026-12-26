#!/usr/bin/env bash
# Selects the host MIDI ports used by the MIDI tests and writes them to midi_ports.conf.
# Lists the ports seen by midi-tester and asks which host output is wired to the board's MIDI SYNC and
# MIDI IN, which host input to its MIDI OUT and THRU, and, for USB MIDI, which host output feeds the MIDI IN
# of the USB MIDI interface plugged into the board and which host input its MIDI 1 OUT goes to.
# The same port may be given several times.
# Stores the port names. Rerun to change.
# Usage: ./setup_midi_ports.sh
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CONF="$REPO/midi_ports.conf"

cd "$REPO/midi-tester"
cargo build --release 2>&1
MT=target/release/midi-tester

# Prints the ports of one direction, asks for one and prints its name on stdout.
# $1: input|output   $2: what the port is wired to
choose() {
    local dir=$1 wired_to=$2
    local names=() line
    while IFS= read -r line; do
        names+=("${line#*: }")
    done < <("$MT" list --"$dir" | grep -E '^[0-9]+: ')
    if [[ ${#names[@]} -eq 0 ]]; then
        echo "No host MIDI $dir port found: connect the adapter and rerun" >&2
        exit 1
    fi

    echo "" >&2
    echo "Host MIDI $dir ports ($wired_to):" >&2
    local i
    for i in "${!names[@]}"; do
        echo "  $i: ${names[$i]}" >&2
    done
    local sel
    while true; do
        read -rp "Select the $dir port [0]: " sel
        sel=${sel:-0}
        [[ "$sel" =~ ^[0-9]+$ && $sel -lt ${#names[@]} ]] && break
        echo "Enter a number between 0 and $(( ${#names[@]} - 1 ))" >&2
    done
    printf '%s' "${names[$sel]}"
}

# Single-quotes the value for the config file, which the tests source
quote() {
    printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

SYNC=$(choose output "wired to the board's MIDI SYNC")
IN=$(choose output "wired to the board's MIDI IN")
OUT=$(choose input "wired to the board's MIDI OUT")
THRU=$(choose input "wired to the board's MIDI THRU")
USB_IN=$(choose output "wired to the MIDI IN of the USB MIDI interface plugged into the board")
USB_OUT=$(choose input "wired to the MIDI 1 OUT of the USB MIDI interface plugged into the board")

cat > "$CONF" <<CONF_EOF
# Host MIDI port wired to each board connector, used by the MIDI tests. Written by ./setup_midi_ports.sh;
# rerun it or edit to change. Names as printed by \`midi-tester list\`; the same port may appear several times.
MIDI_SYNC=$(quote "$SYNC")        # host output -> board MIDI SYNC
MIDI_IN=$(quote "$IN")            # host output -> board MIDI IN
MIDI_OUT=$(quote "$OUT")          # board MIDI OUT -> host input
MIDI_THRU=$(quote "$THRU")        # board MIDI THRU -> host input
USB_MIDI_IN=$(quote "$USB_IN")    # host output -> MIDI IN of the USB MIDI interface on the board
USB_MIDI_OUT=$(quote "$USB_OUT")  # MIDI 1 OUT of the USB MIDI interface on the board -> host input
CONF_EOF

echo ""
echo "Wrote $CONF:"
cat "$CONF"
