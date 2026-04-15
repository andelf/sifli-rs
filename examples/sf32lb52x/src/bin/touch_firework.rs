//! Touch Firework Effect
//!
//! Touch the screen to launch a rocket that flies to the touch point
//! and explodes into colorful firework bursts.
//!
//! Architecture: separate embassy tasks for touch input and rendering,
//! communicating via Signal to ensure quick taps are never missed.
//!
//! Pins:
//!   LCDC QSPI: PA0(RST), PA1(BL), PA2(TE), PA3(CS), PA4(CLK), PA5-PA8(D0-D3)
//!   I2C1: PA33 (SDA), PA37 (SCL)
//!   PA9:  Touch RSTN (active LOW reset)
//!   PA41: Touch INT  (active LOW interrupt)
//!   PA26/PA38: Power enable (LCD + Touch shared)

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;

use embassy_executor::Spawner;
use embassy_sync::signal::Signal;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Delay, Timer};
use core::mem::MaybeUninit;

use sifli_hal::lcdc::SpiConfig;
use sifli_hal::time::mhz;
use sifli_hal::{gpio, lcdc};
use sifli_hal::gpio::{Input, Pull};
use sifli_hal::i2c::{self, I2c};
use sifli_hal::mode::Blocking;
use sifli_hal::peripherals::I2C1;
use sifli_hal::rcc::{ConfigBuilder, Dll, DllStage, Sysclk};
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

use ft6x36::{Ft6x36, Dimension};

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

// Touch coordinates signal: touch task -> render task
static TOUCH_SIGNAL: Signal<CriticalSectionRawMutex, (i16, i16)> = Signal::new();

/// Touch task: interrupt-driven, never misses quick taps
#[embassy_executor::task]
async fn touch_task(
    mut touch: Ft6x36<I2c<'static, I2C1, Blocking>>,
    mut int_pin: Input<'static>,
) {
    loop {
        int_pin.wait_for_falling_edge().await;
        if let Ok(evt) = touch.get_touch_event() {
            if let Some(p1) = evt.p1 {
                TOUCH_SIGNAL.signal((p1.x as i16, p1.y as i16));
            }
        }
    }
}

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
    fn range(&mut self, max: u32) -> u32 { self.next() % max }
    fn range_i(&mut self, min: i32, max: i32) -> i32 {
        min + (self.next() % (max - min) as u32) as i32
    }
}

// --- Pixel helpers (fixed-point x256) ---
fn blend_add(base: u16, r: u8, g: u8, b: u8) -> u16 {
    let br = ((base >> 11) & 0x1F) as u8;
    let bg = ((base >> 5) & 0x3F) as u8;
    let bb = (base & 0x1F) as u8;
    let nr = (br + (r >> 3)).min(31);
    let ng = (bg + (g >> 2)).min(63);
    let nb = (bb + (b >> 3)).min(31);
    ((nr as u16) << 11) | ((ng as u16) << 5) | (nb as u16)
}

#[inline(always)]
fn set_pixel(buf: &mut [u8], x: i32, y: i32, color: u16) {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let offset = (y as usize * WIDTH + x as usize) * 2;
        let bytes = color.to_le_bytes();
        buf[offset] = bytes[0];
        buf[offset + 1] = bytes[1];
    }
}

fn get_pixel(buf: &[u8], x: i32, y: i32) -> u16 {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let offset = (y as usize * WIDTH + x as usize) * 2;
        u16::from_le_bytes([buf[offset], buf[offset + 1]])
    } else {
        0
    }
}

fn pixel_add(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let base = get_pixel(buf, x, y);
        set_pixel(buf, x, y, blend_add(base, r, g, b));
    }
}

fn draw_glow(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    pixel_add(buf, x, y, r, g, b);
    let hr = r / 3;
    let hg = g / 3;
    let hb = b / 3;
    pixel_add(buf, x - 1, y, hr, hg, hb);
    pixel_add(buf, x + 1, y, hr, hg, hb);
    pixel_add(buf, x, y - 1, hr, hg, hb);
    pixel_add(buf, x, y + 1, hr, hg, hb);
}

