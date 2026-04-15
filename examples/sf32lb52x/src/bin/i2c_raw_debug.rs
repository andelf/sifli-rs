#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Timer;
use embedded_io::Write;
use sifli_hal::usart::{Config as UartConfig, Uart};
use sifli_hal::pac;
use sifli_hal::gpio;
use {defmt_rtt as _, panic_probe as _};

/// Raw I2C register access for debugging
/// Strictly following C SDK logic step by step
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    // Enable sensor power
    let mut en1 = gpio::Output::new(p.PA38, gpio::Level::Low);
    en1.set_high();
    let mut en2 = gpio::Output::new(p.PA30, gpio::Level::Low);
    en2.set_high();

    // Setup UART
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\n=== I2C Raw Register Debug ===\n");

    // Step 1: Enable I2C3 clock
    let _ = writeln!(usart, "Step 1: Enable RCC clock");
    pac::HPSYS_RCC.enr2().modify(|w| w.set_i2c3(true));
    let _ = writeln!(usart, "  RCC ENR2.I2C3 = {}", pac::HPSYS_RCC.enr2().read().i2c3());

    // Step 2: Reset I2C3
    let _ = writeln!(usart, "Step 2: Reset I2C3");
    pac::HPSYS_RCC.rstr2().modify(|w| w.set_i2c3(true));
    while !pac::HPSYS_RCC.rstr2().read().i2c3() {}
    pac::HPSYS_RCC.rstr2().modify(|w| w.set_i2c3(false));
    let _ = writeln!(usart, "  Reset complete");

    // Step 3: Configure pins
    let _ = writeln!(usart, "Step 3: Configure pins");
    pac::HPSYS_CFG.i2c3_pinr().modify(|w| {
        w.set_scl_pin(40);
        w.set_sda_pin(39);
    });
    
    // Configure PA39 and PA40 pinmux
    pac::HPSYS_PINMUX.pad_pa39_42(0).modify(|w| {  // PA39
        w.set_fsel(4);  // I2C function
        w.set_ie(true); // Input enable
        w.set_pe(true); // Pull enable
        w.set_ps(sifli_hal::pac::hpsys_pinmux::vals::Ps::Up); // Pull up
    });
    pac::HPSYS_PINMUX.pad_pa39_42(1).modify(|w| {  // PA40
        w.set_fsel(4);
        w.set_ie(true);
        w.set_pe(true);
        w.set_ps(sifli_hal::pac::hpsys_pinmux::vals::Ps::Up);
    });
    
    let _ = writeln!(usart, "  PINR: SCL={}, SDA={}", 
        pac::HPSYS_CFG.i2c3_pinr().read().scl_pin(),
        pac::HPSYS_CFG.i2c3_pinr().read().sda_pin());
    let _ = writeln!(usart, "  PA39 FSEL={}", pac::HPSYS_PINMUX.pad_pa39_42(0).read().fsel());
    let _ = writeln!(usart, "  PA40 FSEL={}", pac::HPSYS_PINMUX.pad_pa39_42(1).read().fsel());

    // Step 4: Configure I2C timing (like C SDK HAL_I2C_Init)
    let _ = writeln!(usart, "Step 4: Configure I2C");
    
    let i2c = pac::I2C3;
    
    // Disable I2C first
    i2c.cr().modify(|w| w.set_iue(false));
    let _ = writeln!(usart, "  IUE disabled");

    // Calculate timing: i2c_clk=48MHz, target=100kHz
    // flv = ((48000000 + 50000) / 100000 - 0 - 7 + 1) / 2 = 240
    let i2c_clk = 48_000_000u32;
    let target_freq = 100_000u32;
    let dnf = 0u32;
    let flv = ((i2c_clk + (target_freq >> 1)) / target_freq - dnf - 7 + 1) / 2;
    let _ = writeln!(usart, "  Calculated FLV = {}", flv);

    // Set LCR
    i2c.lcr().write(|w| {
        w.set_flv(flv as u16);
        w.set_slv(0x1FF); // Standard mode lowest frequency
    });
    let _ = writeln!(usart, "  LCR = 0x{:08X}", i2c.lcr().read().0);

    // Set WCR
    let cnt = flv / 2;
    let cnt = if cnt < 3 { 0 } else { cnt - 3 };
    i2c.wcr().write(|w| w.set_cnt(cnt as u8));
    let _ = writeln!(usart, "  WCR = 0x{:08X}", i2c.wcr().read().0);

    // Set CR: MODE=Fast, SCLE=1 for master
    i2c.cr().write(|w| {
        w.set_mode(1);    // Fast mode
        w.set_scle(true); // SCL enable
    });
    let _ = writeln!(usart, "  CR = 0x{:08X}", i2c.cr().read().0);

    // Disable interrupts
    i2c.ier().write(|_w| {});
    let _ = writeln!(usart, "  IER = 0x{:08X}", i2c.ier().read().0);

    // Check BMR
    let bmr = i2c.bmr().read();
    let _ = writeln!(usart, "  BMR: SCL={}, SDA={}", bmr.scl(), bmr.sda());

    // Step 5: Try to send I2C transaction (probe 0x30)
    let _ = writeln!(usart, "\nStep 5: Send I2C transaction");
    let addr = 0x30u8;

    // Enable I2C
    i2c.cr().modify(|w| w.set_iue(true));
    let _ = writeln!(usart, "  IUE enabled, CR = 0x{:08X}", i2c.cr().read().0);

    // Wait for UB=0 (bus idle) - fixed: while UB==1 (busy), wait
    let _ = writeln!(usart, "  Waiting for bus idle (UB=0)...");
    let mut timeout_count = 0;
    while i2c.sr().read().ub() {  // FIXED: was "while !ub()", should be "while ub()"
        timeout_count += 1;
        if timeout_count > 10000 {
            let _ = writeln!(usart, "  TIMEOUT waiting for UB=0");
            break;
        }
    }
    let _ = writeln!(usart, "  Bus idle (UB=0), SR = 0x{:08X}", i2c.sr().read().0);

    // Following C SDK flow: clear TE flag BEFORE writing DBR/TCR
    i2c.sr().modify(|w| {
        w.set_te(true);   // Clear TE
        w.set_nack(true); // Clear NACK
    });
    let sr_after_clear = i2c.sr().read();
    let _ = writeln!(usart, "  Cleared flags, SR = 0x{:08X}, TE={}", sr_after_clear.0, sr_after_clear.te());

    // Write address to DBR
    i2c.dbr().write(|w| w.set_data(addr << 1));
    let _ = writeln!(usart, "  Wrote DBR = 0x{:02X}", addr << 1);

    // Write TCR = START | TB (C SDK: TCR = I2C_TCR_START | I2C_TCR_TB)
    i2c.tcr().write(|w| {
        w.set_start(true);
        w.set_tb(true);
    });
    let _ = writeln!(usart, "  Wrote TCR (START | TB)");
    
    let sr_imm = i2c.sr().read();
    let _ = writeln!(usart, "  SR immediately after TCR: 0x{:08X}, TE={}", sr_imm.0, sr_imm.te());

    // Wait for TE=1 (C SDK: wait while TE==0)
    let _ = writeln!(usart, "  Waiting for TE=1...");
    timeout_count = 0;
    while !i2c.sr().read().te() {
        timeout_count += 1;
        if timeout_count > 100000 {
            let _ = writeln!(usart, "  TIMEOUT: TE never became 1");
            break;
        }
    }
    
    let sr_final = i2c.sr().read();
    let _ = writeln!(usart, "  TE wait done, SR = 0x{:08X}", sr_final.0);
    let _ = writeln!(usart, "  TE={}, NACK={}, UB={}", sr_final.te(), sr_final.nack(), sr_final.ub());
    
    if sr_final.nack() {
        let _ = writeln!(usart, "  ERROR: Device NACK'd address!");
    } else {
        let _ = writeln!(usart, "  SUCCESS: Device ACK'd address!");
        
        // Step 6: Send register address (0x39 = WHO_AM_I for MMC5603)
        let _ = writeln!(usart, "\nStep 6: Send register address 0x39");
        
        // Clear TE flag
        i2c.sr().modify(|w| w.set_te(true));
        
        // Write register address
        i2c.dbr().write(|w| w.set_data(0x39));
        i2c.tcr().write(|w| w.set_tb(true));  // TB only, no START
        let _ = writeln!(usart, "  Wrote DBR = 0x39, TCR = TB");
        
        // Wait for TE
        timeout_count = 0;
        while !i2c.sr().read().te() {
            timeout_count += 1;
            if timeout_count > 100000 {
                let _ = writeln!(usart, "  TIMEOUT waiting for TE");
                break;
            }
        }
        
        let sr_reg = i2c.sr().read();
        let _ = writeln!(usart, "  TE done, SR = 0x{:08X}, NACK={}", sr_reg.0, sr_reg.nack());
        
        if !sr_reg.nack() {
            // Step 7: Repeated START for read
            let _ = writeln!(usart, "\nStep 7: Repeated START + Read address");
            
            // Clear flags
            i2c.sr().modify(|w| {
                w.set_te(true);
                w.set_nack(true);
                w.set_rf(true);
            });
            
            // Send read address
            i2c.dbr().write(|w| w.set_data((addr << 1) | 1));  // Read bit
            i2c.tcr().write(|w| {
                w.set_start(true);  // Repeated START
                w.set_tb(true);
            });
            let _ = writeln!(usart, "  Wrote DBR = 0x{:02X}, TCR = START|TB", (addr << 1) | 1);
            
            // Wait for TE
            timeout_count = 0;
            while !i2c.sr().read().te() {
                timeout_count += 1;
                if timeout_count > 100000 {
                    let _ = writeln!(usart, "  TIMEOUT waiting for TE");
                    break;
                }
            }
            
            let sr_read_addr = i2c.sr().read();
            let _ = writeln!(usart, "  TE done, SR = 0x{:08X}, NACK={}", sr_read_addr.0, sr_read_addr.nack());
            
            if !sr_read_addr.nack() {
                // Step 8: Read data byte
                let _ = writeln!(usart, "\nStep 8: Read data byte");
                
                // Clear RF flag
                i2c.sr().modify(|w| w.set_rf(true));
                
                // Trigger read with NACK+STOP (last byte)
                i2c.tcr().write(|w| {
                    w.set_tb(true);
                    w.set_nack(true);  // NACK for last byte
                    w.set_stop(true);  // STOP after read
                });
                let _ = writeln!(usart, "  Wrote TCR = TB|NACK|STOP");
                
                // Wait for RF (receive data available)
                timeout_count = 0;
                while !i2c.sr().read().rf() {
                    timeout_count += 1;
                    if timeout_count > 100000 {
                        let _ = writeln!(usart, "  TIMEOUT waiting for RF");
                        break;
                    }
                }
                
                let sr_rf = i2c.sr().read();
                let _ = writeln!(usart, "  RF done, SR = 0x{:08X}", sr_rf.0);
                
                if sr_rf.rf() {
                    let data = i2c.dbr().read().data();
                    let _ = writeln!(usart, "  SUCCESS: Read data = 0x{:02X}", data);
                    let _ = writeln!(usart, "  Expected WHO_AM_I = 0x10");
                    
                    if data == 0x10 {
                        let _ = writeln!(usart, "\n=== MMC5603 DETECTED! ===");
                    } else {
                        let _ = writeln!(usart, "\n=== Unexpected device ID ===");
                    }
                } else {
                    let _ = writeln!(usart, "  ERROR: RF flag not set");
                }
                
                // Wait for STOP complete (UB=0)
                timeout_count = 0;
                while i2c.sr().read().ub() {
                    timeout_count += 1;
                    if timeout_count > 100000 {
                        let _ = writeln!(usart, "  TIMEOUT waiting for STOP");
                        break;
                    }
                }
                let _ = writeln!(usart, "  STOP complete, UB=0");
            }
        }
    }

    // Disable I2C
    i2c.cr().modify(|w| w.set_iue(false));

    let _ = writeln!(usart, "\n=== Debug complete ===");

    loop {
        Timer::after_secs(1).await;
    }
}

