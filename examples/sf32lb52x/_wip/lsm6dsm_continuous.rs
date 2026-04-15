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

/// LSM6DSM Complete Example - Continuous Reading
/// 
/// This example demonstrates LSM6DSM 6-axis IMU usage:
/// - Accelerometer (3-axis)
/// - Gyroscope (3-axis)
/// - Continuous reading at 1 Hz
/// 
/// Hardware:
/// - I2C3: PA40(SCL), PA39(SDA)
/// - UART1: PA18(TX), PA19(RX) for output
/// - LSM6DSM at address 0x6A

// LSM6DSM I2C Address
const LSM6DSM_ADDR: u8 = 0x6A;

// Register Addresses (from LSM6DSM datasheet)
const REG_WHO_AM_I: u8 = 0x0F;
const REG_CTRL1_XL: u8 = 0x10;   // Accelerometer control
const REG_CTRL2_G: u8 = 0x11;    // Gyroscope control
const REG_CTRL3_C: u8 = 0x12;    // Common control
const REG_STATUS: u8 = 0x1E;     // Status register
const REG_OUT_TEMP_L: u8 = 0x20; // Temperature output
const REG_OUTX_L_G: u8 = 0x22;   // Gyroscope X-axis low byte
const REG_OUTX_L_XL: u8 = 0x28;  // Accelerometer X-axis low byte

// Expected WHO_AM_I value
const WHO_AM_I_VALUE: u8 = 0x6A;

// Control register values
const CTRL1_XL_52HZ: u8 = 0x30;  // ODR=52Hz, ±2g, BW=400Hz
const CTRL2_G_52HZ: u8 = 0x30;   // ODR=52Hz, 245dps
const CTRL3_C_RESET: u8 = 0x01;  // Software reset
const CTRL3_C_BDU: u8 = 0x40;    // Block data update

struct Lsm6dsm<'d, T: hal::i2c::Instance> {
    i2c: I2c<'d, T, hal::i2c::Blocking>,
}

impl<'d, T: hal::i2c::Instance> Lsm6dsm<'d, T> {
    /// Initialize LSM6DSM
    pub async fn new(mut i2c: I2c<'d, T, hal::i2c::Blocking>) -> Result<Self, hal::i2c::Error> {
        // Verify chip ID
        let mut who_am_i = [0u8; 1];
        i2c.blocking_write_read(LSM6DSM_ADDR, &[REG_WHO_AM_I], &mut who_am_i)?;
        
        if who_am_i[0] != WHO_AM_I_VALUE {
            return Err(hal::i2c::Error::Bus);
        }
        
        let mut sensor = Self { i2c };
        
        // Software reset
        sensor.i2c.blocking_write(LSM6DSM_ADDR, &[REG_CTRL3_C, CTRL3_C_RESET])?;
        Timer::after_millis(10).await;
        
        // Configure Block Data Update (prevents reading partial updates)
        sensor.i2c.blocking_write(LSM6DSM_ADDR, &[REG_CTRL3_C, CTRL3_C_BDU])?;
        
        // Enable accelerometer: 52 Hz, ±2g
        sensor.i2c.blocking_write(LSM6DSM_ADDR, &[REG_CTRL1_XL, CTRL1_XL_52HZ])?;
        
        // Enable gyroscope: 52 Hz, 245 dps
        sensor.i2c.blocking_write(LSM6DSM_ADDR, &[REG_CTRL2_G, CTRL2_G_52HZ])?;
        
        Timer::after_millis(100).await;  // Wait for sensors to stabilize
        
        Ok(sensor)
    }
    
    /// Read accelerometer data
    /// Returns (x, y, z) in g (gravity units)
    pub fn read_accel(&mut self) -> Result<(f32, f32, f32), hal::i2c::Error> {
        // Read 6 bytes starting from OUTX_L_XL
        let mut data = [0u8; 6];
        self.i2c.blocking_write_read(LSM6DSM_ADDR, &[REG_OUTX_L_XL], &mut data)?;
        
        // Parse 16-bit values (little-endian)
        let x_raw = i16::from_le_bytes([data[0], data[1]]);
        let y_raw = i16::from_le_bytes([data[2], data[3]]);
        let z_raw = i16::from_le_bytes([data[4], data[5]]);
        
        // Convert to g (±2g range, 16-bit: sensitivity = 0.061 mg/LSB = 0.000061 g/LSB)
        const SENSITIVITY: f32 = 0.000061;
        let x_g = (x_raw as f32) * SENSITIVITY;
        let y_g = (y_raw as f32) * SENSITIVITY;
        let z_g = (z_raw as f32) * SENSITIVITY;
        
        Ok((x_g, y_g, z_g))
    }
    
