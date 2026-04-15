//! LCDC Display Pattern Test
//!
//! Cycles through diagnostic patterns to identify display artifacts.
//! Uses UART to report which pattern is being shown.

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
use sifli_hal::{gpio, lcdc};
use sifli_hal::rcc::{ClkSysSel, ConfigOption, DllConfig};
use sifli_hal::bind_interrupts;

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

const FB_SIZE: usize = WIDTH * HEIGHT * 2; // RGB565 = 2 bytes per pixel

#[link_section = ".psram_bss"]
static mut FB_BUF: MaybeUninit<[u8; FB_SIZE]> = MaybeUninit::uninit();

bind_interrupts!(
    struct Irqs {
        LCDC1 => sifli_hal::lcdc::InterruptHandler<sifli_hal::peripherals::LCDC1>;
    }
);

/// RGB565 little-endian: pack into [low_byte, high_byte]
fn rgb565_le(r: u8, g: u8, b: u8) -> [u8; 2] {
    let val = ((r as u16 & 0xF8) << 8) | ((g as u16 & 0xFC) << 3) | ((b as u16) >> 3);
    val.to_le_bytes()
}

fn set_pixel(buf: &mut [u8], x: usize, y: usize, color: [u8; 2]) {
    let offset = (y * WIDTH + x) * 2;
    buf[offset] = color[0];
    buf[offset + 1] = color[1];
}

/// Pattern 1: Horizontal color bands (10 bands)
fn draw_horizontal_bands(buf: &mut [u8]) {
    let colors = [
        rgb565_le(255, 0, 0),     // Red
        rgb565_le(0, 255, 0),     // Green
        rgb565_le(0, 0, 255),     // Blue
        rgb565_le(255, 255, 0),   // Yellow
        rgb565_le(255, 0, 255),   // Magenta
        rgb565_le(0, 255, 255),   // Cyan
        rgb565_le(255, 255, 255), // White
        rgb565_le(128, 128, 128), // Gray
        rgb565_le(255, 128, 0),   // Orange
        rgb565_le(0, 0, 0),       // Black
    ];
    let band_height = HEIGHT / colors.len();
    for y in 0..HEIGHT {
        let band = (y / band_height).min(colors.len() - 1);
        let color = colors[band];
        for x in 0..WIDTH {
            set_pixel(buf, x, y, color);
        }
    }
}

/// Pattern 2: Vertical color bars (10 bars)
fn draw_vertical_bars(buf: &mut [u8]) {
    let colors = [
        rgb565_le(255, 0, 0),
        rgb565_le(0, 255, 0),
        rgb565_le(0, 0, 255),
        rgb565_le(255, 255, 0),
        rgb565_le(255, 0, 255),
        rgb565_le(0, 255, 255),
        rgb565_le(255, 255, 255),
        rgb565_le(128, 128, 128),
        rgb565_le(255, 128, 0),
        rgb565_le(0, 0, 0),
    ];
    let bar_width = WIDTH / colors.len();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let bar = (x / bar_width).min(colors.len() - 1);
            set_pixel(buf, x, y, colors[bar]);
        }
    }
}

/// Pattern 3: Checkerboard (8x8 pixel squares)
fn draw_checkerboard(buf: &mut [u8]) {
    let white = rgb565_le(255, 255, 255);
    let black = rgb565_le(0, 0, 0);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let color = if ((x / 8) + (y / 8)) % 2 == 0 { white } else { black };
            set_pixel(buf, x, y, color);
        }
    }
}

/// Pattern 4: Horizontal gradient (red 0->255 left to right)
fn draw_gradient_h(buf: &mut [u8]) {
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let r = (x * 255 / WIDTH) as u8;
            set_pixel(buf, x, y, rgb565_le(r, 0, 0));
        }
    }
}

/// Pattern 5: 1-pixel horizontal lines (alternating white/black)
fn draw_hlines(buf: &mut [u8]) {
    let white = rgb565_le(255, 255, 255);
    let black = rgb565_le(0, 0, 0);
    for y in 0..HEIGHT {
        let color = if y % 2 == 0 { white } else { black };
        for x in 0..WIDTH {
            set_pixel(buf, x, y, color);
        }
    }
}

/// Pattern 6: 1-pixel vertical lines (alternating white/black)
fn draw_vlines(buf: &mut [u8]) {
    let white = rgb565_le(255, 255, 255);
    let black = rgb565_le(0, 0, 0);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let color = if x % 2 == 0 { white } else { black };
            set_pixel(buf, x, y, color);
        }
    }
}

/// Pattern 7: Row number encoded as color (for stride debugging)
/// Each row gets a unique color based on row index
fn draw_row_index(buf: &mut [u8]) {
    for y in 0..HEIGHT {
        let r = (y & 0xFF) as u8;
        let g = ((y >> 1) & 0xFF) as u8;
        let b = ((y * 3) & 0xFF) as u8;
        let color = rgb565_le(r, g, b);
        for x in 0..WIDTH {
            set_pixel(buf, x, y, color);
        }
    }
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let mut config = sifli_hal::Config::default();
    config.rcc.dll1 = ConfigOption::Update(DllConfig { enable: true, stg: 9, div2: false });
    config.rcc.clk_sys_sel = ConfigOption::Update(ClkSysSel::Dll1);

    let p = sifli_hal::init(config);

    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();

    let _ = writeln!(usart, "\r\n========================================");
    let _ = writeln!(usart, "  LCDC Pattern Test ({}x{})", WIDTH, HEIGHT);
    let _ = writeln!(usart, "========================================");

    // Power-up
    let _pa26_pwr = gpio::Output::new(p.PA26, gpio::Level::High);
    Timer::after_millis(10).await;
    let _pa38_pwr = gpio::Output::new(p.PA38, gpio::Level::High);
    Timer::after_millis(10).await;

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
    let disp_bus = QspiFlashBus::new(lcdc_inst);
    let rst = gpio::Output::new(p.PA0, gpio::Level::Low);
    let mut bl = gpio::Output::new(p.PA1, gpio::Level::Low);
    let panel = Co5300::<MyCo5300, _, _>::new(LCDResetOption::new_pin(rst));

    let mut display = DisplayDriver::builder(disp_bus, panel)
        .with_color_format(ColorFormat::RGB565)
        .init(&mut Delay).await.unwrap();

    display.set_brightness(200).await.unwrap();
    bl.set_high();

    // Get raw framebuffer
    let buf: &mut [u8; FB_SIZE] = unsafe {
        let ptr = core::ptr::addr_of_mut!(FB_BUF) as *mut [u8; FB_SIZE];
        core::ptr::write_bytes(ptr as *mut u8, 0, FB_SIZE);
        &mut *ptr
    };

    let _ = writeln!(usart, "Display ready. Cycling patterns...\r\n");

    let patterns: &[(&str, fn(&mut [u8]))] = &[
        ("1: Horizontal color bands", draw_horizontal_bands),
        ("2: Vertical color bars", draw_vertical_bars),
        ("3: Checkerboard 8x8", draw_checkerboard),
        ("4: Red horizontal gradient", draw_gradient_h),
        ("5: H-lines (1px white/black)", draw_hlines),
        ("6: V-lines (1px white/black)", draw_vlines),
        ("7: Row-index colors (stride debug)", draw_row_index),
    ];

    loop {
        for (name, draw_fn) in patterns {
            let _ = writeln!(usart, ">> {}", name);
            draw_fn(buf);
            display.write_frame(buf).await.unwrap();
            Timer::after_secs(5).await;
        }
    }
}
