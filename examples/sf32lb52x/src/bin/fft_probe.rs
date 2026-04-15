//! FFT Hardware Probe Test
//!
//! Verify whether the FFT hardware accelerator exists on SF32LB52x.
//! SF32LB56x has FFT1 at 0x40027000, IRQ 88, RCC ENR2 bit 14.
//! SF32LB52x C SDK has no FFT1_BASE defined - this test probes the address.
//!
//! Expected outcomes:
//! - If FFT hardware exists: reads return register values, no fault
//! - If FFT hardware absent: HardFault on access (test ends)

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;

use embassy_executor::Spawner;
use embedded_io::Write as _;

use sifli_hal::usart::{Config as UartConfig, Uart};

/// FFT1 base address (from SF32LB56x: 0x40027000)
const FFT1_BASE: u32 = 0x4002_7000;

/// HPSYS_RCC ENR2 address (offset 0x0C from RCC base 0x50000000)
const HPSYS_RCC_ENR2: u32 = 0x5000_000C;
/// HPSYS_RCC RSTR2 address (offset 0x04)
const HPSYS_RCC_RSTR2: u32 = 0x5000_0004;

/// ENR2 bit 14 - potential FFT1 clock enable (unnamed on 52x, FFT1 on 56x)
const ENR2_BIT14: u32 = 1 << 14;
/// RSTR2 bit 14 - potential FFT1 reset
const RSTR2_BIT14: u32 = 1 << 14;

