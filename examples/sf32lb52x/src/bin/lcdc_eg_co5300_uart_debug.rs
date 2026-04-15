//! CO5300 LCDC UART Debug Example
//!
//! Same as lcdc_eg_co5300 but with detailed UART debug output at every step
//! to diagnose display initialization issues.
//!
//! Pin configuration:
//! - PA0:  LCD Reset
//! - PA1:  Backlight PWM
//! - PA2:  QSPI TE
//! - PA3:  QSPI CS
//! - PA4:  QSPI CLK
//! - PA5:  QSPI D0
//! - PA6:  QSPI D1
//! - PA7:  QSPI D2
//! - PA8:  QSPI D3
//! - PA26: Power enable 1
//! - PA38: Power enable 2
//! - PA18: UART TX (debug)
//! - PA19: UART RX

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;

use embassy_executor::Spawner;
use embassy_time::{Delay, Timer};
use embedded_io::Write;
use core::mem::MaybeUninit;

use sifli_hal::lcdc::SpiConfig;
use sifli_hal::time::mhz;
use sifli_hal::usart::{Config as UartConfig, Uart};
use sifli_hal::{gpio, lcdc, pac, rcc};
use sifli_hal::rcc::{ClkSysSel, ConfigOption, DllConfig};
use sifli_hal::bind_interrupts;

use embedded_graphics::{
    framebuffer::{buffer_size, Framebuffer},
    pixelcolor::{raw::{LittleEndian, RawU16}, Rgb565},
    prelude::*,
    mono_font::{ascii::FONT_10X20, MonoTextStyle},
    text::Text,
};

use display_driver::{ColorFormat, DisplayDriver};
use display_driver::bus::QspiFlashBus;
use display_driver_co5300::{Co5300, spec::{PanelSpec, Co5300Spec}};
use display_driver::panel::reset::LCDResetOption;

const WIDTH: usize = 390;
const HEIGHT: usize = 450;

pub struct MyCo5300;
impl PanelSpec for MyCo5300 {
    const PHYSICAL_WIDTH: u16 = WIDTH as u16;
    const PHYSICAL_HEIGHT: u16 = HEIGHT as u16;
    const PHYSICAL_X_OFFSET: u16 = 0;
    const PHYSICAL_Y_OFFSET: u16 = 0;
    const BGR: bool = false;
}

impl Co5300Spec for MyCo5300 {
    const INIT_PAGE_PARAM: u8 = 0x20;
    const IGNORE_ID_CHECK: bool = true;
}

// Framebuffer in PSRAM (390*450*2 = 351KB, too large for 512K SRAM)
const FB_SIZE: usize = buffer_size::<Rgb565>(WIDTH, HEIGHT);

#[link_section = ".psram_bss"]
static mut FB_BUF: MaybeUninit<[u8; FB_SIZE]> = MaybeUninit::uninit();

bind_interrupts!(
    struct Irqs {
        LCDC1 => sifli_hal::lcdc::InterruptHandler<sifli_hal::peripherals::LCDC1>;
    }
);

fn dump_lcdc_regs(usart: &mut impl Write) {
    let lcdc = pac::LCDC1;
    let rcc = pac::HPSYS_RCC;

    let _ = writeln!(usart, "\r\n--- LCDC Register Dump ---");
    let _ = writeln!(usart, "  RCC ENR1.lcdc1:    {}", rcc.enr1().read().lcdc1());
    let _ = writeln!(usart, "  SETTING:           0x{:08x}", lcdc.setting().read().0);
    let _ = writeln!(usart, "  LCD_IF_CONF:       0x{:08x}", lcdc.lcd_if_conf().read().0);
    let _ = writeln!(usart, "  LCD_CONF:          0x{:08x}", lcdc.lcd_conf().read().0);
    let _ = writeln!(usart, "  SPI_IF_CONF:       0x{:08x}", lcdc.spi_if_conf().read().0);
    let _ = writeln!(usart, "  CANVAS_TL_POS:     0x{:08x}", lcdc.canvas_tl_pos().read().0);
    let _ = writeln!(usart, "  CANVAS_BR_POS:     0x{:08x}", lcdc.canvas_br_pos().read().0);
    let _ = writeln!(usart, "  STATUS:            0x{:08x}", lcdc.status().read().0);
    let _ = writeln!(usart, "  LCD_SINGLE:        0x{:08x}", lcdc.lcd_single().read().0);
    let _ = writeln!(usart, "  LCD_MEM:           0x{:08x}", lcdc.lcd_mem().read().0);
    let _ = writeln!(usart, "  TE_CONF:           0x{:08x}", lcdc.te_conf().read().0);
    let _ = writeln!(usart, "  IRQ:               0x{:08x}", lcdc.irq().read().0);
    let _ = writeln!(usart, "---");
}

