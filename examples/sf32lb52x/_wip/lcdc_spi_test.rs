//! LCDC SPI (QSPI) Test Example
//!
//! This example tests the LCDC SPI driver with a QSPI LCD display.
//!
//! Pin configuration (matching the hardware schematic):
//! - PA0: RSTB (Reset, directly controlled via GPIO)
//! - PA2: TE (Tearing Effect input)
//! - PA3: CS (Chip Select)
//! - PA4: CLK (Clock)
//! - PA5: DIO0 (Data 0)
//! - PA6: DIO1 (Data 1)
//! - PA7: DIO2 (Data 2)
//! - PA8: DIO3 (Data 3)

#![no_std]
#![no_main]

use core::fmt::Write;
use embassy_executor::Spawner;
use embassy_time::Timer;
use heapless::String;
use sifli_hal::gpio::{Level, Output};
use sifli_hal::lcdc::{Config, LineMode, LcdcSpi, PixelFormat};
use sifli_hal::time::Hertz;
use sifli_hal::usart::{Config as UartConfig, Uart};
use {defmt_rtt as _, panic_probe as _};

/// Simple print macro using UART
macro_rules! uart_println {
    ($uart:expr, $($arg:tt)*) => {{
        let mut s: String<256> = String::new();
        let _ = core::write!(&mut s, $($arg)*);
        let _ = s.push_str("\r\n");
        let _ = $uart.blocking_write(s.as_bytes());
    }};
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    // Initialize UART for debug output
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut uart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    uart_println!(uart, "");
    uart_println!(uart, "=== LCDC SPI (QSPI) Test Starting ===");

    // Configure RSTB pin as GPIO output (directly controlled)
    let mut rstb = Output::new(p.PA0, Level::High);

    // Hardware reset sequence
    uart_println!(uart, "Performing hardware reset...");
    rstb.set_low();
    Timer::after_millis(10).await;
    rstb.set_high();
    Timer::after_millis(120).await; // Wait for LCD to stabilize after reset
    uart_println!(uart, "Hardware reset complete");

    // Configure LCDC SPI in QSPI (4-line) mode
    let config = Config {
        frequency: Hertz(10_000_000), // Start with 10 MHz for testing
        line_mode: LineMode::FourLine4Data, // QSPI mode
        pixel_format: PixelFormat::Rgb565,
        clk_polarity: false, // CPOL=0
        cs_polarity: false,  // CS active low
        dummy_cycles: 0,
    };

    uart_println!(uart, "Creating LCDC SPI driver in QSPI mode...");
    let mut lcd = LcdcSpi::new_blocking_4line(
        p.LCDC1,
        p.PA4, // CLK
        p.PA3, // CS
        p.PA5, // DIO0
        p.PA6, // DIO1
        p.PA7, // DIO2
        p.PA8, // DIO3
        config,
    );

    uart_println!(uart, "LCDC SPI initialized, line_mode={}", lcd.line_mode() as u8);

    // For most LCD displays, commands need to be sent in 1-line mode
    // Then switch to QSPI for data
    lcd.set_line_mode(LineMode::FourLine1Data);
    uart_println!(uart, "Switched to 1-line mode for commands");

    // Try reading display ID (common command 0x04 for most displays)
    uart_println!(uart, "Attempting to read display ID...");
    let mut id_buf = [0u8; 4];
    match lcd.read_data(0x04, &mut id_buf) {
        Ok(()) => {
            uart_println!(
                uart,
                "Display ID: {:02x} {:02x} {:02x} {:02x}",
                id_buf[0], id_buf[1], id_buf[2], id_buf[3]
            );
        }
        Err(_e) => {
            uart_println!(uart, "Failed to read display ID (this may be normal)");
        }
    }

    // Try common initialization sequence for ST7789/ILI9341-like displays
    uart_println!(uart, "Sending initialization commands...");

    // Software reset
    match lcd.write_command(0x01) {
        Ok(()) => {
            uart_println!(uart, "Software reset sent");
            Timer::after_millis(150).await;
        }
        Err(_) => uart_println!(uart, "Failed to send software reset"),
    }

    // Sleep out
    match lcd.write_command(0x11) {
        Ok(()) => {
            uart_println!(uart, "Sleep out command sent");
            Timer::after_millis(120).await;
        }
        Err(_) => uart_println!(uart, "Failed to send sleep out"),
    }

    // Pixel format: 16-bit RGB565
    match lcd.write_command_data(0x3A, &[0x55]) {
        Ok(()) => uart_println!(uart, "Pixel format set to RGB565"),
        Err(_) => uart_println!(uart, "Failed to set pixel format"),
    }

    // Memory access control
    match lcd.write_command_data(0x36, &[0x00]) {
        Ok(()) => uart_println!(uart, "Memory access control configured"),
        Err(_) => uart_println!(uart, "Failed to set memory access control"),
    }

    // Display ON
    match lcd.write_command(0x29) {
        Ok(()) => uart_println!(uart, "Display ON command sent"),
        Err(_) => uart_println!(uart, "Failed to turn display on"),
    }

    // Now test writing some data
    uart_println!(uart, "Testing frame data write...");

    // Set column address (0x2A) - full width example for 240px display
    let col_start: u16 = 0;
    let col_end: u16 = 239;
    match lcd.write_command_data(
        0x2A,
        &[
            (col_start >> 8) as u8,
            col_start as u8,
            (col_end >> 8) as u8,
            col_end as u8,
        ],
    ) {
        Ok(()) => uart_println!(uart, "Column address set: 0-239"),
        Err(_) => uart_println!(uart, "Failed to set column address"),
    }

    // Set row address (0x2B) - full height example for 320px display
    let row_start: u16 = 0;
    let row_end: u16 = 319;
    match lcd.write_command_data(
        0x2B,
        &[
            (row_start >> 8) as u8,
            row_start as u8,
            (row_end >> 8) as u8,
            row_end as u8,
        ],
    ) {
        Ok(()) => uart_println!(uart, "Row address set: 0-319"),
        Err(_) => uart_println!(uart, "Failed to set row address"),
    }

    // Memory write command
    match lcd.write_command(0x2C) {
        Ok(()) => uart_println!(uart, "Memory write command sent"),
        Err(_) => uart_println!(uart, "Failed to send memory write command"),
    }

    // Switch to QSPI mode for fast data transfer
    lcd.set_line_mode(LineMode::FourLine4Data);
    uart_println!(uart, "Switched to QSPI mode for data transfer");

    // Write a small test pattern (red color in RGB565)
    // RGB565 red = 0xF800
    let mut test_line = [0u8; 480]; // 240 pixels * 2 bytes

    // Fill with red
    for i in 0..240 {
        test_line[i * 2] = 0xF8;     // High byte of 0xF800
        test_line[i * 2 + 1] = 0x00; // Low byte
    }

    // Write a few lines as a test
    uart_println!(uart, "Writing test pattern (red lines)...");
    for line in 0..10 {
        match lcd.write_data_bytes(&test_line) {
            Ok(()) => {}
            Err(_) => {
                uart_println!(uart, "Failed to write line {}", line);
                break;
            }
        }
    }
    uart_println!(uart, "Test pattern write complete!");

    // Loop with different colors
    let colors: [(u8, u8, &str); 5] = [
        (0xF8, 0x00, "Red"),     // RGB565 Red
        (0x07, 0xE0, "Green"),   // RGB565 Green
        (0x00, 0x1F, "Blue"),    // RGB565 Blue
        (0xFF, 0xFF, "White"),   // RGB565 White
        (0xFF, 0xE0, "Yellow"),  // RGB565 Yellow
    ];

    let mut color_idx = 0;
    loop {
        let (hi, lo, name) = colors[color_idx];
        uart_println!(uart, "Filling screen with {} (0x{:02x}{:02x})", name, hi, lo);

        // Set window to full screen
        lcd.set_line_mode(LineMode::FourLine1Data);
        let _ = lcd.write_command_data(0x2A, &[0, 0, 0, 239]);
        let _ = lcd.write_command_data(0x2B, &[0, 0, 1, 63]); // 0-319 for 320px height
        let _ = lcd.write_command(0x2C);

        // Switch to QSPI for data
        lcd.set_line_mode(LineMode::FourLine4Data);

        // Fill with current color
        for i in 0..240 {
            test_line[i * 2] = hi;
            test_line[i * 2 + 1] = lo;
        }

        // Write all 320 lines
        let mut error_count = 0;
        for _line in 0..320 {
            if lcd.write_data_bytes(&test_line).is_err() {
                error_count += 1;
                if error_count > 5 {
                    uart_println!(uart, "Too many errors, stopping");
                    break;
                }
            }
        }

        if error_count == 0 {
            uart_println!(uart, "Screen filled successfully");
        } else {
            uart_println!(uart, "Errors during fill: {}", error_count);
        }

        color_idx = (color_idx + 1) % colors.len();
        Timer::after_millis(1000).await;
    }
}
