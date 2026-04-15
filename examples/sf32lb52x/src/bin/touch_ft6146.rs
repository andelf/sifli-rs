//! FT6146 Touch Controller Demo
//!
//! Reads touch events from FT6146 (FocalTech FT6x36 family) via I2C1
//! and prints coordinates over UART.
//!
//! Uses the `ft6x36` crate (embedded-hal 1.0).
//!
//! Pins:
//!   I2C1: PA33 (SDA), PA37 (SCL)
//!   PA9:  RSTN (active LOW reset)
//!   PA41: INT  (active LOW interrupt)
//!
//! Power: Touch panel shares power with LCD (PA26=3V3, PA38=VSYS)

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;

use embassy_executor::Spawner;
use embassy_time::Timer;
use embedded_io::Write;

use sifli_hal::gpio::{self, Input, Output, Pull};
use sifli_hal::i2c::{self, I2c};
use sifli_hal::usart::{Config as UartConfig, Uart};

use ft6x36::{Ft6x36, Dimension};

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(sifli_hal::Config::default());

    // UART debug output (1Mbps)
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1_000_000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();
    let _ = writeln!(usart, "\r\n=== FT6146 Touch Demo (ft6x36 crate) ===");

    // Power: touch shares power rails with LCD
    let _pa26_pwr = Output::new(p.PA26, gpio::Level::High); // 3V3
    let _pa38_pwr = Output::new(p.PA38, gpio::Level::High); // VSYS
    Timer::after_millis(10).await;
    let _ = writeln!(usart, "Power enabled (PA26+PA38).");

    // Reset: LOW(5ms) → HIGH → wait 80ms (per SDK ft6146.c)
    let mut rst = Output::new(p.PA9, gpio::Level::Low);
    Timer::after_millis(5).await;
    rst.set_high();
    Timer::after_millis(80).await;
    let _ = writeln!(usart, "Reset done.");

    // INT pin (active LOW)
    let mut int_pin = Input::new(p.PA41, Pull::Up);

    // I2C1: PA37 (SCL), PA33 (SDA)
    let i2c = I2c::new_blocking(p.I2C1, p.PA37, p.PA33, i2c::Config::default());

    // Create ft6x36 driver (390x450 = CO5300 AMOLED)
    let mut touch = Ft6x36::new(i2c, Dimension(390, 450));

    // Init and print chip info
    match touch.init() {
        Ok(()) => {
            if let Some(info) = touch.get_info() {
                let _ = writeln!(usart, "Chip info: {:?}", defmt::Debug2Format(&info));
            }
        }
        Err(_) => {
            let _ = writeln!(usart, "I2C FAILED - check wiring");
            loop { Timer::after_millis(1000).await; }
        }
    }

    // Configure gesture params (firmware defaults them to 0, re-enable)
    let _ = touch.set_gesture_minimum_angle(0x0A);
    let _ = touch.set_gesture_offset_left_right(0x19);
    let _ = touch.set_gesture_offset_up_down(0x19);
    let _ = touch.set_gesture_distance_left_right(0x19);
    let _ = touch.set_gesture_distance_up_down(0x19);
    let _ = touch.set_gesture_distance_zoom(0x32);

    let _ = writeln!(usart, "Ready. Touch the screen!\r\n");

    // Main loop
    loop {
        int_pin.wait_for_falling_edge().await;

        match touch.get_touch_event() {
            Ok(evt) => {
                let _ = writeln!(usart, "{:?}", defmt::Debug2Format(&evt));
            }
            Err(_) => {
                let _ = writeln!(usart, "I2C err");
                Timer::after_millis(100).await;
            }
        }
    }
}
