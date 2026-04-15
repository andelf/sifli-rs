#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_time::Timer;
use embedded_io::Write;
use sifli_hal::i2c::{Config, I2c};
use sifli_hal::usart::{Config as UartConfig, Uart};
use {defmt_rtt as _, panic_probe as _};
use sifli_hal as hal;
use hal::gpio;

/// I2C bus scanner example
/// 
/// Scans the I2C bus for devices and prints their addresses via UART
/// 
/// Hardware setup:
/// - I2C1: PA0(SCL), PA1(SDA)
/// - UART1: PA18(TX), PA19(RX) for output
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());


    // power en

    let mut en1 = gpio::Output::new(p.PA38, gpio::Level::Low);
    en1.set_high();
    let mut en2 = gpio::Output::new(p.PA30, gpio::Level::Low);
    en2.set_high();
    


    // Setup UART for output
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\n=== I2C Bus Scanner ===");

    let config = Config::default(); // 100 kHz
    let mut i2c = I2c::new_blocking(p.I2C3, p.PA40, p.PA39, config);
    //let mut i2c = I2c::new_blocking(p.I2C2, p.PA10, p.PA11, config);

    let _ = writeln!(usart, "I2C3 initialized (SCL=PA40, SDA=PA39, 100kHz)");
    
    // Check RCC status
    let enr1 = sifli_hal::pac::HPSYS_RCC.enr1().read();
    let _ = writeln!(usart, "RCC ENR1.I2C1 = {}", enr1.i2c1());
    let _ = writeln!(usart, "RCC ENR1.I2C2 = {}", enr1.i2c2());
    
    let enr2 = sifli_hal::pac::HPSYS_RCC.enr2().read();
    let _ = writeln!(usart, "RCC ENR2.I2C3 = {}", enr2.i2c3());
    let _ = writeln!(usart, "RCC ENR2.I2C4 = {}", enr2.i2c4());
    
    // Check I2C control register
    let i2c_cr = sifli_hal::pac::I2C3.cr().read();
    let _ = writeln!(usart, "I2C3 CR: IUE={}, SCLE={}, MODE={}", 
        i2c_cr.iue(), 
        i2c_cr.scle(), 
        i2c_cr.mode()
    );
    
    // Check I2C timing registers
    let lcr = sifli_hal::pac::I2C3.lcr().read();
    let wcr = sifli_hal::pac::I2C3.wcr().read();
    let _ = writeln!(usart, "I2C3 LCR = 0x{:08X}", lcr.0);
    let _ = writeln!(usart, "I2C3 WCR = 0x{:08X}", wcr.0);
    
    // Check pinmux configuration
    let i2c3_pinr = sifli_hal::pac::HPSYS_CFG.i2c3_pinr().read();
    let _ = writeln!(usart, "I2C3 PINR: SCL_PIN={}, SDA_PIN={}", 
        i2c3_pinr.scl_pin(),
        i2c3_pinr.sda_pin()
    );
    
    // Check GPIO pinmux FSEL for PA39 and PA40
    let pa39_pad = sifli_hal::pac::HPSYS_PINMUX.pad_pa39_42(0).read(); // PA39 is index 0 in 39-42 range
    let pa40_pad = sifli_hal::pac::HPSYS_PINMUX.pad_pa39_42(1).read(); // PA40 is index 1
    let _ = writeln!(usart, "PA39 PINMUX: FSEL={}, IE={}, PE={}", 
        pa39_pad.fsel(),
        pa39_pad.ie(),
        pa39_pad.pe()
    );
    let _ = writeln!(usart, "PA40 PINMUX: FSEL={}, IE={}, PE={}", 
        pa40_pad.fsel(),
        pa40_pad.ie(),
        pa40_pad.pe()
    );
    
    // Check GPIO DOE (Data Output Enable) and DOR (Data Output Register)
    let gpio = sifli_hal::pac::HPSYS_GPIO;
    let doer1 = gpio.doer1().read().0;
    let dor1 = gpio.dor1().read().0;
    let pa39_doe = (doer1 >> (39 - 32)) & 1;
    let pa40_doe = (doer1 >> (40 - 32)) & 1;
    let pa39_dor = (dor1 >> (39 - 32)) & 1;
    let pa40_dor = (dor1 >> (40 - 32)) & 1;
    
    let _ = writeln!(usart, "PA39 GPIO: DOE={} (output_enable), DOR={} (output_level)", pa39_doe, pa39_dor);
    let _ = writeln!(usart, "PA40 GPIO: DOE={} (output_enable), DOR={} (output_level)", pa40_doe, pa40_dor);
    
    // Check I2C status register before starting
    let i2c_sr = sifli_hal::pac::I2C3.sr().read();
    let _ = writeln!(usart, "I2C3 SR before scan = 0x{:08X}", i2c_sr.0);
    
    // Check Bus Monitor Register to see actual pin levels
    let bmr = sifli_hal::pac::I2C3.bmr().read();
    let _ = writeln!(usart, "I2C3 BMR: SCL={}, SDA={}", 
        bmr.scl(),
        bmr.sda()
    );
    
    // If EBB is set or BMR shows stuck lines, try bus recovery
    if (i2c_sr.0 & 0x800) != 0 || !bmr.scl() || !bmr.sda() {
        let _ = writeln!(usart, "WARNING: Bus issue detected (EBB set or lines stuck)");
        let _ = writeln!(usart, "Attempting bus recovery...");
        
        match i2c.reset_bus() {
            Ok(_) => {
                let _ = writeln!(usart, "Bus recovery successful");
                
                // Check status again
                let bmr_after = sifli_hal::pac::I2C3.bmr().read();
                let sr_after = sifli_hal::pac::I2C3.sr().read();
                let _ = writeln!(usart, "After recovery: BMR SCL={}, SDA={}, SR=0x{:08X}", 
                    bmr_after.scl(),
                    bmr_after.sda(),
                    sr_after.0
                );
            }
            Err(e) => {
                let _ = writeln!(usart, "Bus recovery failed: {:?}", e);
                let _ = writeln!(usart, "This indicates a hardware problem (stuck lines or no pull-up)");
            }
        }
    }
    
    let _ = writeln!(usart, "\nScanning I2C bus (addresses 0x08-0x77)...");
    let _ = writeln!(usart, "Note: Using blocking_read(addr, &mut[0]) for device detection\n");
    
    let mut device_count = 0;
    let mut error_count = 0;
    let mut read_buf = [0u8; 1];
    
    for addr in 0x08..=0x77 {
        // Probe by trying to read 1 byte directly (no register address)
        // This is a simple read operation that most devices support
        match i2c.blocking_read(addr, &mut read_buf) {
            Ok(_) => {
                let _ = writeln!(usart, "  [0x{:02X}] Device found", addr);
                device_count += 1;
            }
            Err(e) => {
                // Only print non-NACK errors for debugging
                match e {
                    sifli_hal::i2c::Error::Nack => {
                        // Normal - no device at this address, don't print
                    }
                    sifli_hal::i2c::Error::Timeout => {
                        let _ = writeln!(usart, "  [0x{:02X}] Timeout error", addr);
                        error_count += 1;
                    }
                    sifli_hal::i2c::Error::Bus => {
                        let _ = writeln!(usart, "  [0x{:02X}] Bus error", addr);
                        error_count += 1;
                    }
                    sifli_hal::i2c::Error::Arbitration => {
                        let _ = writeln!(usart, "  [0x{:02X}] Arbitration lost", addr);
                        error_count += 1;
                    }
                    _ => {
                        let _ = writeln!(usart, "  [0x{:02X}] Other error: {:?}", addr, e);
                        error_count += 1;
                    }
                }
            }
        }
        
        Timer::after_millis(5).await;  // Increase delay between probes
    }

    let _ = writeln!(usart, "\n=== Scan Results ===");
    let _ = writeln!(usart, "Devices found: {}", device_count);
    let _ = writeln!(usart, "Errors encountered: {}", error_count);

    loop {
        Timer::after_secs(1).await;
    }
}

