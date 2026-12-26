# MSeq PCB Testbench

[![CI](https://github.com/MF-Room/mseq_pcb_tb/actions/workflows/ci.yml/badge.svg)](https://github.com/MF-Room/mseq_pcb_tb/actions/workflows/ci.yml)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

Automated tests for the MSeq PCB (STM32F413CHU6).

The `firmware` runs on the target and `midi-tester` drives a USB-MIDI adapter from the host machine.

## Requirements

- STLink connected to the target
- USB-MIDI adapter connected to the host
- Rust with the `thumbv7em-none-eabihf` target, `probe-rs` and `flip-link`
- For the MIDI tests: `./setup_midi_ports.sh` run once. It lists the host MIDI ports and asks which one is wired to each of the board's MIDI SYNC, MIDI IN, MIDI OUT and MIDI THRU, and to the USB MIDI interface's MIDI IN and MIDI 1 OUT (see below), the same port possibly several times, and writes them to `midi_ports.conf` for the receive, send and THRU tests
- For the USB MIDI tests: a v1.1 board (the v1.0 board has no USB MIDI port) and a class-compliant USB MIDI interface with DIN jacks, such as an ESI MIDIMATE eX, plugged into the board's USB MIDI port (through a USB-A to USB-C adapter if its plug is USB-A). A host MIDI output is wired to the interface's MIDI IN, and its MIDI 1 OUT to a host MIDI input. The board powers the interface
- GNU `timeout`
- For the USB flashing test: USB-C cable to the board, the `llvm-tools` rustup component (for `rust-objcopy`) and `stm32flash`

## Tests

**Receive test** (RX path): the host sends 3000 MIDI messages into the input under test, the MCU receives them and computes a CRC32. Both CRCs are compared. The argument selects the input under test: `sync` for MIDI SYNC (USART1, default), `in` for MIDI IN (USART2), `usb` for USB MIDI. For USB MIDI, the host sends into the USB MIDI interface's MIDI IN, and the MCU, as USB host, receives the messages from the interface. The MCU first checks that U9 sees the interface (SINK low), enumerates it, and fails on a power fault. The USB MIDI LED flashes while messages arrive.

```
./test_receive.sh        # MIDI SYNC
./test_receive.sh in     # MIDI IN
./test_receive.sh usb    # USB MIDI
```

**Send test** (TX path): the MCU sends 3000 MIDI messages to the output under test, the host receives them and computes a CRC32. Both CRCs are compared. The argument selects the output under test: `out` for MIDI OUT (USART1, default), `usb` for USB MIDI. For USB MIDI, the MCU sends to the USB MIDI interface, which plays the messages out of its MIDI 1 OUT to the host. Every tenth message is a SysEx of 4 to 63 bytes, which is how controllers take commands such as key and pad colours. The rest are note on, control change and program change messages.

```
./test_send.sh        # MIDI OUT
./test_send.sh usb    # USB MIDI
```

**Display test** (HS242L03B2C01 OLED, SSD1309 on I2C1, header J1): the MCU generates a random number and shows it in large digits. The user reads it and types it in the terminal. PASS if it matches. The firmware first checks both I2C lines idle high and that the display answers at 0x3C or 0x3D, and logs which check failed. The module pinout is GND, VCC, SCL, SDA while J1 is SCL, SDA, 3.3 V, GND, so the module must be wired pin by pin by signal name, not plugged in straight.

```
./test_display.sh
```

**BPM test**: the MCU generates 50 beats at 120 BPM using the LSE/RTC. The host measures elapsed wall-clock time and checks the result is within 0.5 BPM of the target.

```
./test_bpm.sh
```

Both SPI memory tests run their full sequence at every SPI2 speed the MCU can generate, 3, 6, 12 and 24 MHz (APB1 48 MHz divided by 16, 8, 4 and 2; 24 MHz is the maximum), with a different data pattern each time. The log ends with one OK/FAIL line per speed, and the test passes only if every speed passes.

**NOR flash test** (W25Q16JV on SPI2): the MCU checks the JEDEC ID, erases the last 4 KB sector, checks it is blank, programs a pseudo-random pattern and reads it back. Destructive: the sector content is lost. No USB-MIDI adapter needed.

```
./test_nor.sh
```

**FRAM test** (MB85RS256B on SPI2): the MCU checks the device ID (`04 7F 05 09`) and that the write enable latch toggles, writes a pseudo-random pattern over the whole 32 KB and reads it back with both READ (rated up to 25 MHz) and FSTRD (fast read, rated up to 33 MHz), checks every address line for aliasing, and checks a write without write enable is ignored. Destructive: the whole memory is overwritten. No USB-MIDI adapter needed.

```
./test_fram.sh
```

**THRU test**: the host sends 3000 MIDI messages into MIDI SYNC, the PCB copies them in hardware to MIDI THRU, and the host receives them from there. Both CRCs are compared. The MIDI SYNC receive firmware is flashed first so the MCU pin on the MIDI SYNC line is an input.

```
./test_thru.sh
```

**Master/slave switch test** (SW3): the MCU logs the switch level, the user flips the switch and flips it back within 30 s each, and the MCU checks both changes.

```
./test_switch.sh
```

**USB flashing test** (CP2102N on USART1, BOOT and RESET buttons): the user power-cycles the board (unplug the USB-C cable or switch SW2 off and on), enters the STM32 bootloader (hold BOOT, press RESET, release BOOT), then `stm32flash` writes and verifies the MIDI SYNC receive firmware over USB without the STLink. The power cycle is required because a preceding probe-rs test leaves the core set to halt on reset, which the RESET button alone does not clear. PASS if the STM32F413 is detected and the verify succeeds. The board is `/dev/ttyUSB0` on Linux and the first `/dev/cu.usbserial*` on macOS; set `SERIAL=<device>` to override.

```
./test_usb_flash.sh
```