fn draw_big_glow(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    pixel_add(buf, x, y, r, g, b);
    let h = |v: u8| v / 2;
    let q = |v: u8| v / 4;
    pixel_add(buf, x - 1, y, h(r), h(g), h(b));
    pixel_add(buf, x + 1, y, h(r), h(g), h(b));
    pixel_add(buf, x, y - 1, h(r), h(g), h(b));
    pixel_add(buf, x, y + 1, h(r), h(g), h(b));
    pixel_add(buf, x - 1, y - 1, q(r), q(g), q(b));
    pixel_add(buf, x + 1, y - 1, q(r), q(g), q(b));
    pixel_add(buf, x - 1, y + 1, q(r), q(g), q(b));
    pixel_add(buf, x + 1, y + 1, q(r), q(g), q(b));
}

// --- Particles ---
const MAX_ROCKETS: usize = 5;
const MAX_SPARKS: usize = 200;
const MAX_FLASHES: usize = 5;
const TRAIL_LEN: usize = 16;

#[derive(Clone, Copy)]
struct Rocket {
    active: bool,
    x: i32, y: i32,       // fixed-point x256
    vx: i32, vy: i32,
    tx: i32, ty: i32,      // target position (fixed-point x256)
    r: u8, g: u8, b: u8,
    trail_x: [i32; TRAIL_LEN],
    trail_y: [i32; TRAIL_LEN],
    trail_len: usize,
}

