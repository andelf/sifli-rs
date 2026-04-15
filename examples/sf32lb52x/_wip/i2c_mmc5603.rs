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
use sifli_hal as hal;
use hal::gpio;

/// MMC5603NJ magnetometer test
/// Device address: 0x30
/// 
/// Hardware:
/// - I2C3: PA40(SCL), PA39(SDA)
/// - UART1: PA18(TX), PA19(RX) for output
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    let mut en1 = gpio::Output::new(p.PA38, gpio::Level::Low);
    en1.set_high();
    let mut en2 = gpio::Output::new(p.PA30, gpio::Level::Low);
    en2.set_high();

    // Setup UART
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\n=== MMC5603NJ I2C Test ===");

    // Setup I2C3
    let mut i2c_config = I2cConfig::default();
    i2c_config.frequency = Hertz(100_000);
    let mut i2c = I2c::new_blocking(p.I2C3, p.PA40, p.PA39, i2c_config);

    let _ = writeln!(usart, "I2C3 initialized");

    // Print detailed I2C status
    let cr = sifli_hal::pac::I2C3.cr().read();
    let sr = sifli_hal::pac::I2C3.sr().read();
    let bmr = sifli_hal::pac::I2C3.bmr().read();
    let lcr = sifli_hal::pac::I2C3.lcr().read();
    let wcr = sifli_hal::pac::I2C3.wcr().read();
    let _ = writeln!(usart, "I2C3 CR: 0x{:08X} IUE={}, SCLE={}, MODE={}", cr.0, cr.iue(), cr.scle(), cr.mode());
    let _ = writeln!(usart, "I2C3 SR: UB={}, TE={}, RF={}, NACK={}, EBB={}", 
        sr.ub(), sr.te(), sr.rf(), sr.nack(), sr.ebb());
    let _ = writeln!(usart, "I2C3 BMR: SCL={}, SDA={}", bmr.scl(), bmr.sda());
    let _ = writeln!(usart, "I2C3 LCR: 0x{:08X}", lcr.0);
    let _ = writeln!(usart, "I2C3 WCR: 0x{:08X}", wcr.0);

    // Test LSM6 IMU family (ST 6-axis IMU)
    // WHO_AM_I values: LSM6DS3=0x69, LSM6DSM=0x6A, LSM6DSRX=0x6B, LSM6DSO=0x6C
    const LSM6_ADDR1: u8 = 0x6A;  // SA0 = 0
    const LSM6_ADDR2: u8 = 0x6B;  // SA0 = 1
    const LSM6_WHO_AM_I_REG: u8 = 0x0F;
    
    // Test MMC5603NJ
    const MMC5603_ADDR: u8 = 0x30;
    const MMC5603_WHO_AM_I_REG: u8 = 0x39;
    
    // Test LTR-303ALS-01
    const LTR303_ADDR: u8 = 0x29;
    const LTR303_PART_ID_REG: u8 = 0x86;

    // Test 1: LSM6 IMU family (try both possible addresses)
    let _ = writeln!(usart, "\n=== Test 1: LSM6 IMU (ST 6-axis) ===");
    
    let _ = writeln!(usart, "Trying address 0x{:02X} (SA0=0)...", LSM6_ADDR1);
    let mut lsm_who_am_i = [0u8; 1];
    let mut found = false;
    match i2c.blocking_write_read(LSM6_ADDR1, &[LSM6_WHO_AM_I_REG], &mut lsm_who_am_i) {
        Ok(_) => {
            let _ = writeln!(usart, "  WHO_AM_I = 0x{:02X}", lsm_who_am_i[0]);
            let chip_name = match lsm_who_am_i[0] {
                0x69 => "LSM6DS3/LSM6DS3TR-C",
                0x6A => "LSM6DSM",
                0x6B => "LSM6DSRX",
                0x6C => "LSM6DSO/LSM6DSOX",
                _ => "Unknown LSM6 variant",
            };
            let _ = writeln!(usart, "  ✓ {} detected at 0x{:02X}!", chip_name, LSM6_ADDR1);
            found = true;
        }
        Err(e) => {
            let _ = writeln!(usart, "  Address 0x{:02X}: {:?}", LSM6_ADDR1, e);
        }
    }
    
    if !found {
        let _ = writeln!(usart, "Trying address 0x{:02X} (SA0=1)...", LSM6_ADDR2);
        match i2c.blocking_write_read(LSM6_ADDR2, &[LSM6_WHO_AM_I_REG], &mut lsm_who_am_i) {
            Ok(_) => {
                let _ = writeln!(usart, "  WHO_AM_I = 0x{:02X}", lsm_who_am_i[0]);
                let chip_name = match lsm_who_am_i[0] {
                    0x69 => "LSM6DS3/LSM6DS3TR-C",
                    0x6A => "LSM6DSM",
                    0x6B => "LSM6DSRX",
                    0x6C => "LSM6DSO/LSM6DSOX",
                    _ => "Unknown LSM6 variant",
                };
                let _ = writeln!(usart, "  ✓ {} detected at 0x{:02X}!", chip_name, LSM6_ADDR2);
            }
            Err(e) => {
                let _ = writeln!(usart, "  Address 0x{:02X}: {:?}", LSM6_ADDR2, e);
            }
        }
    }

    // Test 2: MMC5603NJ
    let _ = writeln!(usart, "\n=== Test 2: MMC5603NJ (0x{:02X}) ===", MMC5603_ADDR);
    let mut mmc_who_am_i = [0u8; 1];
    match i2c.blocking_write_read(MMC5603_ADDR, &[MMC5603_WHO_AM_I_REG], &mut mmc_who_am_i) {
        Ok(_) => {
            let _ = writeln!(usart, "  WHO_AM_I = 0x{:02X} (expected 0x10)", mmc_who_am_i[0]);
            if mmc_who_am_i[0] == 0x10 {
                let _ = writeln!(usart, "  ✓ MMC5603NJ detected!");
            }
        }
        Err(e) => {
            let _ = writeln!(usart, "  Read failed: {:?}", e);
        }
    }

    // Test 3: LTR-303ALS-01
    let _ = writeln!(usart, "\n=== Test 3: LTR-303ALS-01 (0x{:02X}) ===", LTR303_ADDR);
    let mut ltr_part_id = [0u8; 1];
    match i2c.blocking_write_read(LTR303_ADDR, &[LTR303_PART_ID_REG], &mut ltr_part_id) {
        Ok(_) => {
            let _ = writeln!(usart, "  PART_ID = 0x{:02X}", ltr_part_id[0]);
            let _ = writeln!(usart, "  ✓ LTR-303 detected!");
        }
        Err(e) => {
            let _ = writeln!(usart, "  Read failed: {:?}", e);
        }
    }

    loop {
        Timer::after_secs(1).await;
    }
}

