//! USB MIDI (v1.1 board): the STM32's OTG_FS port as a USB host, on the USB-C port USB2, with a
//! class-compliant USB MIDI interface plugged in. The receive test checks the messages the
//! interface passes on from its DIN MIDI IN, and the send test the messages it gets to play out
//! of its MIDI 1 OUT, SysEx included.
//!
//! embassy's USB host stack drives the port, as in mseq_rt's `src/board/usb.rs`: embassy-usb's
//! MIDI class on the Synopsys OTG driver, beside stm32f4xx-hal. `block_on` runs it, polling
//! without a pause, which is all a test needs.
//!
//! | Function | Pin | |
//! |---|---|---|
//! | D-, D+ | PA11, PA12 | OTG_FS, AF10 |
//! | Port power on (U9's EN) | PB9 | High once the host runs. U9 gives the 5 V once it sees a device |
//! | Power fault (U9's and U10's FAULT) | PB5 | Low on an overcurrent |
//! | Device attached (U9's SINK) | PB8 | Low once U9 sees a device |
//! | USB MIDI LED (D9) | PA5 | Lit when low |

use core::fmt;

use cortex_m::peripheral::NVIC;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, with_timeout};
use embassy_usb::class::midi::host::MidiHost;
use embassy_usb::driver::host::DeviceEvent;
use embassy_usb::host::{BusController, BusHandle, BusRoute, BusState, EnumerationError};
use embassy_usb_synopsys_otg::PhyType;
use embassy_usb_synopsys_otg::host::{
    HostStateStorage, OtgHost, OtgHostAllocator, OtgHostInstance, on_host_interrupt,
};
use embassy_usb_synopsys_otg::otg_v1::Otg;
use log::{error, info};
use stm32f4xx_hal::{
    gpio::{Input, Output, PA5, PB5, PB8, PB9, PinState, Speed},
    pac::{self, Interrupt, interrupt},
    prelude::*,
    rcc::Rcc,
};

#[cfg(usb_midi_mode)]
pub use receive::run_receive;
#[cfg(usb_midi_send_mode)]
pub use send::run_send;

/// The F413's OTG_FS host channels.
const CHANNELS: usize = 12;

/// The OTG_FS FIFO RAM, 1.25 KiB, in 32-bit words.
const FIFO_DEPTH_WORDS: u16 = 320;

/// The OTG_FS registers' base address.
const OTG_FS_BASE: usize = 0x5000_0000;

/// Room for the configuration descriptor, as on mseq_rt.
const CONFIG_BUF_LEN: usize = 2048;

/// How long the test waits for a device once the port's power is on, in s.
const CONNECT_S: u64 = 30;

/// The state that the driver and the interrupt share.
static STATE: HostStateStorage<CHANNELS> = HostStateStorage::new(CriticalSectionRawMutex::new());

type Controller = BusController<'static, OtgHost<'static>>;
type Bus = BusHandle<'static, OtgHostAllocator<'static>>;
type Midi = MidiHost<'static, Bus>;

/// The port's pins, but D- and D+, which OTG_FS drives.
struct Port {
    /// U9's EN: high turns the port's power on.
    power: PB9<Output>,
    /// U9's and U10's FAULT: low on an overcurrent.
    fault: PB5<Input>,
    /// U9's SINK: low once a device is attached.
    sink: PB8<Input>,
    /// D9's cathode: low lights it.
    led: PA5<Output>,
}

