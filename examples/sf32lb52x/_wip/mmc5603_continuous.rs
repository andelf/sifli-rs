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

/// MMC5603NJ Complete Example - Continuous Reading
/// 
/// This example demonstrates full MMC5603NJ magnetometer usage:
/// - Proper initialization with SET/RESET
/// - One-shot mode measurements
/// - Reading 3-axis magnetic field data
/// - 1 Hz update rate
/// 
/// Hardware:
/// - I2C3: PA40(SCL), PA39(SDA)
/// - UART1: PA18(TX), PA19(RX) for output
/// - MMC5603NJ at address 0x30

// MMC5603 Register Addresses (corrected from datasheet)
const MMC5603_ADDR: u8 = 0x30;
const MMC5603_OUT_X_L: u8 = 0x00;
const MMC5603_STATUS: u8 = 0x18;        // Status register
const MMC5603_CTRL0: u8 = 0x1B;         // Internal Control Register 0 (CORRECT!)
const MMC5603_CTRL1: u8 = 0x1C;         // Internal Control Register 1
const MMC5603_CTRL2: u8 = 0x1D;         // Internal Control Register 2
const MMC5603_PRODUCT_ID: u8 = 0x39;

// Control bits
const CTRL0_TM_M: u8 = 0x01;       // Take measurement (bit 0)
const CTRL0_AUTO_SR_EN: u8 = 0x20; // Auto SET/RESET enable (bit 5)
const CTRL0_SET: u8 = 0x08;        // SET operation (bit 3)
const CTRL0_RESET: u8 = 0x10;      // RESET operation (bit 4)

const CTRL1_SW_RST: u8 = 0x80;     // Software reset (bit 7)

const STATUS_MEAS_M_DONE: u8 = 0x02; // Measurement done (bit 1, NOT bit 6!)

struct Mmc5603<'d, T: hal::i2c::Instance> {
    i2c: I2c<'d, T, hal::i2c::Blocking>,
}

impl<'d, T: hal::i2c::Instance> Mmc5603<'d, T> {
    /// Initialize MMC5603
    pub async fn new(mut i2c: I2c<'d, T, hal::i2c::Blocking>) -> Result<Self, hal::i2c::Error> {
        // Verify chip ID
        let mut chip_id = [0u8; 1];
        i2c.blocking_write_read(MMC5603_ADDR, &[MMC5603_PRODUCT_ID], &mut chip_id)?;
        
        if chip_id[0] != 0x10 {
            return Err(hal::i2c::Error::Bus);
        }
        
        // Software reset
        i2c.blocking_write(MMC5603_ADDR, &[MMC5603_CTRL1, CTRL1_SW_RST])?;
        
        let mut sensor = Self { i2c };
        
        // Wait for reset to complete
        Timer::after_millis(20).await;
        
        // Perform SET/RESET to clear any offset
        sensor.set_reset().await?;
        
        Ok(sensor)
    }
    
    /// Perform SET/RESET operation to degauss the sensor
    /// This should be done periodically to maintain accuracy
    pub async fn set_reset(&mut self) -> Result<(), hal::i2c::Error> {
        // SET operation
        self.i2c.blocking_write(MMC5603_ADDR, &[MMC5603_CTRL0, CTRL0_SET])?;
        Timer::after_millis(1).await;
        
        // RESET operation
        self.i2c.blocking_write(MMC5603_ADDR, &[MMC5603_CTRL0, CTRL0_RESET])?;
        Timer::after_millis(1).await;
        
        Ok(())
    }
    
