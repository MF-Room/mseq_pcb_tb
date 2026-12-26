use crate::midi_crc::MessageCrc;
use cortex_m::peripheral::DWT;
use embedded_hal_nb::serial::Read;
use log::{debug, trace};
use stm32f4xx_hal::{
    pac,
    prelude::*,
    rcc::Rcc,
    serial::{Config, Serial, config::StopBits},
};

const WATCHDOG_CYCLES: u32 = crate::SYSCLK_MHZ * 1_000 * 2_000;

/// MIDI SYNC: USART1 RX on PB3. MIDI THRU copies this line in hardware.
#[cfg(midi_sync_mode)]
pub fn run_sync(usart1: pac::USART1, gpioa: pac::GPIOA, gpiob: pac::GPIOB, rcc: &mut Rcc) -> ! {
    let gpioa = gpioa.split(rcc);
    let gpiob = gpiob.split(rcc);
    let tx_pin = gpioa.pa15.into_alternate::<7>();
    let rx_pin = gpiob.pb3.into_alternate::<7>();

    let serial = Serial::new(usart1, (tx_pin, rx_pin), midi_config(), rcc).unwrap();
    let (_, rx) = serial.split();

    debug!("Receive mode (MIDI SYNC)");
    receive(rx)
}

/// MIDI IN: USART2 RX on PA3. There is no TX pin on this port.
#[cfg(midi_in_mode)]
pub fn run_in(usart2: pac::USART2, gpioa: pac::GPIOA, rcc: &mut Rcc) -> ! {
    let gpioa = gpioa.split(rcc);
    let rx_pin = gpioa.pa3.into_alternate::<7>();

    let rx = Serial::rx(usart2, rx_pin, midi_config(), rcc).unwrap();

    debug!("Receive mode (MIDI IN)");
    receive(rx)
}

/// 31 250 baud, 8N1.
fn midi_config() -> Config {
    Config::default()
        .baudrate(31_250.bps())
        .wordlength_8()
        .parity_none()
        .stopbits(StopBits::STOP1)
}

/// Computes a CRC32 over the received channel message bytes and logs it once
/// nothing has arrived for the watchdog period.
fn receive(mut rx: impl Read<u8>) -> ! {
    let mut crc = MessageCrc::new();
    let mut last_rx: Option<u32> = None;

    loop {
        match rx.read() {
            Ok(byte) => {
                if crc.update(byte) {
                    if crc.count() == 1 {
                        debug!("Receiving");
                    }
                    last_rx = Some(DWT::cycle_count());
                    trace!("byte {}: {:#04X}", crc.count(), byte);
                }
            }
            Err(nb::Error::WouldBlock) => {
                if let Some(t) = last_rx
                    && DWT::cycle_count().wrapping_sub(t) >= WATCHDOG_CYCLES
                {
                    crc.finish();
                }
            }
            Err(nb::Error::Other(_)) => {}
        }
    }
}
