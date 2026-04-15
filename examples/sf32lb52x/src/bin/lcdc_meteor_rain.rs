//! Meteor Rain with Firework Splash Effect
//!
//! Black background with colorful falling meteors.
//! When a meteor hits the ground, it explodes into firework-like particles.

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;

use embassy_executor::Spawner;
use embassy_time::{Delay, Timer};
use core::mem::MaybeUninit;

use sifli_hal::lcdc::SpiConfig;
use sifli_hal::time::mhz;
use sifli_hal::{gpio, lcdc};
use sifli_hal::rcc::{ClkSysSel, ConfigOption, DllConfig};
use sifli_hal::bind_interrupts;

use display_driver::{ColorFormat, DisplayDriver};
use display_driver::bus::QspiFlashBus;
use display_driver_co5300::{Co5300, spec::{PanelSpec, Co5300Spec}};
use display_driver::panel::reset::LCDResetOption;

use embedded_graphics::{
    framebuffer::Framebuffer,
    pixelcolor::{raw::{LittleEndian, RawU16}, Rgb565},
    prelude::*,
    mono_font::{ascii::FONT_10X20, MonoTextStyle},
    text::{Alignment, Text},
};

const WIDTH: usize = 390;
const HEIGHT: usize = 450;
const WIDTH_I: i32 = WIDTH as i32;
const HEIGHT_I: i32 = HEIGHT as i32;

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

const FB_SIZE: usize = WIDTH * HEIGHT * 2;

#[link_section = ".psram_bss"]
static mut FB_BUF: MaybeUninit<[u8; FB_SIZE]> = MaybeUninit::uninit();

bind_interrupts!(
    struct Irqs {
        LCDC1 => sifli_hal::lcdc::InterruptHandler<sifli_hal::peripherals::LCDC1>;
    }
);

// --- Simple xorshift RNG ---
struct Rng(u32);
impl Rng {
    fn new(seed: u32) -> Self { Self(seed) }
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    /// Random in [0, max)
    fn range(&mut self, max: u32) -> u32 {
        self.next() % max
    }
    /// Random i32 in [min, max)
    fn range_i(&mut self, min: i32, max: i32) -> i32 {
        min + (self.next() % (max - min) as u32) as i32
    }
}

// --- RGB565 LE helpers ---
fn blend_add(base: u16, r: u8, g: u8, b: u8) -> u16 {
    // Extract base components
    let br = ((base >> 11) & 0x1F) as u8;
    let bg = ((base >> 5) & 0x3F) as u8;
    let bb = (base & 0x1F) as u8;
    // Add (5-bit r, 6-bit g, 5-bit b)
    let nr = (br + (r >> 3)).min(31);
    let ng = (bg + (g >> 2)).min(63);
    let nb = (bb + (b >> 3)).min(31);
    ((nr as u16) << 11) | ((ng as u16) << 5) | (nb as u16)
}

#[inline(always)]
fn set_pixel_rgb565(buf: &mut [u8], x: i32, y: i32, color: u16) {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let offset = (y as usize * WIDTH + x as usize) * 2;
        let bytes = color.to_le_bytes();
        buf[offset] = bytes[0];
        buf[offset + 1] = bytes[1];
    }
}

fn get_pixel_rgb565(buf: &[u8], x: i32, y: i32) -> u16 {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let offset = (y as usize * WIDTH + x as usize) * 2;
        u16::from_le_bytes([buf[offset], buf[offset + 1]])
    } else {
        0
    }
}

fn set_pixel_add(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let base = get_pixel_rgb565(buf, x, y);
        set_pixel_rgb565(buf, x, y, blend_add(base, r, g, b));
    }
}

/// Draw a soft glow dot (3x3 with center brighter)
fn draw_glow(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    set_pixel_add(buf, x, y, r, g, b);
    let hr = r / 3;
    let hg = g / 3;
    let hb = b / 3;
    set_pixel_add(buf, x - 1, y, hr, hg, hb);
    set_pixel_add(buf, x + 1, y, hr, hg, hb);
    set_pixel_add(buf, x, y - 1, hr, hg, hb);
    set_pixel_add(buf, x, y + 1, hr, hg, hb);
}

// --- Particle types ---
const MAX_METEORS: usize = 8;
const MAX_SPARKS: usize = 128;
const TRAIL_LEN: usize = 12;

struct Meteor {
    active: bool,
    x: i32,           // fixed-point x8
    y: i32,           // fixed-point x8
    vx: i32,          // velocity x8
    vy: i32,          // velocity x8
    r: u8, g: u8, b: u8,
    trail_x: [i32; TRAIL_LEN],
    trail_y: [i32; TRAIL_LEN],
    trail_len: usize,
}