impl Rocket {
    const fn new() -> Self {
        Self {
            active: false, x: 0, y: 0, vx: 0, vy: 0,
            tx: 0, ty: 0,
            r: 255, g: 200, b: 100,
            trail_x: [0; TRAIL_LEN], trail_y: [0; TRAIL_LEN], trail_len: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Spark {
    active: bool,
    x: i32, y: i32,
    vx: i32, vy: i32,
    life: u8,
    max_life: u8,
    r: u8, g: u8, b: u8,
    has_trail: bool,
    is_white_start: bool,
}

impl Spark {
    const fn new() -> Self {
        Self {
            active: false, x: 0, y: 0, vx: 0, vy: 0,
            life: 0, max_life: 0, r: 0, g: 0, b: 0,
            has_trail: false, is_white_start: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Flash {
    active: bool,
    x: i32, y: i32,
    life: u8,
    r: u8, g: u8, b: u8,
    ray_len: [u8; 8],
}

impl Flash {
    const fn new() -> Self {
        Self {
            active: false, x: 0, y: 0, life: 0,
            r: 255, g: 255, b: 255, ray_len: [0; 8],
        }
    }
}

fn draw_flash(buf: &mut [u8], f: &Flash) {
    if f.life == 2 {
        let radius: i32 = 12;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let dist_sq = dx * dx + dy * dy;
                if dist_sq <= radius * radius {
                    let falloff = 255 - (dist_sq * 220 / (radius * radius + 1)) as u8;
                    pixel_add(buf, f.x + dx, f.y + dy, falloff, falloff, (falloff as u16 * 220 / 255) as u8);
                }
            }
        }
        const DX8: [i32; 8] = [1, 1, 0, -1, -1, -1, 0, 1];
        const DY8: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
        for (i, &ray) in f.ray_len.iter().enumerate() {
            let len = ray as i32;
            for step in 1..=len {
                let fade = (200 - step * 180 / (len + 1)) as u8;
                pixel_add(buf, f.x + DX8[i] * step, f.y + DY8[i] * step, fade, fade, fade);
            }
        }
    } else {
        let radius: i32 = 4;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let dist_sq = dx * dx + dy * dy;
                if dist_sq <= radius * radius {
                    let falloff = (60 - (dist_sq * 50 / (radius * radius + 1))) as u8;
                    let fr = ((f.r as u16 * falloff as u16) >> 8) as u8;
                    let fg = ((f.g as u16 * falloff as u16) >> 8) as u8;
                    let fb = ((f.b as u16 * falloff as u16) >> 8) as u8;
                    pixel_add(buf, f.x + dx, f.y + dy, fr, fg, fb);
                }
            }
        }
    }
}

/// Launch a rocket from the bottom towards (target_x, target_y) in fixed-point coords
fn spawn_rocket(r: &mut Rocket, target_x: i32, target_y: i32, rng: &mut Rng) {
    r.active = true;
    r.x = rng.range_i(WIDTH_I / 4, WIDTH_I * 3 / 4) << 8;
    r.y = (HEIGHT_I - 2) << 8;
    r.tx = target_x;
    r.ty = target_y;
    r.trail_len = 0;

    // Fly from bottom to target in ~25 frames
    let dx = target_x - r.x;
    let dy = target_y - r.y;
    r.vx = dx / 25;
    r.vy = dy / 25;

    r.r = 255;
    r.g = 180 + rng.range(60) as u8;
    r.b = 80 + rng.range(60) as u8;
}

/// Sine-ish table for circular explosion (24 directions, fixed-point x256)
const DIRS: usize = 24;
static COS_TAB: [i32; DIRS] = [
    256, 237, 181, 98, 0, -98, -181, -237,
    -256, -237, -181, -98, 0, 98, 181, 237,
    256, 237, 181, 98, 0, -98, -181, -237,
];
static SIN_TAB: [i32; DIRS] = [
    0, 98, 181, 237, 256, 237, 181, 98,
    0, -98, -181, -237, -256, -237, -181, -98,
    0, 98, 181, 237, 256, 237, 181, 98,
];

fn explode(sparks: &mut [Spark; MAX_SPARKS], flashes: &mut [Flash; MAX_FLASHES], x: i32, y: i32, rng: &mut Rng) {
    let (base_r, base_g, base_b): (u8, u8, u8) = match rng.range(10) {
        0 => (255, 30, 20),
        1 => (255, 60, 60),
        2 => (255, 180, 20),
        3 => (255, 220, 80),
        4 => (240, 240, 240),
        5 => (30, 220, 60),
        6 => (160, 40, 220),
        7 => (255, 100, 20),
        8 => (255, 40, 150),
        _ => (60, 140, 255),
    };

    for f in flashes.iter_mut() {
        if !f.active {
            f.active = true;
            f.x = x >> 8;
            f.y = y >> 8;
            f.life = 2;
            f.r = base_r;
            f.g = base_g;
            f.b = base_b;
            for ray in f.ray_len.iter_mut() {
                *ray = 4 + rng.range(10) as u8;
            }
            break;
        }
    }

    let speed_base = 10 + rng.range(8) as i32;
    let mut spawned = 0;

    for s in sparks.iter_mut() {
        if s.active { continue; }

        let dir = spawned % DIRS;
        let speed_var = speed_base + rng.range_i(-3, 4);

        s.active = true;
        s.x = x;
        s.y = y;
        s.vx = (COS_TAB[dir] * speed_var) >> 8;
        s.vy = (SIN_TAB[dir] * speed_var) >> 8;
        s.vx += rng.range_i(-2, 3);
        s.vy += rng.range_i(-2, 3);
        s.vx <<= 8;
        s.vy <<= 8;

        s.max_life = 40 + rng.range(30) as u8;
        s.life = s.max_life;
        s.has_trail = rng.range(100) < 60;

        s.r = base_r.saturating_add(rng.range(40) as u8).saturating_sub(20);
        s.g = base_g.saturating_add(rng.range(40) as u8).saturating_sub(20);
        s.b = base_b.saturating_add(rng.range(40) as u8).saturating_sub(20);
        s.is_white_start = true;

        spawned += 1;
        if spawned >= 40 + rng.range(20) as usize { break; }
    }
}

fn fade_screen(buf: &mut [u8]) {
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

fn draw_title(buf: &mut [u8; FB_SIZE]) {
    let text_top = HEIGHT - 28;
    for y in text_top..HEIGHT {
        for x in 0..WIDTH {
            let offset = (y * WIDTH + x) * 2;
            buf[offset] = 0;
            buf[offset + 1] = 0;
        }
    }
    let fb = unsafe {
        &mut *(buf as *mut [u8; FB_SIZE]
            as *mut Framebuffer<Rgb565, RawU16, LittleEndian, WIDTH, HEIGHT, FB_SIZE>)
    };
    let style = MonoTextStyle::new(&FONT_10X20, Rgb565::new(31, 0, 0));
    Text::with_alignment(
        "Touch to launch fireworks!",
        Point::new(WIDTH_I / 2, HEIGHT_I - 8),
        style,
        Alignment::Center,
    )
    .draw(fb)
    .unwrap();
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let config = sifli_hal::Config::default().with_rcc(
        const {
            ConfigBuilder::new()
                .with_sys(Sysclk::Dll1)
                .with_dll1(Dll::new().with_stg(DllStage::Mul10))
                .checked()
        },
    );
    let p = sifli_hal::init(config);

    // Power enable (LCD + Touch shared)
    let _pa26_pwr = gpio::Output::new(p.PA26, gpio::Level::High);
    Timer::after_millis(10).await;
    let _pa38_pwr = gpio::Output::new(p.PA38, gpio::Level::High);
    Timer::after_millis(10).await;

    // Touch reset: LOW(5ms) -> HIGH -> wait 80ms
    let mut touch_rst = gpio::Output::new(p.PA9, gpio::Level::Low);
    Timer::after_millis(5).await;
    touch_rst.set_high();
    Timer::after_millis(80).await;

    // Touch INT pin (active LOW)
    let int_pin = Input::new(p.PA41, Pull::Up);

    // I2C1 + ft6x36 driver
    let i2c = I2c::new_blocking(p.I2C1, p.PA37, p.PA33, i2c::Config::default());
    let mut touch = Ft6x36::new(i2c, Dimension(390, 450));
    touch.init().unwrap();
    let _ = touch.set_gesture_minimum_angle(0x0A);
    let _ = touch.set_gesture_offset_left_right(0x19);
    let _ = touch.set_gesture_offset_up_down(0x19);
    let _ = touch.set_gesture_distance_left_right(0x19);
    let _ = touch.set_gesture_distance_up_down(0x19);
    let _ = touch.set_gesture_distance_zoom(0x32);

    // Spawn touch task (interrupt-driven, never misses quick taps)
    spawner.spawn(touch_task(touch, int_pin)).unwrap();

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
        p.LCDC1, Irqs,
        p.PA2, p.PA3, p.PA4, p.PA5, p.PA6, p.PA7, p.PA8,
        lcdc_config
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

    // Framebuffer in PSRAM
    let buf: &mut [u8; FB_SIZE] = unsafe {
        let ptr = core::ptr::addr_of_mut!(FB_BUF) as *mut [u8; FB_SIZE];
        core::ptr::write_bytes(ptr as *mut u8, 0, FB_SIZE);
        &mut *ptr
    };

    let mut rng = Rng::new(0xCAFE_BABE);
    let mut rockets = [const { Rocket::new() }; MAX_ROCKETS];
    let mut sparks = [const { Spark::new() }; MAX_SPARKS];
    let mut flashes = [const { Flash::new() }; MAX_FLASHES];
    let mut launch_cooldown: u32 = 0;

    loop {
        // 1. Check for touch events (non-blocking)
        if let Some((tx, ty)) = TOUCH_SIGNAL.try_take() {
            if launch_cooldown == 0 {
                let fx = (tx as i32) << 8;
                let fy = (ty as i32) << 8;
                for r in rockets.iter_mut() {
                    if !r.active {
                        spawn_rocket(r, fx, fy, &mut rng);
                        launch_cooldown = 8;
                        break;
                    }
                }
            }
        }
        launch_cooldown = launch_cooldown.saturating_sub(1);

        // 2. Fade screen
        fade_screen(buf);
        draw_title(buf);

        // 3. Update rockets
        for r in rockets.iter_mut() {
            if !r.active { continue; }

            // Update trail history
            if r.trail_len < TRAIL_LEN { r.trail_len += 1; }
            for i in (1..r.trail_len).rev() {
                r.trail_x[i] = r.trail_x[i - 1];
                r.trail_y[i] = r.trail_y[i - 1];
            }
            r.trail_x[0] = r.x >> 8;
            r.trail_y[0] = r.y >> 8;

            r.x += r.vx;
            r.y += r.vy;

            let px = r.x >> 8;
            let py = r.y >> 8;

            // Check if rocket reached near the target
            let dx = (r.x - r.tx).abs();
            let dy = (r.y - r.ty).abs();
            if dx < (12 << 8) && dy < (12 << 8) {
                explode(&mut sparks, &mut flashes, r.tx, r.ty, &mut rng);
                r.active = false;
                continue;
            }

            // Safety: deactivate if off-screen
            if px < -20 || px >= WIDTH_I + 20 || py < -20 || py >= HEIGHT_I + 20 {
                r.active = false;
                continue;
            }

            // Draw trail
            for i in 0..r.trail_len {
                let fade = 255 - (i as u16 * 255 / TRAIL_LEN as u16) as u8;
                let tr = ((r.r as u16 * fade as u16) >> 9) as u8;
                let tg = ((r.g as u16 * fade as u16) >> 9) as u8;
                let tb = ((r.b as u16 * fade as u16) >> 9) as u8;
                pixel_add(buf, r.trail_x[i], r.trail_y[i], tr, tg, tb);
            }

            // Draw rocket head
            draw_glow(buf, px, py, r.r, r.g, r.b);
        }

        // 4. Update & draw sparks
        for s in sparks.iter_mut() {
            if !s.active { continue; }

            s.vy += 1 << 7;
            s.vx = s.vx * 252 / 256;
            s.vy = s.vy * 253 / 256;
            s.vx += rng.range_i(-1, 2) << 6;
            s.vy += rng.range_i(-1, 2) << 6;

            s.x += s.vx;
            s.y += s.vy;

            s.life = s.life.saturating_sub(1);
            if s.life == 0 {
                s.active = false;
                continue;
            }

            let px = s.x >> 8;
            let py = s.y >> 8;

            if px < -10 || px >= WIDTH_I + 10 || py >= HEIGHT_I || py < -50 {
                s.active = false;
                continue;
            }

            let life_ratio = (s.life as u16 * 255 / s.max_life as u16) as u8;

            let t = if s.is_white_start {
                255u8.saturating_sub(life_ratio)
            } else { 255 };
            let cr = 255u8.saturating_sub(((255u16.saturating_sub(s.r as u16)) * t as u16 / 255) as u8);
            let cg = 255u8.saturating_sub(((255u16.saturating_sub(s.g as u16)) * t as u16 / 255) as u8);
            let cb = 255u8.saturating_sub(((255u16.saturating_sub(s.b as u16)) * t as u16 / 255) as u8);

            let bright = if life_ratio > 180 { 255u8 }
                else if life_ratio > 60 { life_ratio + 60 }
                else { life_ratio * 3 };

            let dr = ((cr as u16 * bright as u16) >> 8) as u8;
            let dg = ((cg as u16 * bright as u16) >> 8) as u8;
            let db = ((cb as u16 * bright as u16) >> 8) as u8;

            if s.has_trail {
                if s.life > s.max_life * 2 / 3 {
                    draw_big_glow(buf, px, py, dr, dg, db);
                } else if s.life > s.max_life / 3 {
                    draw_glow(buf, px, py, dr, dg, db);
                } else {
                    pixel_add(buf, px, py, dr, dg, db);
                }
            } else {
                if s.life > s.max_life / 2 {
                    draw_glow(buf, px, py, dr, dg, db);
                } else {
                    pixel_add(buf, px, py, dr, dg, db);
                }
            }
        }

        // 5. Draw and update flashes
        for f in flashes.iter_mut() {
            if !f.active { continue; }
            draw_flash(buf, f);
            f.life = f.life.saturating_sub(1);
            if f.life == 0 { f.active = false; }
        }

        // 6. Send frame
        display.write_frame(buf).await.unwrap();
        Timer::after_millis(16).await;
    }
}
