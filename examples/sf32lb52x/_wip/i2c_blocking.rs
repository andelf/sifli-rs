#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_time::Timer;
use embedded_io::Write;
use sifli_hal::i2c::{Config as I2cConfig, I2c};
use sifli_hal::time::Hertz;
use sifli_hal::usart::{Config as UartConfig, Uart};
use {defmt_rtt as _, panic_probe as _};

/// I2C blocking example
/// 
/// Hardware setup:
/// - SCL: PA40 (I2C3)
/// - SDA: PA39 (I2C3)
/// - UART: PA18(TX), PA19(RX) for debug output
/// - Connect I2C device (e.g., EEPROM at address 0x50)
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());
    
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 115200;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\n=== I2C Blocking Example ===");

    // Configure I2C3 at 100 kHz (standard mode)
    let mut i2c_config = I2cConfig::default();
    i2c_config.frequency = Hertz(100_000);
    
    // PA40: SCL, PA39: SDA (correct order for I2c::new_blocking)
    let mut i2c = I2c::new_blocking(p.I2C3, p.PA40, p.PA39, i2c_config);

    let _ = writeln!(usart, "I2C3 initialized (SCL=PA40, SDA=PA39, 100kHz)");

    // Example 1: Scan I2C bus for devices
    let _ = writeln!(usart, "\nScanning I2C bus (0x08-0x77)...");
    let mut device_count = 0;
    
    for addr in 0x08..=0x77 {
        // Try to write zero bytes to probe the device
        match i2c.blocking_write(addr, &[]) {
            Ok(_) => {
                let _ = writeln!(usart, "  Found device at 0x{:02X}", addr);
                device_count += 1;
            }
            Err(_) => {
                // No device or NACK, silent
            }
        }
    }
    
    if device_count == 0 {
        let _ = writeln!(usart, "No I2C devices found on the bus");
    } else {
        let _ = writeln!(usart, "Found {} device(s)", device_count);
    }

    // Example 2: Communicate with EEPROM at 0x50 (if present)
    const EEPROM_ADDR: u8 = 0x50;
    
    let _ = writeln!(usart, "\nTesting EEPROM at 0x{:02X}...", EEPROM_ADDR);
    
    // Write data to EEPROM
    let write_data = [
        0x00, 0x00, // Memory address (16-bit)
        b'H', b'e', b'l', b'l', b'o', // Data to write
    ];
    
    match i2c.blocking_write(EEPROM_ADDR, &write_data) {
        Ok(_) => {
            let _ = writeln!(usart, "  Write successful");
            // EEPROM needs time to complete write cycle
            Timer::after_millis(10).await;
        }
        Err(e) => {
            let _ = writeln!(usart, "  Write failed: {:?}", e);
        }
    }

    // Read back data from EEPROM using write-read transaction
    let mem_addr = [0x00, 0x00]; // Memory address to read from
    let mut read_buf = [0u8; 5];
    
    match i2c.blocking_write_read(EEPROM_ADDR, &mem_addr, &mut read_buf) {
        Ok(_) => {
            let _ = writeln!(usart, "  Read successful: {:02X?}", read_buf);
            if let Ok(s) = core::str::from_utf8(&read_buf) {
                let _ = writeln!(usart, "  As string: {}", s);
            }
        }
        Err(e) => {
            let _ = writeln!(usart, "  Read failed: {:?}", e);
        }
    }

    // Example 3: Continuous polling loop
    let _ = writeln!(usart, "\nEntering continuous polling loop...");
    
    loop {
        // Periodically check if device is still responding
        match i2c.blocking_write(EEPROM_ADDR, &[]) {
            Ok(_) => {
                let _ = writeln!(usart, "Device 0x{:02X} is alive", EEPROM_ADDR);
            }
            Err(e) => {
                let _ = writeln!(usart, "Device 0x{:02X} error: {:?}", EEPROM_ADDR, e);
            }
        }
        
        Timer::after_secs(2).await;
    }
}

