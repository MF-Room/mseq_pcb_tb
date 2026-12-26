use cortex_m::peripheral::DWT;
use crc::{CRC_32_ISO_HDLC, Crc};
use embedded_hal_nb::serial::Write;
use log::{debug, info};
use rand::{RngExt, SeedableRng, rngs::SmallRng};
use stm32f4xx_hal::{
    pac,
    prelude::*,
    rcc::Rcc,
    serial::{Config, Serial, config::StopBits},
};

const INTERVAL_CYCLES: u32 = crate::SYSCLK_MHZ * 1_000 * 5;
const SEED: u64 = 42;
const MESSAGE_COUNT: u32 = crate::count(1000);

static CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

pub fn run(usart1: pac::USART1, gpioa: pac::GPIOA, gpiob: pac::GPIOB, rcc: &mut Rcc) -> ! {
    let gpioa = gpioa.split(rcc);
    let gpiob = gpiob.split(rcc);
    let tx_pin = gpioa.pa15.into_alternate::<7>();
    let rx_pin = gpiob.pb3.into_alternate::<7>();

    let serial = Serial::new(
        usart1,
        (tx_pin, rx_pin),
        Config::default()
            .baudrate(31_250.bps())
            .wordlength_8()
            .parity_none()
            .stopbits(StopBits::STOP1),
        rcc,
    )
    .unwrap();

    let (mut tx, _) = serial.split();

    debug!("Send mode: {} messages", MESSAGE_COUNT);

    let mut rng = SmallRng::seed_from_u64(SEED);
    let mut digest = CRC32.digest();
    let mut bytes: u32 = 0;

    for i in 0..MESSAGE_COUNT {
        let msg = [
            0x90 | rng.random_range(0u8..=15),
            rng.random_range(0u8..=127),
            rng.random_range(1u8..=127),
        ];
        for &b in &msg {
            nb::block!(tx.write(b)).ok();
        }
        digest.update(&msg);
        bytes += msg.len() as u32;
        debug!("Sent {}/{}", i + 1, MESSAGE_COUNT);

        let t = DWT::cycle_count();
        while DWT::cycle_count().wrapping_sub(t) < INTERVAL_CYCLES {}
    }

    info!("Sent {:#010X} ({} bytes)", digest.finalize(), bytes);
    // The host checks the CRC.
    crate::exit(true)
}
