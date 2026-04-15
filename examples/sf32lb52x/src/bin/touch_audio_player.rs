//! Touch Audio Player — Tap emoji buttons to play sound clips
//!
//! Displays a 2x2 grid of emoji buttons on the CO5300 AMOLED (390x450).
//! Tapping a button plays the corresponding audio clip through the DAC.
//! Tapping another button during playback interrupts and switches.
//!
//! Pins:
//!   LCDC QSPI: PA0(RST), PA1(BL), PA2(TE), PA3(CS), PA4(CLK), PA5-PA8(D0-D3)
//!   I2C1: PA33 (SDA), PA37 (SCL)
//!   PA9:  Touch RSTN (active LOW reset)
//!   PA41: Touch INT  (active LOW interrupt)
//!   PA26/PA38: Power enable (LCD + Touch shared)

#![no_std]
#![no_main]

use defmt::info;
use defmt_rtt as _;
use panic_probe as _;

use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Delay, Timer};
use core::mem::MaybeUninit;

use sifli_hal::aud_pll::{AudioPll, AudPllFreq};
use sifli_hal::audio::{self, AudioDac};
use sifli_hal::bind_interrupts;
use sifli_hal::gpio::{self, Input, Pull};
use sifli_hal::i2c::{self, I2c};
use sifli_hal::lcdc::{self, SpiConfig};
use sifli_hal::mode::Blocking;
use sifli_hal::peripherals::I2C1;
use sifli_hal::rcc::{ConfigBuilder, Dll, DllStage, Sysclk};
use sifli_hal::time::mhz;

use display_driver::bus::QspiFlashBus;
use display_driver::panel::reset::LCDResetOption;
use display_driver::{ColorFormat, DisplayDriver};
use display_driver_co5300::{
    spec::{Co5300Spec, PanelSpec},
    Co5300,
};

use embedded_graphics::{
    framebuffer::Framebuffer,
    mono_font::{ascii::FONT_10X20, MonoTextStyle},
    pixelcolor::{
        raw::{LittleEndian, RawU16},
        Rgb565,
    },
    prelude::*,
    text::{Alignment, Text},
};

use ft6x36::{Ft6x36, Dimension};

// --- Display constants ---
const WIDTH: usize = 390;
const HEIGHT: usize = 450;
const WIDTH_I: i32 = WIDTH as i32;
const HEIGHT_I: i32 = HEIGHT as i32;
const FB_SIZE: usize = WIDTH * HEIGHT * 2;

// --- Button layout ---
const BTN_SIZE: i32 = 160;
const BUTTON_POSITIONS: [(i32, i32); 4] = [
    (23, 60),   // top-left: eyes
    (207, 60),  // top-right: white_check_mark
    (23, 240),  // bottom-left: three
    (207, 240), // bottom-right: mans_shoe
];

const BUTTON_NAMES: [&str; 4] = ["yanpai", "meiwenti", "biesan", "capixie"];

// --- Panel spec ---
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

// --- Framebuffer in PSRAM ---
#[link_section = ".psram_bss"]
static mut FB_BUF: MaybeUninit<[u8; FB_SIZE]> = MaybeUninit::uninit();

// --- DMA ring buffer in SRAM (DMAC1 cannot access PSRAM) ---
static mut DMA_BUF: [u32; 9600] = [0u32; 9600];

// --- Embedded resources ---
// Images: 160x160 RGB565 BigEndian
static IMG_EYES: &[u8] = include_bytes!("../../assets/eyes.raw");
static IMG_CHECK: &[u8] = include_bytes!("../../assets/white_check_mark.raw");
static IMG_THREE: &[u8] = include_bytes!("../../assets/three.raw");
static IMG_SHOE: &[u8] = include_bytes!("../../assets/mans_shoe.raw");
static IMAGES: [&[u8]; 4] = [IMG_EYES, IMG_CHECK, IMG_THREE, IMG_SHOE];

// Audio: 48kHz 16-bit stereo PCM
static PCM_YANPAI: &[u8] = include_bytes!("../../assets/yanpai.raw");
static PCM_MEIWENTI: &[u8] = include_bytes!("../../assets/meiwenti.raw");
static PCM_BIESAN: &[u8] = include_bytes!("../../assets/biesan.raw");
static PCM_CAPIXIE: &[u8] = include_bytes!("../../assets/capixie.raw");
static AUDIO_CLIPS: [&[u8]; 4] = [PCM_YANPAI, PCM_MEIWENTI, PCM_BIESAN, PCM_CAPIXIE];

bind_interrupts!(
    struct Irqs {
        LCDC1 => sifli_hal::lcdc::InterruptHandler<sifli_hal::peripherals::LCDC1>;
        AUDPRC => audio::InterruptHandler;
    }
);

// Touch button signal: touch task -> main
static TOUCH_SIGNAL: Signal<CriticalSectionRawMutex, u8> = Signal::new();