impl Port {
    /// Sets up the pins, with the port's power off, the clock embassy-time reads, and OTG_FS.
    fn init(gpioa: pac::GPIOA, gpiob: pac::GPIOB, tim5: pac::TIM5, rcc: &mut Rcc) -> Self {
        // The port runs on the PLL's 48 MHz output.
        let usb_clock = rcc.clocks.pll48clk().map(|hz| hz.raw());
        assert!(
            usb_clock.is_some_and(|hz| hz.abs_diff(48_000_000) <= 120_000),
            "USB needs a 48 MHz clock, it has {usb_clock:?}"
        );
        clock::start(tim5, rcc);

        let gpioa = gpioa.split(rcc);
        let gpiob = gpiob.split(rcc);
        let _dm = gpioa.pa11.into_alternate::<10>().speed(Speed::VeryHigh);
        let _dp = gpioa.pa12.into_alternate::<10>().speed(Speed::VeryHigh);
        // MIDI SYNC's line, which MIDI THRU copies. An input, as in the THRU test, so that a rig
        // can chain the interface's MIDI IN from MIDI THRU.
        let _sync = gpiob.pb3.into_floating_input();

        // SAFETY: only this module touches AHB2ENR and AHB2RSTR's OTG_FS bits, and the HAL's `Rcc`
        // leaves them alone after `freeze`.
        let rcc = unsafe { &*pac::RCC::ptr() };
        rcc.ahb2enr().modify(|_, w| w.otgfsen().set_bit());
        rcc.ahb2rstr().modify(|_, w| w.otgfsrst().set_bit());
        rcc.ahb2rstr().modify(|_, w| w.otgfsrst().clear_bit());

        Self {
            power: gpiob.pb9.into_push_pull_output_in_state(PinState::Low),
            fault: gpiob.pb5.into_pull_up_input(),
            sink: gpiob.pb8.into_pull_up_input(),
            led: gpioa.pa5.into_push_pull_output_in_state(PinState::High),
        }
    }

    /// Ends the test as failed: logs `reason`, and an overcurrent if there is one.
    fn fail(&self, reason: fmt::Arguments) -> ! {
        error!("{reason}");
        self.check_fault();
        crate::exit(false)
    }

    /// Logs an overcurrent, and returns `false`, if the power switches report one.
    fn check_fault(&self) -> bool {
        if self.fault.is_low() {
            error!("Power fault: U9 or U10 reports an overcurrent");
            return false;
        }
        true
    }
}

/// Starts the host, turns the port's power on and opens the MIDI interface of the device that
/// gets plugged in, or ends the test as failed.
async fn start(port: &mut Port) -> (Controller, Midi) {
    static BUS_STATE: BusState = BusState::new();
    // The driver sets the rest: the host mode, the PHY, VBUS sensing off, the FIFOs.
    let host = OtgHost::new(OtgHostInstance {
        regs: regs(),
        state: STATE.as_host_state(),
        fifo_depth_words: FIFO_DEPTH_WORDS,
        phy_type: PhyType::InternalFullSpeed,
    });
    let (mut bus_ctrl, bus) = embassy_usb::host::bus(host, &BUS_STATE);
    // SAFETY: the interrupt only runs the driver's handler, on the state the driver set up.
    unsafe { NVIC::unmask(Interrupt::OTG_FS) };
    port.power.set_high();
    info!("USB MIDI port powered, waiting up to {CONNECT_S} s for a device");

    let connected = with_timeout(
        Duration::from_secs(CONNECT_S),
        bus_ctrl.wait_for_connection(),
    );
    let Ok(speed) = connected.await else {
        port.fail(format_args!("No device on USB MIDI within {CONNECT_S} s"));
    };
    info!("Device attached, {speed:?} speed");
    if port.sink.is_high() {
        port.fail(format_args!(
            "U9's SINK is high: U9 does not see the device"
        ));
    }
    info!("U9 sees the device (SINK low)");

    let midi = open(&bus, speed, port).await;
    (bus_ctrl, midi)
}

