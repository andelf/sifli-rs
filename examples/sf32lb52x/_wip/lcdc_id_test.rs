//! LCDC ID Reading Test - Try multiple methods to verify SPI communication
//!
//! This test tries different ways to read LCD ID to verify SPI is working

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
use sifli_hal::pac;
use {defmt_rtt as _, panic_probe as _};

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

    // Initialize UART
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut uart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    uart_println!(uart, "");
    uart_println!(uart, "=== LCDC ID Reading Test ===");

    // Power up sequence
    uart_println!(uart, "");
    uart_println!(uart, "Step 1: Power up LCD");
    let _pa26_pwr = Output::new(p.PA26, Level::High);
    Timer::after_millis(10).await;
    let _pa38_pwr = Output::new(p.PA38, Level::High);
    Timer::after_millis(10).await;
    let _vadd_en = Output::new(p.PA1, Level::High);
    Timer::after_millis(10).await;
    uart_println!(uart, "  Power pins enabled");

    // Initialize LCDC first (before reset, as per C SDK)
    uart_println!(uart, "");
    uart_println!(uart, "Step 2: Initialize LCDC");
    
    let config = Config {
        frequency: Hertz(10_000_000), // Start slow for debugging
        line_mode: LineMode::FourLine4Data,
        pixel_format: PixelFormat::Rgb565,
        clk_polarity: false,
        cs_polarity: false,
        dummy_cycles: 0,
    };

    let lcd = LcdcSpi::new_blocking_4line(
        p.LCDC1,
        p.PA4, p.PA3, p.PA5, p.PA6, p.PA7, p.PA8,
        config,
    );
    drop(lcd); // Drop it so we can access registers directly

    uart_println!(uart, "  LCDC initialized");

    // Hardware reset
    uart_println!(uart, "");
    uart_println!(uart, "Step 3: Hardware reset");
    let mut rstb = Output::new(p.PA0, Level::High);
    Timer::after_millis(10).await;
    rstb.set_low();
    Timer::after_millis(10).await;
    rstb.set_high();
    Timer::after_millis(120).await;
    uart_println!(uart, "  Reset complete");

    // Check register status
    uart_println!(uart, "");
    uart_println!(uart, "Step 4: Check LCDC registers");
    let lcdc = pac::LCDC1;
    let rcc = pac::HPSYS_RCC;
    
    uart_println!(uart, "  ENR1.LCDC1: {}", rcc.enr1().read().lcdc1());
    uart_println!(uart, "  SETTING.auto_gate_en: {}", lcdc.setting().read().auto_gate_en());
    uart_println!(uart, "  LCD_IF_CONF.lcd_rstb: {}", lcdc.lcd_if_conf().read().lcd_rstb());
    uart_println!(uart, "  SPI_IF_CONF: 0x{:08x}", lcdc.spi_if_conf().read().0);

    uart_println!(uart, "");
    uart_println!(uart, "===========================================");
    uart_println!(uart, "=== ID Reading Tests ===");
    uart_println!(uart, "===========================================");

    // Test 1: Try different line modes
    uart_println!(uart, "");
    uart_println!(uart, "Test 1: Line mode 0 (1-wire)");
    test_read_id_line_mode(&mut uart, 0).await;

    uart_println!(uart, "");
    uart_println!(uart, "Test 2: Line mode 1 (2-wire)");
    test_read_id_line_mode(&mut uart, 1).await;

    uart_println!(uart, "");
    uart_println!(uart, "Test 3: Line mode 2 (4-wire QSPI)");
    test_read_id_line_mode(&mut uart, 2).await;

    // Test 4: QSPI protocol with 0x03 prefix
    uart_println!(uart, "");
    uart_println!(uart, "Test 4: QSPI protocol [0x03, 0x04] + read");
    test_read_id_qspi_protocol(&mut uart).await;

    // Test 5: Simple single byte command
    uart_println!(uart, "");
    uart_println!(uart, "Test 5: Single byte 0x04 command");
    test_read_id_simple(&mut uart).await;

    // Test 6: Try reading without any command
    uart_println!(uart, "");
    uart_println!(uart, "Test 6: Direct read (no command)");
    test_direct_read(&mut uart).await;

    uart_println!(uart, "");
    uart_println!(uart, "===========================================");
    uart_println!(uart, "All tests complete");
    uart_println!(uart, "===========================================");

    loop {
        Timer::after_millis(5000).await;
    }
}