fn hit_test(x: i16, y: i16) -> Option<u8> {
    for (i, (bx, by)) in BUTTON_POSITIONS.iter().enumerate() {
        if x as i32 >= *bx
            && (x as i32) < bx + BTN_SIZE
            && y as i32 >= *by
            && (y as i32) < by + BTN_SIZE
        {
            return Some(i as u8);
        }
    }
    None
}

#[embassy_executor::task]
async fn touch_task(mut touch: Ft6x36<I2c<'static, I2C1, Blocking>>, mut int_pin: Input<'static>) {
    loop {
        int_pin.wait_for_falling_edge().await;
        if let Ok(evt) = touch.get_touch_event() {
            if let Some(p1) = evt.p1 {
                if let Some(btn) = hit_test(p1.x as i16, p1.y as i16) {
                    TOUCH_SIGNAL.signal(btn);
                }
            }
        }
    }
}

/// Draw an RGB565 BigEndian image onto the LE framebuffer, swapping bytes
fn draw_image_be_to_le(buf: &mut [u8], img_data: &[u8], x0: i32, y0: i32, img_w: i32, img_h: i32) {
    for row in 0..img_h {
        let dy = y0 + row;
        if dy < 0 || dy >= HEIGHT_I {
            continue;
        }
        for col in 0..img_w {
            let dx = x0 + col;
            if dx < 0 || dx >= WIDTH_I {
                continue;
            }
            let src = ((row * img_w + col) * 2) as usize;
            let dst = ((dy as usize) * WIDTH + dx as usize) * 2;
            // BigEndian -> LittleEndian: swap bytes
            buf[dst] = img_data[src + 1];
            buf[dst + 1] = img_data[src];
        }
    }
}

/// Draw status text at the bottom of the framebuffer
fn draw_status(buf: &mut [u8; FB_SIZE], text: &str) {
    // Clear bottom 30px
    let start = (HEIGHT - 30) * WIDTH * 2;
    for b in buf[start..].iter_mut() {
        *b = 0;
    }
    // Use Framebuffer transmute trick to draw text with embedded-graphics
    let fb = unsafe {
        &mut *(buf as *mut [u8; FB_SIZE]
            as *mut Framebuffer<Rgb565, RawU16, LittleEndian, WIDTH, HEIGHT, FB_SIZE>)
    };
    let style = MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE);
    Text::with_alignment(
        text,
        Point::new(WIDTH_I / 2, HEIGHT_I - 8),
        style,
        Alignment::Center,
    )
    .draw(fb)
    .unwrap();
}

/// Draw a highlight border around a button
fn draw_highlight(buf: &mut [u8], btn: usize, color: u16) {
    let (bx, by) = BUTTON_POSITIONS[btn];
    let thickness = 3;
    for t in 0..thickness {
        // Top and bottom edges
        for x in (bx - thickness)..(bx + BTN_SIZE + thickness) {
            set_pixel_le(buf, x, by - thickness + t, color);
            set_pixel_le(buf, x, by + BTN_SIZE + t, color);
        }
        // Left and right edges
        for y in (by - thickness)..(by + BTN_SIZE + thickness) {
            set_pixel_le(buf, bx - thickness + t, y, color);
            set_pixel_le(buf, bx + BTN_SIZE + t, y, color);
        }
    }
}

/// Clear a highlight border (draw black)
fn clear_highlight(buf: &mut [u8], btn: usize) {
    draw_highlight(buf, btn, 0x0000);
}