    /// Read gyroscope data
    /// Returns (x, y, z) in degrees per second (dps)
    pub fn read_gyro(&mut self) -> Result<(f32, f32, f32), hal::i2c::Error> {
        // Read 6 bytes starting from OUTX_L_G
        let mut data = [0u8; 6];
        self.i2c.blocking_write_read(LSM6DSM_ADDR, &[REG_OUTX_L_G], &mut data)?;
        
        // Parse 16-bit values (little-endian)
        let x_raw = i16::from_le_bytes([data[0], data[1]]);
        let y_raw = i16::from_le_bytes([data[2], data[3]]);
        let z_raw = i16::from_le_bytes([data[4], data[5]]);
        
        // Convert to dps (245 dps range, 16-bit: sensitivity = 8.75 mdps/LSB = 0.00875 dps/LSB)
        const SENSITIVITY: f32 = 0.00875;
        let x_dps = (x_raw as f32) * SENSITIVITY;
        let y_dps = (y_raw as f32) * SENSITIVITY;
        let z_dps = (z_raw as f32) * SENSITIVITY;
        
        Ok((x_dps, y_dps, z_dps))
    }
    
    /// Read temperature
    /// Returns temperature in degrees Celsius
    pub fn read_temperature(&mut self) -> Result<f32, hal::i2c::Error> {
        let mut data = [0u8; 2];
        self.i2c.blocking_write_read(LSM6DSM_ADDR, &[REG_OUT_TEMP_L], &mut data)?;
        
        let temp_raw = i16::from_le_bytes([data[0], data[1]]);
        
        // Convert to Celsius: Output = (temp_raw / 256) + 25
        let temp_c = (temp_raw as f32) / 256.0 + 25.0;
        
        Ok(temp_c)
    }
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    // Enable sensor power
    let mut en1 = gpio::Output::new(p.PA38, gpio::Level::Low);
    en1.set_high();
    let mut en2 = gpio::Output::new(p.PA30, gpio::Level::Low);
    en2.set_high();
    Timer::after_millis(10).await;

    // Setup UART for output
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\n=== LSM6DSM 6-Axis IMU - Continuous Reading ===\n");

    // Setup I2C3
    let mut i2c_config = I2cConfig::default();
    i2c_config.frequency = Hertz(100_000);
    let i2c = I2c::new_blocking(p.I2C3, p.PA40, p.PA39, i2c_config);

    // Initialize LSM6DSM
    let _ = writeln!(usart, "Initializing LSM6DSM...");
    let mut sensor = match Lsm6dsm::new(i2c).await {
        Ok(s) => {
            let _ = writeln!(usart, "✓ LSM6DSM initialized successfully");
            let _ = writeln!(usart, "  Accelerometer: ±2g, 52 Hz");
            let _ = writeln!(usart, "  Gyroscope: ±245 dps, 52 Hz\n");
            s
        }
        Err(e) => {
            let _ = writeln!(usart, "✗ Failed to initialize LSM6DSM: {:?}", e);
            loop {
                Timer::after_secs(1).await;
            }
        }
    };

    let _ = writeln!(usart, "Starting measurements (1 Hz)...\n");
    let _ = writeln!(usart, "    Accel (g)              Gyro (dps)           Temp");
    let _ = writeln!(usart, "    X      Y      Z        X      Y      Z      (°C)");
    let _ = writeln!(usart, "---------------------------------------------------------------");

    let mut count = 0u32;

    loop {
        // Read accelerometer
        let accel = match sensor.read_accel() {
            Ok(data) => data,
            Err(e) => {
                let _ = writeln!(usart, "Accel error: {:?}", e);
                Timer::after_secs(1).await;
                continue;
            }
        };

        // Read gyroscope
        let gyro = match sensor.read_gyro() {
            Ok(data) => data,
            Err(e) => {
                let _ = writeln!(usart, "Gyro error: {:?}", e);
                Timer::after_secs(1).await;
                continue;
            }
        };

        // Read temperature (every 10 measurements to reduce I2C traffic)
        let temp = if count % 10 == 0 {
            sensor.read_temperature().unwrap_or(0.0)
        } else {
            0.0
        };

        // Print data
        if count % 10 == 0 {
            let _ = writeln!(
                usart,
                "[{:3}] {:6.3} {:6.3} {:6.3}  {:7.2} {:7.2} {:7.2}  {:5.1}",
                count, accel.0, accel.1, accel.2,
                gyro.0, gyro.1, gyro.2, temp
            );
        } else {
            let _ = writeln!(
                usart,
                "[{:3}] {:6.3} {:6.3} {:6.3}  {:7.2} {:7.2} {:7.2}",
                count, accel.0, accel.1, accel.2,
                gyro.0, gyro.1, gyro.2
            );
        }

        count += 1;
        Timer::after_secs(1).await;
    }
}