struct Spark {
    active: bool,
    x: i32,   // fixed-point x8
    y: i32,   // fixed-point x8
    vx: i32,
    vy: i32,
    life: u8,
    r: u8, g: u8, b: u8,
}

impl Meteor {
    const fn new() -> Self {
        Self {
            active: false,
            x: 0, y: 0, vx: 0, vy: 0,
            r: 255, g: 255, b: 255,
            trail_x: [0; TRAIL_LEN],
            trail_y: [0; TRAIL_LEN],
            trail_len: 0,
        }
    }
}

impl Spark {
    const fn new() -> Self {
        Self {
            active: false,
            x: 0, y: 0, vx: 0, vy: 0,
            life: 0, r: 0, g: 0, b: 0,
        }
    }
}

fn spawn_meteor(m: &mut Meteor, rng: &mut Rng) {
    m.active = true;
    m.x = rng.range_i(20, WIDTH_I as i32 - 20) << 8;
    m.y = -(rng.range(40) as i32) << 8;
    m.vx = rng.range_i(-2, 3) << 8;
    m.vy = rng.range_i(8, 16) << 8;
    m.trail_len = 0;

    // Random warm/cool color
    match rng.range(5) {
        0 => { m.r = 255; m.g = 120; m.b = 40; }  // orange
        1 => { m.r = 100; m.g = 180; m.b = 255; }  // ice blue
        2 => { m.r = 255; m.g = 60;  m.b = 60; }   // red
        3 => { m.r = 200; m.g = 255; m.b = 100; }   // lime
        _ => { m.r = 255; m.g = 255; m.b = 200; }   // white-yellow
    }
}

fn explode(sparks: &mut [Spark; MAX_SPARKS], x: i32, y: i32, r: u8, g: u8, b: u8, rng: &mut Rng) {
    let count = 16 + rng.range(16) as usize;
    let mut spawned = 0;
    for s in sparks.iter_mut() {
        if spawned >= count { break; }
        if s.active { continue; }

        s.active = true;
        s.x = x;
        s.y = y;
        // Spread upward and outward
        s.vx = rng.range_i(-14, 15) << 8;
        s.vy = rng.range_i(-16, -3) << 8;
        s.life = 20 + rng.range(20) as u8;
        // Color variation: mix base color with white/gold tones
        let shift = rng.range(100);
        if shift < 30 {
            // Golden sparks
            s.r = 255;
            s.g = 200u8.saturating_add(rng.range(55) as u8);
            s.b = 50 + rng.range(80) as u8;
        } else if shift < 50 {
            // White-hot core
            s.r = 220 + rng.range(35) as u8;
            s.g = 220 + rng.range(35) as u8;
            s.b = 200 + rng.range(55) as u8;
        } else {
            // Base color with random drift
            s.r = r.saturating_add(rng.range(60) as u8).saturating_sub(30);
            s.g = g.saturating_add(rng.range(60) as u8).saturating_sub(30);
            s.b = b.saturating_add(rng.range(60) as u8).saturating_sub(30);
        }
        spawned += 1;
    }
}