/// Enumerates the device and opens its MIDI interface, or ends the test as failed.
async fn open(bus: &Bus, speed: embassy_usb::driver::Speed, port: &Port) -> Midi {
    let mut config_buf = [0u8; CONFIG_BUF_LEN];
    let (enum_info, config_len) = match bus
        .enumerate(BusRoute::Direct(speed), &mut config_buf)
        .await
    {
        Ok(enumerated) => enumerated,
        Err(EnumerationError::ConfigBufferTooSmall(len)) => port.fail(format_args!(
            "The device's description takes {len} bytes, more than {CONFIG_BUF_LEN}"
        )),
        Err(e) => port.fail(format_args!("The device doesn't answer: {e:?}")),
    };
    let device = &enum_info.device_desc;
    let (vendor, product) = (device.vendor_id, device.product_id);
    match MidiHost::new(bus, &config_buf[..config_len], &enum_info) {
        Ok(midi) => {
            info!(
                "{vendor:04x}:{product:04x} is a MIDI device: {} input and {} output ports",
                midi.input_ports().len(),
                midi.output_ports().len()
            );
            midi
        }
        Err(e) => port.fail(format_args!(
            "{vendor:04x}:{product:04x} is not a MIDI device: {e:?}"
        )),
    }
}

/// Waits until the device is unplugged.
async fn wait_for_disconnect(bus_ctrl: &mut Controller) {
    while bus_ctrl.wait_for_device_event().await != DeviceEvent::Disconnected {}
}

fn regs() -> Otg {
    // SAFETY: OTG_FS's registers are mapped at that address on every STM32F4.
    unsafe { Otg::from_ptr(OTG_FS_BASE as *mut ()) }
}

#[interrupt]
fn OTG_FS() {
    // SAFETY: called from the OTG_FS interrupt, which `start` unmasks once the port is in host mode.
    unsafe { on_host_interrupt(regs(), &STATE.as_host_state()) }
}

/// The receive test: the interface passes on the messages the host sends into its MIDI IN.
#[cfg(usb_midi_mode)]
mod receive {
    use core::cell::{Cell, RefCell};

    use embassy_futures::select::{Either3, select3};
    use embassy_time::{Duration, Instant, Timer};
    use embassy_usb::class::midi::host::{MidiError, MidiReceiver};
    use log::{debug, info};
    use stm32f4xx_hal::{
        gpio::{Output, PA5},
        pac,
        rcc::Rcc,
    };

    use super::{Bus, Port, start, wait_for_disconnect};
    use crate::midi_crc::MessageCrc;

    /// One bulk transfer: a full-speed bulk endpoint's maximum.
    const MIDI_BUF_LEN: usize = 64;

    /// How long after the last byte the CRC is logged.
    const WATCHDOG: Duration = Duration::from_secs(2);

    /// How long the LED stays lit after a transfer.
    const FLASH: Duration = Duration::from_millis(20);

    /// Computes a CRC32 over the channel message bytes the device sends, on all its cables, and
    /// logs it once nothing has arrived for the watchdog period.
    pub fn run_receive(gpioa: pac::GPIOA, gpiob: pac::GPIOB, tim5: pac::TIM5, rcc: &mut Rcc) -> ! {
        let mut port = Port::init(gpioa, gpiob, tim5, rcc);
        embassy_futures::block_on(test(&mut port))
    }

    async fn test(port: &mut Port) -> ! {
        let (mut bus_ctrl, midi) = start(port).await;
        let Some(mut receiver) = midi.split().1 else {
            port.fail(format_args!("The device sends no MIDI"));
        };
        // The script sends once it reads this line.
        info!("USB MIDI ready");

        let crc = RefCell::new(MessageCrc::new());
        let last = Cell::new(None);
        let ended = select3(
            wait_for_disconnect(&mut bus_ctrl),
            receive(&mut receiver, &crc, &last),
            watch(&mut port.led, &last),
        )
        .await;
        port.led.set_high();
        match ended {
            Either3::First(()) => port.fail(format_args!("The device was unplugged")),
            Either3::Second(e) => port.fail(format_args!("The device stopped: {e:?}")),
            Either3::Third(()) => {}
        }
        if !port.check_fault() {
            crate::exit(false);
        }
        crc.into_inner().finish()
    }