#[inline(always)]
fn set_pixel_le(buf: &mut [u8], x: i32, y: i32, color: u16) {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let offset = (y as usize * WIDTH + x as usize) * 2;
        let bytes = color.to_le_bytes();
        buf[offset] = bytes[0];
        buf[offset + 1] = bytes[1];
    }
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    info!("Touch Audio Player starting...");

    let config = sifli_hal::Config::default().with_rcc(
        const {
            ConfigBuilder::new()
                .with_sys(Sysclk::Dll1)
                .with_dll1(Dll::new().with_stg(DllStage::Mul10))
                .checked()
        },
    );
    let p = sifli_hal::init(config);

    // Power enable
    let _pa26_pwr = gpio::Output::new(p.PA26, gpio::Level::High);
    Timer::after_millis(10).await;
    let _pa38_pwr = gpio::Output::new(p.PA38, gpio::Level::High);
    Timer::after_millis(10).await;

    // Touch reset
    let mut touch_rst = gpio::Output::new(p.PA9, gpio::Level::Low);
    Timer::after_millis(5).await;
    touch_rst.set_high();
    Timer::after_millis(80).await;

    // Touch INT pin
    let int_pin = Input::new(p.PA41, Pull::Up);

    // I2C1 + ft6x36
    let i2c = I2c::new_blocking(p.I2C1, p.PA37, p.PA33, i2c::Config::default());
    let mut touch = Ft6x36::new(i2c, Dimension(390, 450));
    touch.init().unwrap();

    // Spawn touch task
    spawner.spawn(touch_task(touch, int_pin)).unwrap();

    // Audio PLL + DAC
    let pll = AudioPll::new(AudPllFreq::Mhz49_152);
    let mut dac = AudioDac::new(
        p.AUDPRC,
        p.DMAC1_CH1,
        &pll,
        Irqs,
        audio::DacConfig::default(),
    );

    // LCDC QSPI init
    let lcdc_config = sifli_hal::lcdc::Config {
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
        p.LCDC1, Irqs, p.PA2, p.PA3, p.PA4, p.PA5, p.PA6, p.PA7, p.PA8, lcdc_config,
    );
    let disp_bus = QspiFlashBus::new(lcdc_inst);
    let rst = gpio::Output::new(p.PA0, gpio::Level::Low);
    let mut bl = gpio::Output::new(p.PA1, gpio::Level::Low);
    let panel = Co5300::<MyCo5300, _, _>::new(LCDResetOption::new_pin(rst));

    let mut display = DisplayDriver::builder(disp_bus, panel)
        .with_color_format(ColorFormat::RGB565)
        .init(&mut Delay)
        .await
        .unwrap();
    display.set_brightness(255).await.unwrap();
    bl.set_high();

    // Framebuffer in PSRAM
    let buf: &mut [u8; FB_SIZE] = unsafe {
        let ptr = core::ptr::addr_of_mut!(FB_BUF) as *mut [u8; FB_SIZE];
        core::ptr::write_bytes(ptr as *mut u8, 0, FB_SIZE);
        &mut *ptr
    };

    // --- Draw static UI ---

    // Draw title text
    {
        let fb = unsafe {
            &mut *(buf as *mut [u8; FB_SIZE]
                as *mut Framebuffer<Rgb565, RawU16, LittleEndian, WIDTH, HEIGHT, FB_SIZE>)
        };
        let style = MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE);
        Text::with_alignment(
            "Touch Sound Player",
            Point::new(WIDTH_I / 2, 30),
            style,
            Alignment::Center,
        )
        .draw(fb)
        .unwrap();
    }

    // Draw 4 emoji buttons
    for (i, img_data) in IMAGES.iter().enumerate() {
        let (bx, by) = BUTTON_POSITIONS[i];
        draw_image_be_to_le(buf, img_data, bx, by, 160, 160);
    }

    // Draw initial status
    draw_status(buf, "Tap an emoji to play!");

    // Send initial frame
    display.write_frame(buf).await.unwrap();
    info!("UI drawn, waiting for touches...");

    // --- Main loop ---
    let dma_buf = unsafe { &mut *core::ptr::addr_of_mut!(DMA_BUF) };
    let mut active_btn: Option<usize> = None;

    loop {
        // Wait for a button press
        let btn = TOUCH_SIGNAL.wait().await as usize;
        info!("Button {} ({}) pressed", btn, BUTTON_NAMES[btn]);

        // Update UI: clear old highlight, draw new one
        if let Some(old) = active_btn {
            clear_highlight(buf, old);
            // Redraw the image that was under the old highlight border
            let (bx, by) = BUTTON_POSITIONS[old];
            draw_image_be_to_le(buf, IMAGES[old], bx, by, 160, 160);
        }
        // Yellow highlight: RGB565 = 0xFFE0
        draw_highlight(buf, btn, 0xFFE0);
        active_btn = Some(btn);

        // Update status text
        let status = match btn {
            0 => "Now playing: yanpai",
            1 => "Now playing: meiwenti",
            2 => "Now playing: biesan",
            3 => "Now playing: capixie",
            _ => "Now playing: ???",
        };
        draw_status(buf, status);
        display.write_frame(buf).await.unwrap();

        // --- Play audio with interrupt support ---
        let pcm_data = AUDIO_CLIPS[btn];
        let pcm_samples: &[u32] = unsafe {
            core::slice::from_raw_parts(pcm_data.as_ptr() as *const u32, pcm_data.len() / 4)
        };

        let mut stream = dac.start_stream(dma_buf);
        const CHUNK: usize = 2400;
        let mut interrupted = false;

        for chunk in pcm_samples.chunks(CHUNK) {
            // Check if a new button was pressed (non-blocking)
            if let Some(new_btn) = TOUCH_SIGNAL.try_take() {
                // Re-signal so the outer loop picks it up
                TOUCH_SIGNAL.signal(new_btn);
                interrupted = true;
                break;
            }
            if stream.write(chunk).await.is_err() {
                break;
            }
        }

        if !interrupted {
            // Drain ring buffer with silence
            let silence = [0u32; CHUNK];
            for _ in 0..8 {
                let _ = stream.write(&silence).await;
            }
        }

        stream.stop().await;

        if !interrupted {
            // Clear highlight and update status
            if let Some(old) = active_btn.take() {
                clear_highlight(buf, old);
                let (bx, by) = BUTTON_POSITIONS[old];
                draw_image_be_to_le(buf, IMAGES[old], bx, by, 160, 160);
            }
            draw_status(buf, "Tap an emoji to play!");
            display.write_frame(buf).await.unwrap();
        }
    }
}