fn dump_clocks(usart: &mut impl Write) {
    let rcc_regs = pac::HPSYS_RCC;

    let _ = writeln!(usart, "\r\n--- Clock Info ---");
    let _ = writeln!(usart, "  clk_sys source: {:?}", rcc::get_clk_sys_source());
    if let Some(f) = rcc::get_clk_sys_freq() {
        let _ = writeln!(usart, "  clk_sys:     {} Hz", f.0);
    } else {
        let _ = writeln!(usart, "  clk_sys:     UNKNOWN");
    }
    if let Some(f) = rcc::get_hclk_freq() {
        let _ = writeln!(usart, "  hclk:        {} Hz", f.0);
    }
    if let Some(f) = rcc::get_pclk_freq() {
        let _ = writeln!(usart, "  pclk:        {} Hz", f.0);
    }
    if let Some(f) = rcc::get_clk_peri_freq() {
        let _ = writeln!(usart, "  clk_peri:    {} Hz", f.0);
    }
    if let Some(f) = rcc::get_clk_peri_div2_freq() {
        let _ = writeln!(usart, "  clk_peri/2:  {} Hz", f.0);
    }

    // MPI1/PSRAM clock source
    let csr = rcc_regs.csr().read();
    let sel_mpi1 = csr.sel_mpi1();
    let mpi1_src = match sel_mpi1 {
        0 => "SYSCLK",
        1 => "DLL1",
        2 => "DLL2",
        _ => "UNKNOWN",
    };
    let _ = writeln!(usart, "  sel_mpi1:    {} ({})", sel_mpi1, mpi1_src);

    // DLL2 status (index 1 in dllcr array: 0=DLL1, 1=DLL2)
    let dll2 = rcc_regs.dllcr(1).read();
    let _ = writeln!(usart, "  DLL2 STG:    {} (freq = {}MHz)", dll2.stg(), (dll2.stg() as u32 + 1) * 24);
    let _ = writeln!(usart, "  DLL2 EN:     {}", dll2.en());

    // MPI1 prescaler
    let mpi1 = pac::MPI1;
    let psclr = mpi1.psclr().read().0;
    let _ = writeln!(usart, "  MPI1 PSCLR:  {} (divider)", psclr);
    let _ = writeln!(usart, "  MPI1 CR:     0x{:08x}", mpi1.cr().read().0);
    let _ = writeln!(usart, "  MPI1 DCR:    0x{:08x}", mpi1.dcr().read().0);
    let _ = writeln!(usart, "---");
}