    /// Adds every byte the device sends to `crc`, and notes when the last one came, until an
    /// error.
    async fn receive(
        receiver: &mut MidiReceiver<'static, Bus>,
        crc: &RefCell<MessageCrc>,
        last: &Cell<Option<Instant>>,
    ) -> MidiError {
        let mut buf = [0u8; MIDI_BUF_LEN];
        loop {
            let packets = match receiver.receive(&mut buf).await {
                Ok(packets) => packets,
                Err(e) => return e,
            };
            let mut crc = crc.borrow_mut();
            let before = crc.count();
            for packet in packets {
                for &byte in packet.data() {
                    crc.update(byte);
                }
            }
            if crc.count() != before {
                if before == 0 {
                    debug!("Receiving");
                }
                last.set(Some(Instant::now()));
            }
        }
    }

    /// Lights the LED for a moment after each transfer, and returns once nothing has arrived for
    /// the watchdog period.
    async fn watch(led: &mut PA5<Output>, last: &Cell<Option<Instant>>) {
        loop {
            Timer::after_millis(1).await;
            let Some(at) = last.get() else { continue };
            let quiet = at.elapsed();
            if quiet >= WATCHDOG {
                return;
            }
            if quiet < FLASH {
                led.set_low();
            } else {
                led.set_high();
            }
        }
    }
}

/// The send test: the interface plays out of its MIDI 1 OUT the messages the board sends it.
#[cfg(usb_midi_send_mode)]
mod send {
    use crc::{CRC_32_ISO_HDLC, Crc};
    use embassy_futures::select::{Either, select};
    use embassy_time::Timer;
    use embassy_usb::class::midi::host::{MidiError, MidiOutputPort, MidiSender};
    use log::info;
    use rand::{RngExt, SeedableRng, rngs::SmallRng};
    use stm32f4xx_hal::{pac, rcc::Rcc};

    use super::{Bus, Port, start, wait_for_disconnect};

    const SEED: u64 = 42;
    const INTERVAL_MS: u64 = 5;
    const MESSAGE_COUNT: u32 = crate::count(1000);
    /// Every 10th message is a SysEx.
    const SYSEX_EVERY: u32 = 10;
    /// The most data bytes in a SysEx, after the ID. With F0, the ID and F7, its length covers
    /// every remainder by 3, so each of the three USB-MIDI SysEx endings, and spans several of
    /// the interface's 8-byte transfers.
    const SYSEX_DATA_MAX: usize = 60;
    /// The non-commercial manufacturer ID: no real device acts on these SysEx.
    const SYSEX_ID: u8 = 0x7D;
    /// How long the board waits after the last message, so the interface has played everything
    /// out of its DIN OUT.
    const DRAIN_MS: u64 = 1_000;

    static CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

    /// Sends `COUNT` random messages to the device's first output port, cable 0: notes, control
    /// and program changes, and SysEx, and logs the CRC32 of every byte sent.
    pub fn run_send(gpioa: pac::GPIOA, gpiob: pac::GPIOB, tim5: pac::TIM5, rcc: &mut Rcc) -> ! {
        let mut port = Port::init(gpioa, gpiob, tim5, rcc);
        embassy_futures::block_on(test(&mut port))
    }

    async fn test(port: &mut Port) -> ! {
        let (mut bus_ctrl, midi) = start(port).await;
        let Some(mut sender) = midi.split().0 else {
            port.fail(format_args!("The device takes no MIDI"));
        };
        let Some(&out) = sender.ports().first() else {
            port.fail(format_args!("The device has no output port"));
        };
        info!(
            "USB MIDI ready: sending {} messages to port {}",
            MESSAGE_COUNT,
            out.number()
        );

        port.led.set_low();
        let ended = select(wait_for_disconnect(&mut bus_ctrl), send(&mut sender, out)).await;
        port.led.set_high();
        let (crc, bytes) = match ended {
            Either::First(()) => port.fail(format_args!("The device was unplugged")),
            Either::Second(Err(e)) => port.fail(format_args!("Sending failed: {e:?}")),
            Either::Second(Ok(sent)) => sent,
        };
        if !port.check_fault() {
            crate::exit(false);
        }
        info!("Sent {crc:#010X} ({bytes} bytes)");
        // The host checks the CRC.
        crate::exit(true)
    }