fn delay_us(us: u32) {
    cortex_m::asm::delay(us * 48);
}
fn delay_ms(ms: u32) {
    for _ in 0..ms {
        delay_us(1000);
    }
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    // UART debug
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();
    let _ = writeln!(usart, "\r\n=== FFT Hardware Probe Test ===");
    let _ = writeln!(usart, "FFT1_BASE = 0x{:08x}", FFT1_BASE);

    // Step 1: Enable potential FFT1 clock (ENR2 bit 14)
    let _ = writeln!(usart, "\r\n--- Step 1: Enable RCC ENR2 bit 14 ---");
    unsafe {
        let enr2 = HPSYS_RCC_ENR2 as *mut u32;
        let old = core::ptr::read_volatile(enr2);
        let _ = writeln!(usart, "ENR2 before = 0x{:08x}", old);

        // Reset FFT1 (RSTR2 bit 14)
        let rstr2 = HPSYS_RCC_RSTR2 as *mut u32;
        let rstr_old = core::ptr::read_volatile(rstr2);
        core::ptr::write_volatile(rstr2, rstr_old | RSTR2_BIT14);
        delay_us(10);
        core::ptr::write_volatile(rstr2, rstr_old & !RSTR2_BIT14);
        delay_us(10);

        // Enable clock
        core::ptr::write_volatile(enr2, old | ENR2_BIT14);
        let new = core::ptr::read_volatile(enr2);
        let _ = writeln!(usart, "ENR2 after  = 0x{:08x}", new);
        let _ = writeln!(usart, "Bit 14 set  = {}", (new & ENR2_BIT14) != 0);
    }
    delay_ms(1);

    // Step 2: Read FFT registers
    let _ = writeln!(usart, "\r\n--- Step 2: Read FFT1 registers ---");
    let _ = writeln!(usart, "If HardFault occurs here, FFT1 does NOT exist on 52x.\r\n");

    unsafe {
        let cr_addr = FFT1_BASE as *const u32;        // CR  @ 0x00
        let sar_addr = (FFT1_BASE + 0x04) as *const u32; // SAR @ 0x04
        let dar_addr = (FFT1_BASE + 0x08) as *const u32; // DAR @ 0x08
        let war_addr = (FFT1_BASE + 0x0C) as *const u32; // WAR @ 0x0C
        let irq_addr = (FFT1_BASE + 0x10) as *const u32; // IRQ @ 0x10

        let cr = core::ptr::read_volatile(cr_addr);
        let _ = writeln!(usart, "CR  (0x00) = 0x{:08x}  <-- SUCCESS! FFT1 exists!", cr);

        let sar = core::ptr::read_volatile(sar_addr);
        let _ = writeln!(usart, "SAR (0x04) = 0x{:08x}", sar);

        let dar = core::ptr::read_volatile(dar_addr);
        let _ = writeln!(usart, "DAR (0x08) = 0x{:08x}", dar);

        let war = core::ptr::read_volatile(war_addr);
        let _ = writeln!(usart, "WAR (0x0C) = 0x{:08x}", war);

        let irq = core::ptr::read_volatile(irq_addr);
        let _ = writeln!(usart, "IRQ (0x10) = 0x{:08x}", irq);
        let _ = writeln!(usart, "  ISR={} IRSR={} IMR={} BUSY={}",
            irq & 1, (irq >> 1) & 1, (irq >> 3) & 1, (irq >> 4) & 1);
    }

    // Step 3: Quick functional test - 16-point complex FFT with known data
    let _ = writeln!(usart, "\r\n--- Step 3: Quick FFT functional test ---");

    // Prepare input: 16-point complex, 16-bit each (Q1.15)
    // Simple impulse: x[0] = (0x7FFF, 0), rest = 0
    // Expected output: all bins = (0x7FFF, 0) (flat spectrum for impulse)
    #[repr(align(4))]
    struct Aligned<const N: usize>([u8; N]);

    // 16 complex points * 2 (re+im) * 2 bytes = 64 bytes
    let mut input = Aligned([0u8; 64]);
    // Set x[0].re = 0x7FFF (max positive Q1.15)
    input.0[0] = 0xFF;
    input.0[1] = 0x7F;
    // x[0].im = 0
    // rest all zeros

    let mut output = Aligned([0u8; 64]);

    // D-Cache clean input
    unsafe {
        let mut scb = cortex_m::Peripherals::steal().SCB;
        scb.clean_dcache_by_address(input.0.as_ptr() as usize, 64);
        scb.invalidate_dcache_by_address(output.0.as_ptr() as usize, 64);
    }

    unsafe {
        let cr_reg = FFT1_BASE as *mut u32;
        let sar_reg = (FFT1_BASE + 0x04) as *mut u32;
        let dar_reg = (FFT1_BASE + 0x08) as *mut u32;
        let irq_reg = (FFT1_BASE + 0x10) as *mut u32;

        // Configure CR:
        // start=0, fft_dct_mode=0(FFT), ifft=0(forward), rfft=0(complex),
        // fft_length=0(16pt), input_bw=1(16bit), output_bw=1(16bit), force_rstb=0
        let cr_val: u32 = (0 << 0)   // START
            | (0 << 1)   // FFT mode (not DCT)
            | (0 << 2)   // Forward FFT
            | (0 << 3)   // Complex FFT
            | (0 << 7)   // FFT_LENGTH = 0 => 16 points
            | (1 << 11)  // INPUT_BW_SEL = 1 (16-bit)
            | (1 << 13); // OUTPUT_BW_SEL = 1 (16-bit)

        core::ptr::write_volatile(cr_reg, cr_val);
        let _ = writeln!(usart, "CR written = 0x{:08x}", cr_val);

        // Set addresses
        core::ptr::write_volatile(sar_reg, input.0.as_ptr() as u32);
        core::ptr::write_volatile(dar_reg, output.0.as_mut_ptr() as u32);

        // Mask interrupt (IMR=1 means masked), then start
        let irq_val = core::ptr::read_volatile(irq_reg);
        core::ptr::write_volatile(irq_reg, irq_val | (1 << 3)); // set IMR
        let _ = writeln!(usart, "Starting FFT...");

        // Start
        let cr_start = cr_val | 1; // set START bit
        core::ptr::write_volatile(cr_reg, cr_start);

        // Poll for completion (IRSR bit)
        let mut timeout = 100_000u32;
        loop {
            let irq = core::ptr::read_volatile(irq_reg);
            if (irq & (1 << 1)) != 0 { // IRSR set
                let _ = writeln!(usart, "FFT complete! IRQ=0x{:08x}", irq);
                // Clear interrupt
                core::ptr::write_volatile(irq_reg, 1 << 2); // ICR
                break;
            }
            timeout -= 1;
            if timeout == 0 {
                let _ = writeln!(usart, "FFT TIMEOUT! IRQ=0x{:08x}", irq);
                break;
            }
        }
    }

    // D-Cache invalidate output
    unsafe {
        let mut scb = cortex_m::Peripherals::steal().SCB;
        scb.invalidate_dcache_by_address(output.0.as_ptr() as usize, 64);
    }

    // Print output
    let _ = writeln!(usart, "\r\nFFT output (16 complex bins, 16-bit):");
    for i in 0..16 {
        let offset = i * 4;
        let re = i16::from_le_bytes([output.0[offset], output.0[offset + 1]]);
        let im = i16::from_le_bytes([output.0[offset + 2], output.0[offset + 3]]);
        let _ = writeln!(usart, "  bin[{:2}] = ({:6}, {:6})", i, re, im);
    }

    let _ = writeln!(usart, "\r\n=== FFT Probe Complete ===");
    let _ = writeln!(usart, "If you see output above without HardFault,");
    let _ = writeln!(usart, "FFT hardware EXISTS on SF32LB52x!");

    loop {
        cortex_m::asm::wfe();
    }
}