/// Ensure MPI1 (PSRAM) clock source is DLL2, not SYSCLK.
/// If MPI1 uses SYSCLK and we switch SYSCLK from 48MHz to 240MHz,
/// PSRAM timing calibration becomes invalid.
fn ensure_mpi1_on_dll2(usart: &mut impl Write) {
    let rcc_regs = pac::HPSYS_RCC;
    let sel_mpi1 = rcc_regs.csr().read().sel_mpi1();

    if sel_mpi1 != 2 {
        let _ = writeln!(usart, "  WARNING: MPI1 clock source is {} (not DLL2)!", sel_mpi1);
        let _ = writeln!(usart, "  Switching MPI1 to DLL2 to preserve PSRAM timing...");

        // Ensure DLL2 is enabled first
        let dll2 = pac::HPSYS_RCC.dllcr(1).read();
        if !dll2.en() {
            let _ = writeln!(usart, "  ERROR: DLL2 is disabled! Cannot switch MPI1 to DLL2.");
            let _ = writeln!(usart, "  PSRAM may malfunction after sysclk change.");
            return;
        }

        // Switch MPI1 clock source to DLL2 (value = 2)
        rcc_regs.csr().modify(|w| w.set_sel_mpi1(2));
        let _ = writeln!(usart, "  MPI1 clock source switched to DLL2.");
    } else {
        let _ = writeln!(usart, "  MPI1 already on DLL2, OK.");
    }
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // 1. Hardware init with 240MHz clock
    let mut config = sifli_hal::Config::default();
    config.rcc.dll1 = ConfigOption::Update(DllConfig { enable: true, stg: 9, div2: false });
    config.rcc.clk_sys_sel = ConfigOption::Update(ClkSysSel::Dll1);

    let p = sifli_hal::init(config);

    // 2. UART for debug
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\r\n\r\n========================================");
    let _ = writeln!(usart, "  CO5300 LCDC UART Debug");
    let _ = writeln!(usart, "========================================");

    dump_clocks(&mut usart);

    // Check and fix MPI1 clock source for PSRAM
    ensure_mpi1_on_dll2(&mut usart);

    // 2.5 PSRAM Memory Test
    let _ = writeln!(usart, "\r\n[PSRAM MEMTEST] Testing PSRAM region used by framebuffer...");
    let _ = writeln!(usart, "  FB_SIZE = {} bytes ({} KB)", FB_SIZE, FB_SIZE / 1024);
    {
        let base = core::ptr::addr_of_mut!(FB_BUF) as *mut u8;
        let _ = writeln!(usart, "  Base addr: 0x{:08x}", base as usize);
        let mut errors: u32 = 0;

        // Pattern 1: Walking 0x00
        let _ = writeln!(usart, "  Pattern 1: fill 0x00...");
        unsafe { core::ptr::write_bytes(base, 0x00, FB_SIZE); }
        for i in 0..FB_SIZE {
            let val = unsafe { base.add(i).read_volatile() };
            if val != 0x00 {
                if errors < 10 {
                    let _ = writeln!(usart, "    FAIL @ offset 0x{:06x}: expected 0x00, got 0x{:02x}", i, val);
                }
                errors += 1;
            }
        }

        // Pattern 2: Walking 0xFF
        let _ = writeln!(usart, "  Pattern 2: fill 0xFF...");
        unsafe { core::ptr::write_bytes(base, 0xFF, FB_SIZE); }
        for i in 0..FB_SIZE {
            let val = unsafe { base.add(i).read_volatile() };
            if val != 0xFF {
                if errors < 10 {
                    let _ = writeln!(usart, "    FAIL @ offset 0x{:06x}: expected 0xFF, got 0x{:02x}", i, val);
                }
                errors += 1;
            }
        }

        // Pattern 3: Walking 0x55/0xAA (checkerboard)
        let _ = writeln!(usart, "  Pattern 3: fill 0x55/0xAA alternating...");
        for i in 0..FB_SIZE {
            let pat = if i % 2 == 0 { 0x55u8 } else { 0xAAu8 };
            unsafe { base.add(i).write_volatile(pat); }
        }
        for i in 0..FB_SIZE {
            let expected = if i % 2 == 0 { 0x55u8 } else { 0xAAu8 };
            let val = unsafe { base.add(i).read_volatile() };
            if val != expected {
                if errors < 10 {
                    let _ = writeln!(usart, "    FAIL @ offset 0x{:06x}: expected 0x{:02x}, got 0x{:02x}", i, expected, val);
                }
                errors += 1;
            }
        }

        // Pattern 4: Address-based pattern (catches addressing issues)
        let _ = writeln!(usart, "  Pattern 4: address-based (low byte of offset)...");
        for i in 0..FB_SIZE {
            unsafe { base.add(i).write_volatile((i & 0xFF) as u8); }
        }
        for i in 0..FB_SIZE {
            let expected = (i & 0xFF) as u8;
            let val = unsafe { base.add(i).read_volatile() };
            if val != expected {
                if errors < 10 {
                    let _ = writeln!(usart, "    FAIL @ offset 0x{:06x}: expected 0x{:02x}, got 0x{:02x}", i, expected, val);
                }
                errors += 1;
            }
        }

        if errors == 0 {
            let _ = writeln!(usart, "  PSRAM MEMTEST: PASS (all {} bytes OK)", FB_SIZE);
        } else {
            let _ = writeln!(usart, "  PSRAM MEMTEST: FAIL ({} errors out of {} bytes)", errors, FB_SIZE);
            let _ = writeln!(usart, "  WARNING: Display artifacts expected with PSRAM errors!");
        }
    }

    // 3. Power-up sequence
    let _ = writeln!(usart, "\r\n[STEP 1] Power-up sequence...");
    let _pa26_pwr = gpio::Output::new(p.PA26, gpio::Level::High);
    let _ = writeln!(usart, "  PA26 = HIGH (power enable 1)");
    Timer::after_millis(10).await;

    let _pa38_pwr = gpio::Output::new(p.PA38, gpio::Level::High);
    let _ = writeln!(usart, "  PA38 = HIGH (power enable 2)");
    Timer::after_millis(10).await;
    let _ = writeln!(usart, "  Power-up done, waited 20ms total");

    // 4. LCDC Configuration
    let _ = writeln!(usart, "\r\n[STEP 2] LCDC Configuration...");
    let _ = writeln!(usart, "  Width={}, Height={}", WIDTH, HEIGHT);
    let _ = writeln!(usart, "  SPI Line Mode: FourLine4Data (QSPI)");
    let _ = writeln!(usart, "  Write Frequency: 50 MHz");

    let config = sifli_hal::lcdc::Config {
        width: WIDTH as u16,
        height: HEIGHT as u16,
        interface_config: SpiConfig {
            line_mode: lcdc::SpiLineMode::FourLine4Data,
            write_frequency: lcdc::FrequencyConfig::Freq(mhz(120)),
            ..Default::default()
        },
        ..Default::default()
    };

    let lcdc_inst = lcdc::Lcdc::new_qspi(
        p.LCDC1, Irqs,
        p.PA2, p.PA3, p.PA4, p.PA5, p.PA6, p.PA7, p.PA8,
        config
    );
    let _ = writeln!(usart, "  LCDC QSPI instance created (TE=PA2, CS=PA3, CLK=PA4, D0=PA5, D1=PA6, D2=PA7, D3=PA8)");

    dump_lcdc_regs(&mut usart);

    // 5. Bus + Reset + Panel
    let _ = writeln!(usart, "\r\n[STEP 3] Creating display bus and reset...");
    let disp_bus = QspiFlashBus::new(lcdc_inst);
    let _ = writeln!(usart, "  QspiFlashBus created");

    let rst = gpio::Output::new(p.PA0, gpio::Level::Low);
    let _ = writeln!(usart, "  PA0 (Reset) = LOW (assert reset)");

    let mut bl = gpio::Output::new(p.PA1, gpio::Level::Low);
    let _ = writeln!(usart, "  PA1 (Backlight) = LOW (off for now)");

    let panel = Co5300::<MyCo5300, _, _>::new(LCDResetOption::new_pin(rst));
    let _ = writeln!(usart, "  CO5300 panel driver created (IGNORE_ID_CHECK={}, INIT_PAGE_PARAM=0x{:02x})",
        MyCo5300::IGNORE_ID_CHECK, MyCo5300::INIT_PAGE_PARAM);

    // 6. Display init
    let _ = writeln!(usart, "\r\n[STEP 4] Initializing display driver...");
    let _ = writeln!(usart, "  This calls: hardware reset -> CO5300 init sequence -> sleep out -> display on");

    let display_result = DisplayDriver::builder(disp_bus, panel)
        .with_color_format(ColorFormat::RGB565)
        .init(&mut Delay).await;

    match &display_result {
        Ok(_) => {
            let _ = writeln!(usart, "  Display init: OK");
        }
        Err(_) => {
            let _ = writeln!(usart, "  Display init: FAILED!");
            let _ = writeln!(usart, "  Check: power supply, SPI wiring, CO5300 datasheet");
            dump_lcdc_regs(&mut usart);
            let _ = writeln!(usart, "\r\n  Halting.");
            loop { Timer::after_secs(10).await; }
        }
    }

    let mut display = display_result.unwrap();
    dump_lcdc_regs(&mut usart);

    // 7. Set brightness
    let _ = writeln!(usart, "\r\n[STEP 5] Setting brightness to 200...");
    match display.set_brightness(200).await {
        Ok(_) => { let _ = writeln!(usart, "  Brightness: OK"); }
        Err(_) => { let _ = writeln!(usart, "  Brightness: FAILED"); }
    }

    // 8. Backlight ON
    let _ = writeln!(usart, "\r\n[STEP 6] Enabling backlight...");
    bl.set_high();
    let _ = writeln!(usart, "  PA1 = HIGH (backlight on)");

    // 9. Framebuffer in PSRAM
    let fb_ptr = core::ptr::addr_of_mut!(FB_BUF);
    let _ = writeln!(usart, "\r\n[STEP 7] Drawing framebuffer (PSRAM @ 0x{:08x}, {} bytes)...",
        fb_ptr as usize, FB_SIZE);
    let fb = unsafe {
        let buf = fb_ptr as *mut Framebuffer<Rgb565, RawU16, LittleEndian, WIDTH, HEIGHT, FB_SIZE>;
        core::ptr::write_bytes(buf as *mut u8, 0, FB_SIZE);
        &mut *buf
    };

    // Fill with solid red first to verify basic display output
    let _ = writeln!(usart, "  Fill RED to verify display works...");
    fb.clear(Rgb565::RED).unwrap();

    let _ = writeln!(usart, "  Sending RED frame...");
    match display.write_frame(fb.data()).await {
        Ok(_) => { let _ = writeln!(usart, "  write_frame (RED): OK"); }
        Err(_) => { let _ = writeln!(usart, "  write_frame (RED): FAILED"); }
    }

    dump_lcdc_regs(&mut usart);
    let _ = writeln!(usart, "  Waiting 3s (should see RED screen)...");
    Timer::after_secs(3).await;

    // Fill GREEN
    let _ = writeln!(usart, "  Fill GREEN...");
    fb.clear(Rgb565::GREEN).unwrap();
    match display.write_frame(fb.data()).await {
        Ok(_) => { let _ = writeln!(usart, "  write_frame (GREEN): OK"); }
        Err(_) => { let _ = writeln!(usart, "  write_frame (GREEN): FAILED"); }
    }
    let _ = writeln!(usart, "  Waiting 3s (should see GREEN screen)...");
    Timer::after_secs(3).await;

    // Fill BLUE
    let _ = writeln!(usart, "  Fill BLUE...");
    fb.clear(Rgb565::BLUE).unwrap();
    match display.write_frame(fb.data()).await {
        Ok(_) => { let _ = writeln!(usart, "  write_frame (BLUE): OK"); }
        Err(_) => { let _ = writeln!(usart, "  write_frame (BLUE): FAILED"); }
    }
    let _ = writeln!(usart, "  Waiting 3s (should see BLUE screen)...");
    Timer::after_secs(3).await;

    // Now draw text
    let _ = writeln!(usart, "\r\n[STEP 8] Drawing text on WHITE background...");
    fb.clear(Rgb565::WHITE).unwrap();

    let style = MonoTextStyle::new(&FONT_10X20, Rgb565::BLACK);
    Text::new("Hello SF32!", Point::new(60, 50), style)
        .draw(fb)
        .unwrap();
    Text::new("Powered by SiFli-rs", Point::new(20, 180), style)
        .draw(fb)
        .unwrap();

    match display.write_frame(fb.data()).await {
        Ok(_) => { let _ = writeln!(usart, "  write_frame (text): OK"); }
        Err(_) => { let _ = writeln!(usart, "  write_frame (text): FAILED"); }
    }

    let _ = writeln!(usart, "\r\n========================================");
    let _ = writeln!(usart, "  Init complete. Looping frames every 3s");
    let _ = writeln!(usart, "========================================");

    // 10. Render loop
    let mut frame_count: u32 = 0;
    loop {
        frame_count += 1;
        let _ = writeln!(usart, "\r\nFrame #{}", frame_count);
        match display.write_frame(fb.data()).await {
            Ok(_) => { let _ = writeln!(usart, "  OK"); }
            Err(_) => {
                let _ = writeln!(usart, "  FAILED");
                dump_lcdc_regs(&mut usart);
            }
        }
        Timer::after_secs(3).await;
    }
}