    /// Sends the messages, then waits for the interface to play them out. Returns the CRC32 of
    /// the bytes sent and their count.
    async fn send(
        sender: &mut MidiSender<'static, Bus>,
        out: MidiOutputPort,
    ) -> Result<(u32, u32), MidiError> {
        let mut rng = SmallRng::seed_from_u64(SEED);
        let mut digest = CRC32.digest();
        let mut bytes = 0;
        let mut buf = [0u8; SYSEX_DATA_MAX + 3];

        for i in 0..MESSAGE_COUNT {
            let channel = rng.random_range(0u8..=15);
            let message: &[u8] = if i % SYSEX_EVERY == SYSEX_EVERY - 1 {
                let len = rng.random_range(1..=SYSEX_DATA_MAX);
                buf[0] = 0xF0;
                buf[1] = SYSEX_ID;
                buf[2..2 + len]
                    .iter_mut()
                    .for_each(|b| *b = rng.random_range(0u8..=127));
                buf[2 + len] = 0xF7;
                &buf[..len + 3]
            } else {
                match rng.random_range(0..3) {
                    // Note on
                    0 => {
                        buf[..3].copy_from_slice(&[
                            0x90 | channel,
                            rng.random_range(0u8..=127),
                            rng.random_range(1u8..=127),
                        ]);
                        &buf[..3]
                    }
                    // Control change, up to 119: from 120 they are channel mode messages
                    1 => {
                        buf[..3].copy_from_slice(&[
                            0xB0 | channel,
                            rng.random_range(0u8..=119),
                            rng.random_range(0u8..=127),
                        ]);
                        &buf[..3]
                    }
                    // Program change
                    _ => {
                        buf[..2].copy_from_slice(&[0xC0 | channel, rng.random_range(0u8..=127)]);
                        &buf[..2]
                    }
                }
            };
            if message[0] == 0xF0 {
                sender.send_sysex(out, message).await?;
            } else {
                sender.send(out, message).await?;
            }
            digest.update(message);
            bytes += message.len() as u32;
            Timer::after_millis(INTERVAL_MS).await;
        }
        Timer::after_millis(DRAIN_MS).await;
        Ok((digest.finalize(), bytes))
    }
}

/// embassy-time's clock, for the host's delays and timeouts: TIM5, a 32-bit timer, counting
/// microseconds from [`start`](clock::start). It wraps after 71 minutes, far longer than a test.
mod clock {
    use core::task::Waker;

    use embassy_time_driver::Driver;
    use stm32f4xx_hal::{pac::TIM5, rcc::Rcc, timer::FTimer};

    struct Tim5Driver;

    embassy_time_driver::time_driver_impl!(static DRIVER: Tim5Driver = Tim5Driver);

    impl Driver for Tim5Driver {
        fn now(&self) -> u64 {
            // SAFETY: a read of the counter, which only `start` writes.
            u64::from(unsafe { (*TIM5::ptr()).cnt().read().bits() })
        }

        // Nothing to wake: `block_on` polls every future again straight away, so a timer sees
        // its time come without a wake.
        fn schedule_wake(&self, _at: u64, _waker: &Waker) {}
    }

    /// Starts counting, from 0.
    pub fn start(tim5: TIM5, rcc: &mut Rcc) {
        // Enables and resets TIM5, which leaves its auto-reload at its maximum, and sets its
        // prescaler for 1 MHz.
        let tim5 = FTimer::<TIM5, 1_000_000>::new(tim5, rcc).release();
        // An update event loads the prescaler.
        tim5.egr().write(|w| w.ug().set_bit());
        tim5.cr1().modify(|_, w| w.cen().set_bit());
    }
}
