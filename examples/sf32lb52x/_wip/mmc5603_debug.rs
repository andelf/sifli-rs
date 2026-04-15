#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Timer;
use embedded_io::Write;
use sifli_hal::i2c::{Config as I2cConfig, I2c};
use sifli_hal::time::Hertz;
use sifli_hal::usart::{Config as UartConfig, Uart};
use {defmt_rtt as _, panic_probe as _};
use sifli_hal as hal;
use hal::gpio;

/// MMC5603 Debug - Raw register access
const MMC5603_ADDR: u8 = 0x30;

// Register addresses (from datasheet)
const REG_XOUT_0: u8 = 0x00;
const REG_STATUS: u8 = 0x18;  // Status register (might also be called Status1)
const REG_CTRL0: u8 = 0x1B;   // Internal Control Register 0 (not 0x1A!)
const REG_CTRL1: u8 = 0x1C;
const REG_CTRL2: u8 = 0x1D;

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    // Enable sensor power
    let mut en1 = gpio::Output::new(p.PA38, gpio::Level::Low);
    en1.set_high();
    let mut en2 = gpio::Output::new(p.PA30, gpio::Level::Low);
    en2.set_high();
    Timer::after_millis(10).await;

    // Setup UART
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\n=== MMC5603 Debug ===\n");

    // Setup I2C
    let mut i2c_config = I2cConfig::default();
    i2c_config.frequency = Hertz(100_000);
    let mut i2c = I2c::new_blocking(p.I2C3, p.PA40, p.PA39, i2c_config);

    // Step 1: Read WHO_AM_I
    let _ = writeln!(usart, "Step 1: Read WHO_AM_I");
    let mut chip_id = [0u8; 1];
    match i2c.blocking_write_read(MMC5603_ADDR, &[0x39], &mut chip_id) {
        Ok(_) => {
            let _ = writeln!(usart, "  WHO_AM_I = 0x{:02X} (expected 0x10)", chip_id[0]);
        }
        Err(e) => {
            let _ = writeln!(usart, "  Error: {:?}", e);
        }
    }

    // Step 2: Software reset (CTRL1)
    let _ = writeln!(usart, "\nStep 2: Software reset");
    match i2c.blocking_write(MMC5603_ADDR, &[REG_CTRL1, 0x80]) {
        Ok(_) => {
            let _ = writeln!(usart, "  Reset command sent");
        }
        Err(e) => {
            let _ = writeln!(usart, "  Error: {:?}", e);
        }
    }
    Timer::after_millis(20).await;

    // Step 3: SET operation (CTRL0 = 0x1B per datasheet!)
    let _ = writeln!(usart, "\nStep 3: SET operation");
    match i2c.blocking_write(MMC5603_ADDR, &[REG_CTRL0, 0x08]) {
        Ok(_) => {
            let _ = writeln!(usart, "  SET command sent");
        }
        Err(e) => {
            let _ = writeln!(usart, "  Error: {:?}", e);
        }
    }
    Timer::after_millis(1).await;

    // Step 4: RESET operation
    let _ = writeln!(usart, "\nStep 4: RESET operation");
    match i2c.blocking_write(MMC5603_ADDR, &[REG_CTRL0, 0x10]) {
        Ok(_) => {
            let _ = writeln!(usart, "  RESET command sent");
        }
        Err(e) => {
            let _ = writeln!(usart, "  Error: {:?}", e);
        }
    }
    Timer::after_millis(1).await;

    // Step 5: Disable continuous mode (CTRL1 = 0)
    let _ = writeln!(usart, "\nStep 5: Configure CTRL1 (disable CMM)");
    match i2c.blocking_write(MMC5603_ADDR, &[REG_CTRL1, 0x00]) {
        Ok(_) => {
            let _ = writeln!(usart, "  CTRL2 = 0x00");
        }
        Err(e) => {
            let _ = writeln!(usart, "  Error: {:?}", e);
        }
    }

    // Step 6: Read all control registers before measurement
    let _ = writeln!(usart, "\nStep 6: Read control registers");
    let mut ctrl0 = [0u8; 1];
    let mut ctrl1 = [0u8; 1];
    let mut ctrl2 = [0u8; 1];
    let mut status = [0u8; 1];
    
    let _ = i2c.blocking_write_read(MMC5603_ADDR, &[REG_CTRL0], &mut ctrl0);
    let _ = i2c.blocking_write_read(MMC5603_ADDR, &[REG_CTRL1], &mut ctrl1);
    let _ = i2c.blocking_write_read(MMC5603_ADDR, &[REG_CTRL2], &mut ctrl2);
    let _ = i2c.blocking_write_read(MMC5603_ADDR, &[REG_STATUS], &mut status);
    
    let _ = writeln!(usart, "  CTRL0 = 0x{:02X}", ctrl0[0]);
    let _ = writeln!(usart, "  CTRL1 = 0x{:02X}", ctrl1[0]);
    let _ = writeln!(usart, "  CTRL2 = 0x{:02X}", ctrl2[0]);
    let _ = writeln!(usart, "  STATUS = 0x{:02X}", status[0]);
    
    // Step 7: Trigger measurement and read
    for i in 0..5 {
        let _ = writeln!(usart, "\n=== Measurement {} ===", i);
        
        // Clear any pending status by reading data registers first to clear any stale data
        let mut dummy = [0u8; 9];
        let _ = i2c.blocking_write_read(MMC5603_ADDR, &[REG_XOUT_0], &mut dummy);
        
        // Trigger measurement with Auto_SR_en (0x21 = TM_M + Auto_SR_en)
        let _ = writeln!(usart, "Triggering measurement (CTRL0=0x21)...");
        match i2c.blocking_write(MMC5603_ADDR, &[REG_CTRL0, 0x21]) {
            Ok(_) => {
                let _ = writeln!(usart, "  TM_M + Auto_SR_en sent");
            }
            Err(e) => {
                let _ = writeln!(usart, "  Error: {:?}", e);
            }
        }
        
        // Wait and poll STATUS
        let mut status = [0u8; 1];
        let mut done = false;
        for attempt in 0..100 {
            Timer::after_millis(2).await;
            match i2c.blocking_write_read(MMC5603_ADDR, &[REG_STATUS], &mut status) {
                Ok(_) => {
                    if (status[0] & 0x02) != 0 {  // bit 1 (Meas_M_Done)
                        let _ = writeln!(usart, "  Measurement done after {}ms", attempt * 2);
                        let _ = writeln!(usart, "  STATUS = 0x{:02X}", status[0]);
                        done = true;
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        if !done {
            let _ = writeln!(usart, "  Measurement timeout! Final STATUS = 0x{:02X}", status[0]);
        }
        
        // Read data
        let mut data = [0u8; 9];
        match i2c.blocking_write_read(MMC5603_ADDR, &[REG_XOUT_0], &mut data) {
            Ok(_) => {
                let _ = writeln!(usart, "  Raw data:");
                let _ = writeln!(usart, "    {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X}",
                    data[0], data[1], data[2], data[3], data[4],
                    data[5], data[6], data[7], data[8]);
                
                // Parse
                let x_raw = ((data[0] as u32) << 12) | ((data[1] as u32) << 4) | ((data[6] as u32) >> 4);
                let y_raw = ((data[2] as u32) << 12) | ((data[3] as u32) << 4) | ((data[7] as u32) >> 4);
                let z_raw = ((data[4] as u32) << 12) | ((data[5] as u32) << 4) | ((data[8] as u32) >> 4);
                
                let _ = writeln!(usart, "  Parsed (raw): X={} Y={} Z={}", x_raw, y_raw, z_raw);
                
                let x = (x_raw as i32) - 524288;
                let y = (y_raw as i32) - 524288;
                let z = (z_raw as i32) - 524288;
                
                let x_ut = (x as f32) * 0.00625;
                let y_ut = (y as f32) * 0.00625;
                let z_ut = (z as f32) * 0.00625;
                
                let _ = writeln!(usart, "  Result: X={:.2}µT Y={:.2}µT Z={:.2}µT", x_ut, y_ut, z_ut);
            }
            Err(e) => {
                let _ = writeln!(usart, "  Error reading data: {:?}", e);
            }
        }
        
        Timer::after_secs(1).await;
    }

    loop {
        Timer::after_secs(1).await;
    }
}