async fn test_read_id_line_mode(uart: &mut Uart<'_, sifli_hal::peripherals::USART1, sifli_hal::mode::Blocking>, line_mode: u8) {
    let lcdc = pac::LCDC1;
    
    // Set line mode
    lcdc.spi_if_conf().modify(|w| w.set_line(line_mode));
    Timer::after_micros(10).await;
    
    // Send command 0x04
    lcdc.spi_if_conf().modify(|w| {
        w.set_wr_len(0);  // 1 byte
        w.set_spi_cs_auto_dis(false);  // Keep CS active
    });
    lcdc.lcd_wr().write(|w| w.set_data(0x04 << 24));
    lcdc.lcd_single().write(|w| {
        w.set_type_(false);  // Command
        w.set_wr_trig(true);
    });
    
    // Wait for command to send
    wait_busy();
    Timer::after_micros(50).await;
    
    // Try to read 3 bytes
    lcdc.spi_if_conf().modify(|w| {
        w.set_rd_len(2);  // 3 bytes
        w.set_spi_cs_auto_dis(true);  // Release CS after read
    });
    lcdc.lcd_single().write(|w| {
        w.set_type_(true);  // Data
        w.set_rd_trig(true);
    });
    
    wait_busy();
    Timer::after_micros(10).await;
    
    let lcd_rd = lcdc.lcd_rd().read().0;
    uart_println!(uart, "  Result: 0x{:08x} [{:02x} {:02x} {:02x}]", 
        lcd_rd,
        (lcd_rd >> 16) & 0xFF,
        (lcd_rd >> 8) & 0xFF,
        lcd_rd & 0xFF
    );
}

async fn test_read_id_qspi_protocol(uart: &mut Uart<'_, sifli_hal::peripherals::USART1, sifli_hal::mode::Blocking>) {
    let lcdc = pac::LCDC1;
    
    // Set QSPI mode
    lcdc.spi_if_conf().modify(|w| w.set_line(2));
    Timer::after_micros(10).await;
    
    // Send [0x03, 0x04] as command packet
    lcdc.spi_if_conf().modify(|w| {
        w.set_wr_len(1);  // 2 bytes
        w.set_spi_cs_auto_dis(false);
    });
    lcdc.lcd_wr().write(|w| w.set_data((0x03u32 << 24) | (0x04u32 << 16)));
    lcdc.lcd_single().write(|w| {
        w.set_type_(false);
        w.set_wr_trig(true);
    });
    
    wait_busy();
    Timer::after_micros(50).await;
    
    // Read response
    lcdc.spi_if_conf().modify(|w| {
        w.set_rd_len(2);  // 3 bytes
        w.set_spi_cs_auto_dis(true);
    });
    lcdc.lcd_single().write(|w| {
        w.set_type_(true);
        w.set_rd_trig(true);
    });
    
    wait_busy();
    Timer::after_micros(10).await;
    
    let lcd_rd = lcdc.lcd_rd().read().0;
    uart_println!(uart, "  Result: 0x{:08x} [{:02x} {:02x} {:02x}]", 
        lcd_rd,
        (lcd_rd >> 16) & 0xFF,
        (lcd_rd >> 8) & 0xFF,
        lcd_rd & 0xFF
    );
}

async fn test_read_id_simple(uart: &mut Uart<'_, sifli_hal::peripherals::USART1, sifli_hal::mode::Blocking>) {
    let lcdc = pac::LCDC1;
    
    // Use line mode 0 (1-wire)
    lcdc.spi_if_conf().modify(|w| w.set_line(0));
    Timer::after_micros(10).await;
    
    // Just send 0x04 and read
    lcdc.spi_if_conf().modify(|w| w.set_wr_len(0));
    lcdc.spi_if_conf().modify(|w| w.set_spi_cs_auto_dis(false));
    
    lcdc.lcd_wr().write(|w| w.set_data(0x04 << 24));
    lcdc.lcd_single().write(|w| {
        w.set_type_(false);
        w.set_wr_trig(true);
    });
    
    wait_busy();
    Timer::after_micros(50).await;
    
    lcdc.spi_if_conf().modify(|w| w.set_rd_len(2));
    lcdc.spi_if_conf().modify(|w| w.set_spi_cs_auto_dis(true));
    lcdc.lcd_single().write(|w| {
        w.set_type_(true);
        w.set_rd_trig(true);
    });
    
    wait_busy();
    
    let lcd_rd = lcdc.lcd_rd().read().0;
    uart_println!(uart, "  Result: 0x{:08x} [{:02x} {:02x} {:02x}]", 
        lcd_rd,
        (lcd_rd >> 16) & 0xFF,
        (lcd_rd >> 8) & 0xFF,
        lcd_rd & 0xFF
    );
}

async fn test_direct_read(uart: &mut Uart<'_, sifli_hal::peripherals::USART1, sifli_hal::mode::Blocking>) {
    let lcdc = pac::LCDC1;
    
    // Try to read directly without command
    lcdc.spi_if_conf().modify(|w| {
        w.set_line(2);
        w.set_rd_len(2);
        w.set_spi_cs_auto_dis(true);
    });
    
    lcdc.lcd_single().write(|w| {
        w.set_type_(true);
        w.set_rd_trig(true);
    });
    
    wait_busy();
    
    let lcd_rd = lcdc.lcd_rd().read().0;
    uart_println!(uart, "  Result: 0x{:08x} [{:02x} {:02x} {:02x}]", 
        lcd_rd,
        (lcd_rd >> 16) & 0xFF,
        (lcd_rd >> 8) & 0xFF,
        lcd_rd & 0xFF
    );
}

fn wait_busy() {
    let lcdc = pac::LCDC1;
    let mut timeout = 100_000u32;
    while lcdc.lcd_single().read().lcd_busy() {
        timeout = timeout.saturating_sub(1);
        if timeout == 0 {
            break;
        }
    }
}

