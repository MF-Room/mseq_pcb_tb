//! The firmware the MSeq PCB's tests run on the board. `MODE`, at build time, picks the test:
//! receive (the default), receive2, send, display, bpm, nor, fram or switch.

#![no_std]
#![no_main]

#[cfg(bpm_mode)]
mod bpm;
#[cfg(display_mode)]
mod display;
#[cfg(fram_mode)]
mod fram;
#[cfg(nor_mode)]
mod nor;
#[cfg(any(
    receive2_mode,
    not(any(bpm_mode, display_mode, send_mode, nor_mode, fram_mode, switch_mode))
))]
mod receive;
mod rtt_logger;
#[cfg(send_mode)]
mod send;
#[cfg(any(nor_mode, fram_mode))]
mod spi_bus;
#[cfg(switch_mode)]
mod switch;

use core::fmt::Write;

// Each mode builds only its own modules, so cargo would warn that the dependencies of the other
// modes are unused: `crc` is for receive and send, `rand` for send and display.
use crc as _;
use rand as _;
use rtt_logger::{LOG_LEVEL, RttLogger};
use stm32f4xx_hal::{pac, prelude::*, rcc};

/// Same as the mseq_rt kernel: 96 MHz from the 25 MHz HSE, so APB1 runs at 48 MHz.
pub const SYSCLK_MHZ: u32 = 96;

static LOGGER: RttLogger = RttLogger::new(LOG_LEVEL);

/// Ends the test with a semihosting exit: `probe-rs run` exits with 0 if `passed`, else 1, and the
/// scripts check that code. A test the host checks passes `true` once its part is done. Without a
/// debugger, the core faults here.
pub fn exit(passed: bool) -> ! {
    use cortex_m_semihosting::debug;
    debug::exit(if passed {
        debug::EXIT_SUCCESS
    } else {
        debug::EXIT_FAILURE
    });
    // Only if the debugger resumes the core.
    loop {
        cortex_m::asm::wfi();
    }
}

/// Prints the panic over RTT, then ends the test as failed, so `probe-rs run` exits at once with 1.
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    cortex_m::interrupt::disable();
    rtt_target::with_terminal_channel(|term| {
        // The probe reads the channel, so the message is not dropped if the buffer is full.
        term.set_mode(rtt_target::ChannelMode::BlockIfFull);
        writeln!(term.write(0), "{info}").ok();
    });
    exit(false)
}

#[cortex_m_rt::entry]
fn main() -> ! {
    LOGGER.init();

    let dp = pac::Peripherals::take().unwrap();
    let mut cp = cortex_m::Peripherals::take().unwrap();

    let mut rcc = dp
        .RCC
        .freeze(rcc::Config::hse(25.MHz()).sysclk(SYSCLK_MHZ.MHz()));

    cp.DCB.enable_trace();
    cp.DWT.enable_cycle_counter();

    #[cfg(bpm_mode)]
    bpm::run(dp.RTC, dp.PWR, &mut rcc);

    #[cfg(display_mode)]
    display::run(dp.I2C1, dp.GPIOB, &mut rcc);

    #[cfg(send_mode)]
    send::run(dp.USART1, dp.GPIOA, dp.GPIOB, &mut rcc);

    #[cfg(nor_mode)]
    nor::run(dp.SPI2, dp.GPIOB, &mut rcc);

    #[cfg(fram_mode)]
    fram::run(dp.SPI2, dp.GPIOB, &mut rcc);

    #[cfg(receive2_mode)]
    receive::run_in2(dp.USART2, dp.GPIOA, &mut rcc);

    #[cfg(switch_mode)]
    switch::run(dp.GPIOA, &mut rcc);

    #[cfg(not(any(
        bpm_mode,
        display_mode,
        send_mode,
        nor_mode,
        fram_mode,
        receive2_mode,
        switch_mode
    )))]
    receive::run(dp.USART1, dp.GPIOA, dp.GPIOB, &mut rcc);
}