/// Dim the entire framebuffer (fade to black)
fn fade_screen(buf: &mut [u8]) {
    // Process 2 bytes (1 pixel) at a time
    for i in (0..FB_SIZE).step_by(2) {
        let val = u16::from_le_bytes([buf[i], buf[i + 1]]);
        if val == 0 { continue; }
        let r = ((val >> 11) & 0x1F).saturating_sub(1);
        let g = ((val >> 5) & 0x3F).saturating_sub(2);
        let b = (val & 0x1F).saturating_sub(1);
        let dimmed = (r << 11) | (g << 5) | b;
        let bytes = dimmed.to_le_bytes();
        buf[i] = bytes[0];
        buf[i + 1] = bytes[1];
    }
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let mut config = sifli_hal::Config::default();
    config.rcc.dll1 = ConfigOption::Update(DllConfig { enable: true, stg: 9, div2: false });
    config.rcc.clk_sys_sel = ConfigOption::Update(ClkSysSel::Dll1);
    let p = sifli_hal::init(config);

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
    display.set_brightness(255).await.unwrap();
    bl.set_high();

    let buf: &mut [u8; FB_SIZE] = unsafe {
        let ptr = core::ptr::addr_of_mut!(FB_BUF) as *mut [u8; FB_SIZE];
        core::ptr::write_bytes(ptr as *mut u8, 0, FB_SIZE);
        &mut *ptr
    };

    let mut rng = Rng::new(0xDEAD_BEEF);
    let mut meteors = [const { Meteor::new() }; MAX_METEORS];
    let mut sparks = [const { Spark::new() }; MAX_SPARKS];
    let mut frame: u32 = 0;

    loop {
        frame += 1;

        // Fade existing trails
        fade_screen(buf);

        // Redraw title text on black background (so fade doesn't erase it)
        // Clear text region (y: 5..30, full width)
        for y in 5..30 {
            for x in 0..WIDTH {
                let offset = (y * WIDTH + x) * 2;
                buf[offset] = 0;
                buf[offset + 1] = 0;
            }
        }
        {
            let fb = unsafe {
                &mut *(buf as *mut [u8; FB_SIZE]
                    as *mut Framebuffer<Rgb565, RawU16, LittleEndian, WIDTH, HEIGHT, FB_SIZE>)
            };
            let style = MonoTextStyle::new(&FONT_10X20, Rgb565::new(31, 0, 0));
            Text::with_alignment(
                "Powered by SiFli-rs",
                Point::new(WIDTH_I / 2, 22),
                style,
                Alignment::Center,
            )
            .draw(fb)
            .unwrap();
        }

        // Spawn new meteors periodically
        if frame % 8 == 0 {
            for m in meteors.iter_mut() {
                if !m.active {
                    spawn_meteor(m, &mut rng);
                    break;
                }
            }
        }

        // Update & draw meteors
        for m in meteors.iter_mut() {
            if !m.active { continue; }

            // Shift trail
            if m.trail_len < TRAIL_LEN { m.trail_len += 1; }
            for i in (1..m.trail_len).rev() {
                m.trail_x[i] = m.trail_x[i - 1];
                m.trail_y[i] = m.trail_y[i - 1];
            }
            m.trail_x[0] = m.x >> 8;
            m.trail_y[0] = m.y >> 8;

            // Gravity
            m.vy += 1 << 6;

            // Move
            m.x += m.vx;
            m.y += m.vy;

            let px = m.x >> 8;
            let py = m.y >> 8;

            // Hit ground?
            if py >= HEIGHT_I - 5 {
                explode(&mut sparks, m.x, (HEIGHT_I - 5) << 8, m.r, m.g, m.b, &mut rng);
                m.active = false;
                continue;
            }

            // Off screen horizontally?
            if px < -20 || px > WIDTH_I + 20 {
                m.active = false;
                continue;
            }

            // Draw trail (fading)
            for i in 0..m.trail_len {
                let fade = 255 - (i as u16 * 255 / TRAIL_LEN as u16) as u8;
                let tr = ((m.r as u16 * fade as u16) >> 8) as u8;
                let tg = ((m.g as u16 * fade as u16) >> 8) as u8;
                let tb = ((m.b as u16 * fade as u16) >> 8) as u8;
                draw_glow(buf, m.trail_x[i], m.trail_y[i], tr, tg, tb);
            }

            // Draw head (bright)
            draw_glow(buf, px, py, m.r, m.g, m.b);
            draw_glow(buf, px, py, m.r, m.g, m.b); // double for extra brightness
        }

        // Update & draw sparks
        for s in sparks.iter_mut() {
            if !s.active { continue; }

            // Gravity
            s.vy += 2 << 6;

            // Move
            s.x += s.vx;
            s.y += s.vy;

            s.life = s.life.saturating_sub(1);
            if s.life == 0 {
                s.active = false;
                continue;
            }

            let px = s.x >> 8;
            let py = s.y >> 8;

            // Bounce off ground
            if py >= HEIGHT_I - 2 {
                s.y = (HEIGHT_I - 3) << 8;
                s.vy = -(s.vy * 2 / 3);
                s.vx = s.vx * 3 / 4;
            }

            // Off screen
            if px < 0 || px >= WIDTH_I || py < -50 {
                s.active = false;
                continue;
            }

            // Brightness based on remaining life
            let bright = if s.life > 20 { 255u8 } else { s.life as u8 * 12 };
            let dr = ((s.r as u16 * bright as u16) >> 8) as u8;
            let dg = ((s.g as u16 * bright as u16) >> 8) as u8;
            let db = ((s.b as u16 * bright as u16) >> 8) as u8;

            set_pixel_add(buf, px, py, dr, dg, db);
            // Small glow for larger sparks
            if s.life > 15 {
                let hr = dr / 4;
                let hg = dg / 4;
                let hb = db / 4;
                set_pixel_add(buf, px - 1, py, hr, hg, hb);
                set_pixel_add(buf, px + 1, py, hr, hg, hb);
            }
        }

        display.write_frame(buf).await.unwrap();
        Timer::after_millis(16).await; // ~60fps target
    }
}