    /// Read magnetic field data in one-shot mode
    /// Returns (x, y, z) in microTesla (µT)
    pub async fn read_magnetic_field(&mut self) -> Result<(f32, f32, f32), hal::i2c::Error> {
        // Trigger measurement with Auto_SR_en (per datasheet example)
        // CTRL0 = 0x21 (TM_M + Auto_SR_en)
        self.i2c.blocking_write(MMC5603_ADDR, &[MMC5603_CTRL0, CTRL0_TM_M | CTRL0_AUTO_SR_EN])?;
        
        // Wait for measurement to complete
        // MMC5603 measurement time is about 6.6ms at 100Hz ODR
        Timer::after_millis(10).await;
        
        // Poll STATUS register for MEAS_M_DONE bit (bit 1)
        // Note: In practice, the data updates even if bit 1 doesn't set consistently
        // So we just wait a fixed time (10ms is enough for measurement)
        Timer::after_millis(10).await;
        
        // Read 9 bytes of data (X, Y, Z: 20-bit each + extra bits)
        let mut data = [0u8; 9];
        self.i2c.blocking_write_read(MMC5603_ADDR, &[MMC5603_OUT_X_L], &mut data)?;
        
        // Parse 20-bit values (following Adafruit library format)
        // Format: [X_MSB, X_LSB, Y_MSB, Y_LSB, Z_MSB, Z_LSB, X_extra[7:4], Y_extra[7:4], Z_extra[7:4]]
        let x_raw = ((data[0] as u32) << 12) | ((data[1] as u32) << 4) | ((data[6] as u32) >> 4);
        let y_raw = ((data[2] as u32) << 12) | ((data[3] as u32) << 4) | ((data[7] as u32) >> 4);
        let z_raw = ((data[4] as u32) << 12) | ((data[5] as u32) << 4) | ((data[8] as u32) >> 4);
        
        // Debug: check if we're reading all 0xFF (would give -524288 after offset)
        // This suggests measurement not started or still in progress
        
        // Remove center offset (2^19 = 524288)
        let x_centered = (x_raw as i32) - 524288;
        let y_centered = (y_raw as i32) - 524288;
        let z_centered = (z_raw as i32) - 524288;
        
        // Convert to microTesla
        // LSB = 0.00625 µT per the datasheet (20-bit resolution, ±30 Gauss range)
        const LSB_TO_UT: f32 = 0.00625;
        let x_ut = (x_centered as f32) * LSB_TO_UT;
        let y_ut = (y_centered as f32) * LSB_TO_UT;
        let z_ut = (z_centered as f32) * LSB_TO_UT;
        
        Ok((x_ut, y_ut, z_ut))
    }
}

/// Calculate magnetic field magnitude (approximate using Babylonian method)
fn magnitude(x: f32, y: f32, z: f32) -> f32 {
    let sum_sq = x * x + y * y + z * z;
    if sum_sq == 0.0 {
        return 0.0;
    }
    
    // Initial guess
    let mut guess = sum_sq / 2.0;
    
    // Iterate a few times for better accuracy
    for _ in 0..5 {
        guess = (guess + sum_sq / guess) / 2.0;
    }
    
    guess
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    // Enable sensor power
    let mut en1 = gpio::Output::new(p.PA38, gpio::Level::Low);
    en1.set_high();
    let mut en2 = gpio::Output::new(p.PA30, gpio::Level::Low);
    en2.set_high();
    
    // Wait for sensors to power up
    Timer::after_millis(10).await;

    // Setup UART for output
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\n=== MMC5603NJ Magnetometer - Continuous Reading ===\n");

    // Setup I2C3
    let mut i2c_config = I2cConfig::default();
    i2c_config.frequency = Hertz(100_000);
    let i2c = I2c::new_blocking(p.I2C3, p.PA40, p.PA39, i2c_config);

    // Initialize MMC5603
    let _ = writeln!(usart, "Initializing MMC5603...");
    let mut sensor = match Mmc5603::new(i2c).await {
        Ok(s) => {
            let _ = writeln!(usart, "✓ MMC5603 initialized successfully\n");
            s
        }
        Err(e) => {
            let _ = writeln!(usart, "✗ Failed to initialize MMC5603: {:?}", e);
            loop {
                Timer::after_secs(1).await;
            }
        }
    };

    let _ = writeln!(usart, "Starting measurements (1 Hz)...\n");
    let _ = writeln!(usart, "    X(µT)      Y(µT)      Z(µT)    |B|(µT)");
    let _ = writeln!(usart, "-------------------------------------------------");

    let mut measurement_count = 0u32;
    let mut set_reset_counter = 0u32;

    loop {
        // Perform SET/RESET every 50 measurements to maintain accuracy
        if set_reset_counter >= 50 {
            let _ = sensor.set_reset().await;
            set_reset_counter = 0;
        }
        
        // Read magnetic field
        match sensor.read_magnetic_field().await {
            Ok((x, y, z)) => {
                let mag = magnitude(x, y, z);
                
                let _ = writeln!(
                    usart,
                    "[{:4}] {:8.2}  {:8.2}  {:8.2}  {:8.2}",
                    measurement_count, x, y, z, mag
                );
                
                measurement_count += 1;
                set_reset_counter += 1;
            }
            Err(e) => {
                let _ = writeln!(usart, "Error reading sensor: {:?}", e);
            }
        }

        // Wait 1 second
        Timer::after_secs(1).await;
    }
}

