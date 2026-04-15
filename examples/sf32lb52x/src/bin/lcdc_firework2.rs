//! Firework Mixed Show
//!
//! Random mix of firework styles: Willow, Peony, WanderingStar, Starfield.
//! Each explosion randomly picks a style for variety.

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

// --- RNG ---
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

// --- Pixel helpers ---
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
    } else { 0 }
}

fn pixel_add(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let base = get_pixel(buf, x, y);
        set_pixel(buf, x, y, blend_add(base, r, g, b));
    }
}

fn draw_glow(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    pixel_add(buf, x, y, r, g, b);
    let hr = r / 3; let hg = g / 3; let hb = b / 3;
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

// --- Firework styles ---
#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
enum Style {
    Willow = 0,         // long droopy trails, gold/silver
    Peony = 1,          // dense spherical burst
    WanderingStar = 2,  // 游星/银鱼: bright beads with smooth curving paths
    Starfield = 3,      // 满天星: many twinkling points, slow drift
}

// --- Particles ---
const MAX_ROCKETS: usize = 5;
const MAX_SPARKS: usize = 250;
const MAX_FLASHES: usize = 5;
const TRAIL_LEN: usize = 16;

#[derive(Clone, Copy)]
struct Rocket {
    active: bool,
    x: i32, y: i32,
    vx: i32, vy: i32,
    fuse: u16,
    r: u8, g: u8, b: u8,
    trail_x: [i32; TRAIL_LEN],
    trail_y: [i32; TRAIL_LEN],
    trail_len: usize,
}

#[derive(Clone, Copy)]
struct Spark {
    active: bool,
    x: i32, y: i32,
    vx: i32, vy: i32,
    life: u8,
    max_life: u8,
    r: u8, g: u8, b: u8,
    style: Style,
    tip_flash: bool,
    turn_rate: i8,      // wandering star: angular velocity for smooth curves
}

#[derive(Clone, Copy)]
struct Flash {
    active: bool,
    x: i32, y: i32,
    life: u8,
    r: u8, g: u8, b: u8,
    ray_len: [u8; 8],
}

impl Rocket {
    const fn new() -> Self {
        Self {
            active: false, x: 0, y: 0, vx: 0, vy: 0, fuse: 0,
            r: 255, g: 200, b: 100,
            trail_x: [0; TRAIL_LEN], trail_y: [0; TRAIL_LEN], trail_len: 0,
        }
    }
}

impl Spark {
    const fn new() -> Self {
        Self {
            active: false, x: 0, y: 0, vx: 0, vy: 0,
            life: 0, max_life: 0, r: 0, g: 0, b: 0,
            style: Style::Peony, tip_flash: false, turn_rate: 0,
        }
    }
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
        // Frame 1: intense white flash, large radius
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
        // Short bright rays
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
        // Frame 2: tiny dim remnant, barely visible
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

fn spawn_rocket(r: &mut Rocket, rng: &mut Rng) {
    r.active = true;
    r.x = rng.range_i(60, WIDTH_I - 60) << 8;
    r.y = (HEIGHT_I - 2) << 8;
    r.vx = rng.range_i(-2, 3) << 8;
    r.vy = rng.range_i(-14, -9) << 8;
    r.fuse = 20 + rng.range(15) as u16;
    r.trail_len = 0;
    r.r = 255;
    r.g = 180 + rng.range(60) as u8;
    r.b = 80 + rng.range(60) as u8;
}

// cos/sin * 256, 24 directions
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

fn pick_color(rng: &mut Rng) -> (u8, u8, u8) {
    match rng.range(10) {
        0 => (255, 30, 20),       // 大红
        1 => (255, 60, 60),       // 朱红
        2 => (255, 180, 20),      // 金黄
        3 => (255, 220, 80),      // 亮金
        4 => (240, 240, 240),     // 银白
        5 => (30, 220, 60),       // 翠绿
        6 => (160, 40, 220),      // 紫色
        7 => (255, 100, 20),      // 橙色
        8 => (255, 40, 150),      // 玫红
        _ => (60, 140, 255),      // 宝蓝
    }
}

fn spawn_flash(flashes: &mut [Flash; MAX_FLASHES], x: i32, y: i32, r: u8, g: u8, b: u8, rng: &mut Rng) {
    for f in flashes.iter_mut() {
        if !f.active {
            f.active = true;
            f.x = x >> 8;
            f.y = y >> 8;
            f.life = 2;
            f.r = r; f.g = g; f.b = b;
            for ray in f.ray_len.iter_mut() {
                *ray = 4 + rng.range(10) as u8;
            }
            break;
        }
    }
}

/// Willow: long-life, heavy gravity, gold/silver, all have trails
fn explode_willow(sparks: &mut [Spark; MAX_SPARKS], flashes: &mut [Flash; MAX_FLASHES],
                  x: i32, y: i32, rng: &mut Rng) {
    // Willow is typically gold or silver
    let (base_r, base_g, base_b): (u8, u8, u8) = if rng.range(2) == 0 {
        (255, 200, 50)  // gold
    } else {
        (220, 220, 240) // silver
    };
    spawn_flash(flashes, x, y, base_r, base_g, base_b, rng);

    let speed_base = 8 + rng.range(5) as i32;
    let mut spawned = 0;
    for s in sparks.iter_mut() {
        if s.active { continue; }
        let dir = spawned % DIRS;
        let speed_var = speed_base + rng.range_i(-2, 3);
        s.active = true;
        s.x = x; s.y = y;
        s.vx = (COS_TAB[dir] * speed_var) >> 8;
        s.vy = (SIN_TAB[dir] * speed_var) >> 8;
        s.vx += rng.range_i(-1, 2);
        s.vy += rng.range_i(-1, 2);
        s.vx <<= 8; s.vy <<= 8;
        // Long life for droopy trails
        s.max_life = 70 + rng.range(40) as u8;
        s.life = s.max_life;
        s.style = Style::Willow;
        s.tip_flash = false;
        s.r = base_r.saturating_add(rng.range(30) as u8).saturating_sub(15);
        s.g = base_g.saturating_add(rng.range(30) as u8).saturating_sub(15);
        s.b = base_b.saturating_add(rng.range(30) as u8).saturating_sub(15);
        spawned += 1;
        if spawned >= 30 + rng.range(10) as usize { break; }
    }
}

/// Peony: dense spherical, medium life, uniform speed
fn explode_peony(sparks: &mut [Spark; MAX_SPARKS], flashes: &mut [Flash; MAX_FLASHES],
                 x: i32, y: i32, rng: &mut Rng) {
    let (base_r, base_g, base_b) = pick_color(rng);
    spawn_flash(flashes, x, y, base_r, base_g, base_b, rng);

    let speed_base = 10 + rng.range(6) as i32;
    let mut spawned = 0;
    for s in sparks.iter_mut() {
        if s.active { continue; }
        let dir = spawned % DIRS;
        let speed_var = speed_base + rng.range_i(-2, 3);
        s.active = true;
        s.x = x; s.y = y;
        s.vx = (COS_TAB[dir] * speed_var) >> 8;
        s.vy = (SIN_TAB[dir] * speed_var) >> 8;
        s.vx += rng.range_i(-3, 4);
        s.vy += rng.range_i(-3, 4);
        s.vx <<= 8; s.vy <<= 8;
        s.max_life = 35 + rng.range(25) as u8;
        s.life = s.max_life;
        s.style = Style::Peony;
        s.tip_flash = false;
        s.r = base_r.saturating_add(rng.range(40) as u8).saturating_sub(20);
        s.g = base_g.saturating_add(rng.range(40) as u8).saturating_sub(20);
        s.b = base_b.saturating_add(rng.range(40) as u8).saturating_sub(20);
        spawned += 1;
        if spawned >= 48 + rng.range(16) as usize { break; }
    }
}

/// Wandering Star / Silver Fish (游星/银鱼): bright beads with smooth curving paths
fn explode_wandering(sparks: &mut [Spark; MAX_SPARKS], flashes: &mut [Flash; MAX_FLASHES],
                     x: i32, y: i32, rng: &mut Rng) {
    // Mostly silver/white with occasional gold
    let (base_r, base_g, base_b): (u8, u8, u8) = match rng.range(3) {
        0 => (230, 230, 255),  // silver
        1 => (255, 240, 200),  // warm silver
        _ => (255, 210, 100),  // gold
    };
    spawn_flash(flashes, x, y, base_r, base_g, base_b, rng);

    let speed_base = 8 + rng.range(5) as i32;
    let mut spawned = 0;
    for s in sparks.iter_mut() {
        if s.active { continue; }
        let dir = spawned % DIRS;
        let speed_var = speed_base + rng.range_i(-2, 3);
        s.active = true;
        s.x = x; s.y = y;
        s.vx = (COS_TAB[dir] * speed_var) >> 8;
        s.vy = (SIN_TAB[dir] * speed_var) >> 8;
        s.vx += rng.range_i(-2, 3);
        s.vy += rng.range_i(-2, 3);
        s.vx <<= 8; s.vy <<= 8;
        s.max_life = 60 + rng.range(40) as u8;
        s.life = s.max_life;
        s.style = Style::WanderingStar;
        s.tip_flash = false;
        // Each bead gets a random angular velocity (smooth curving)
        s.turn_rate = rng.range_i(-4, 5) as i8;
        s.r = base_r.saturating_add(rng.range(20) as u8).saturating_sub(10);
        s.g = base_g.saturating_add(rng.range(20) as u8).saturating_sub(10);
        s.b = base_b.saturating_add(rng.range(20) as u8).saturating_sub(10);
        spawned += 1;
        if spawned >= 25 + rng.range(15) as usize { break; }
    }
}

/// Starfield (满天星): many tiny twinkling points, slow drift, long life
fn explode_starfield(sparks: &mut [Spark; MAX_SPARKS], flashes: &mut [Flash; MAX_FLASHES],
                     x: i32, y: i32, rng: &mut Rng) {
    // Starfield is typically gold, silver, or mixed warm
    let (base_r, base_g, base_b): (u8, u8, u8) = match rng.range(3) {
        0 => (255, 220, 100),  // warm gold
        1 => (230, 230, 255),  // cool silver
        _ => (255, 200, 150),  // warm white
    };
    spawn_flash(flashes, x, y, base_r, base_g, base_b, rng);

    // Low speed, many particles, wide spread
    let mut spawned = 0;
    for s in sparks.iter_mut() {
        if s.active { continue; }
        // Random direction with varying speed (not just DIRS-based)
        let speed = 3 + rng.range(8) as i32;
        let dir = spawned % DIRS;
        s.active = true;
        s.x = x; s.y = y;
        s.vx = (COS_TAB[dir] * speed) >> 8;
        s.vy = (SIN_TAB[dir] * speed) >> 8;
        // Extra randomness for scattered look
        s.vx += rng.range_i(-4, 5);
        s.vy += rng.range_i(-4, 5);
        s.vx <<= 8; s.vy <<= 8;
        // Very long life for lingering effect
        s.max_life = 100 + rng.range(60) as u8;
        s.life = s.max_life;
        s.style = Style::Starfield;
        s.tip_flash = false;
        // Slight color variation per star
        s.r = base_r.saturating_add(rng.range(30) as u8).saturating_sub(15);
        s.g = base_g.saturating_add(rng.range(30) as u8).saturating_sub(15);
        s.b = base_b.saturating_add(rng.range(30) as u8).saturating_sub(15);
        spawned += 1;
        if spawned >= 60 + rng.range(20) as usize { break; }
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
        "Powered by SiFli-rs",
        Point::new(WIDTH_I / 2, HEIGHT_I - 8),
        style,
        Alignment::Center,
    )
    .draw(fb)
    .unwrap();
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let config = sifli_hal::Config::default().with_rcc(
        const {
            ConfigBuilder::new()
                .with_sys(Sysclk::Dll1)
                .with_dll1(Dll::new().with_stg(DllStage::Mul10))
                .checked()
        },
    );
    let p = sifli_hal::init(config);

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
    let mut rockets = [const { Rocket::new() }; MAX_ROCKETS];
    let mut sparks = [const { Spark::new() }; MAX_SPARKS];
    let mut flashes = [const { Flash::new() }; MAX_FLASHES];
    let mut frame: u32 = 0;
    let mut starfield_cooldown: u32 = 0; // suppress launches while starfield is active
    let mut next_is_starfield = false;    // flag: next explosion should be starfield

    loop {
        frame += 1;
        if starfield_cooldown > 0 { starfield_cooldown -= 1; }

        fade_screen(buf);
        draw_title(buf);

        // Launch rockets (suppressed during starfield cooldown)
        if starfield_cooldown == 0 {
            if frame % 30 == 0 || (frame % 15 == 0 && rng.range(100) < 30) {
                for r in rockets.iter_mut() {
                    if !r.active {
                        // Every ~5th rocket is a starfield, aimed at center
                        if rng.range(5) == 0 {
                            next_is_starfield = true;
                            r.active = true;
                            // Aim near center horizontally
                            r.x = rng.range_i(WIDTH_I / 2 - 40, WIDTH_I / 2 + 40) << 8;
                            r.y = (HEIGHT_I - 2) << 8;
                            r.vx = rng.range_i(-1, 2) << 8; // minimal drift
                            r.vy = rng.range_i(-13, -10) << 8;
                            r.fuse = 22 + rng.range(8) as u16;
                            r.trail_len = 0;
                            r.r = 255; r.g = 220; r.b = 150;
                        } else {
                            next_is_starfield = false;
                            spawn_rocket(r, &mut rng);
                        }
                        break;
                    }
                }
            }
        }

        // Update rockets
        for r in rockets.iter_mut() {
            if !r.active { continue; }

            if r.trail_len < TRAIL_LEN { r.trail_len += 1; }
            for i in (1..r.trail_len).rev() {
                r.trail_x[i] = r.trail_x[i - 1];
                r.trail_y[i] = r.trail_y[i - 1];
            }
            r.trail_x[0] = r.x >> 8;
            r.trail_y[0] = r.y >> 8;

            r.vy += 1 << 6;
            r.x += r.vx;
            r.y += r.vy;
            r.fuse = r.fuse.saturating_sub(1);

            let px = r.x >> 8;
            let py = r.y >> 8;

            if r.fuse == 0 || r.vy > 0 {
                if next_is_starfield {
                    explode_starfield(&mut sparks, &mut flashes, r.x, r.y, &mut rng);
                    next_is_starfield = false;
                    starfield_cooldown = 40; // ~0.6s pause, then resume while stars still twinkle
                } else {
                    match rng.range(3) {
                        0 => explode_willow(&mut sparks, &mut flashes, r.x, r.y, &mut rng),
                        1 => explode_peony(&mut sparks, &mut flashes, r.x, r.y, &mut rng),
                        _ => explode_wandering(&mut sparks, &mut flashes, r.x, r.y, &mut rng),
                    }
                }
                r.active = false;
                continue;
            }

            // Draw rocket trail
            for i in 0..r.trail_len {
                let fade = 255 - (i as u16 * 255 / TRAIL_LEN as u16) as u8;
                let tr = ((r.r as u16 * fade as u16) >> 9) as u8;
                let tg = ((r.g as u16 * fade as u16) >> 9) as u8;
                let tb = ((r.b as u16 * fade as u16) >> 9) as u8;
                pixel_add(buf, r.trail_x[i], r.trail_y[i], tr, tg, tb);
            }
            draw_glow(buf, px, py, r.r, r.g, r.b);
        }

        // Update sparks
        for s in sparks.iter_mut() {
            if !s.active { continue; }

            // Style-specific physics
            match s.style {
                Style::Willow => {
                    // Heavy gravity → droop fast, low air resistance for long trails
                    s.vy += 1 << 8;
                    s.vx = s.vx * 254 / 256;
                    s.vy = s.vy * 255 / 256;
                }
                Style::Peony => {
                    s.vy += 1 << 7;
                    s.vx = s.vx * 252 / 256;
                    s.vy = s.vy * 253 / 256;
                    s.vx += rng.range_i(-1, 2) << 6;
                    s.vy += rng.range_i(-1, 2) << 6;
                }
                Style::WanderingStar => {
                    // Light gravity
                    s.vy += 1 << 5;
                    // Low drag to maintain speed
                    s.vx = s.vx * 254 / 256;
                    s.vy = s.vy * 254 / 256;
                    // Smooth rotation: rotate velocity vector by turn_rate
                    // Approximate small angle rotation: (vx', vy') = (vx - vy*t, vy + vx*t)
                    // where t = turn_rate / 64 (small fraction)
                    let rate = s.turn_rate as i32;
                    let old_vx = s.vx;
                    let old_vy = s.vy;
                    s.vx = old_vx - (old_vy >> 6) * rate;
                    s.vy = old_vy + (old_vx >> 6) * rate;
                    // Occasionally nudge turn_rate for variety
                    if rng.range(20) == 0 {
                        s.turn_rate = rng.range_i(-4, 5) as i8;
                    }
                }
                Style::Starfield => {
                    // Very light gravity, high drag → stars float and drift slowly
                    s.vy += 1 << 5;
                    s.vx = s.vx * 248 / 256;
                    s.vy = s.vy * 248 / 256;
                    // Gentle random drift for organic motion
                    s.vx += rng.range_i(-1, 2) << 5;
                    s.vy += rng.range_i(-1, 2) << 5;
                }
            }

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

            // Color: white-hot start → base color (WanderingStar/Starfield stay uniform)
            let (cr, cg, cb) = if s.style == Style::WanderingStar || s.style == Style::Starfield {
                (s.r, s.g, s.b)
            } else {
                let t = 255u8.saturating_sub(life_ratio);
                let cr = 255u8.saturating_sub(((255u16.saturating_sub(s.r as u16)) * t as u16 / 255) as u8);
                let cg = 255u8.saturating_sub(((255u16.saturating_sub(s.g as u16)) * t as u16 / 255) as u8);
                let cb = 255u8.saturating_sub(((255u16.saturating_sub(s.b as u16)) * t as u16 / 255) as u8);
                (cr, cg, cb)
            };

            let bright = if life_ratio > 180 { 255u8 }
                else if life_ratio > 60 { life_ratio + 60 }
                else { life_ratio * 3 };

            let dr = ((cr as u16 * bright as u16) >> 8) as u8;
            let dg = ((cg as u16 * bright as u16) >> 8) as u8;
            let db = ((cb as u16 * bright as u16) >> 8) as u8;

            // Style-specific rendering
            match s.style {
                Style::Willow => {
                    // Always glow for visible long trails
                    if life_ratio > 100 {
                        draw_big_glow(buf, px, py, dr, dg, db);
                    } else {
                        draw_glow(buf, px, py, dr, dg, db);
                    }
                }
                Style::Peony => {
                    if life_ratio > 170 {
                        draw_big_glow(buf, px, py, dr, dg, db);
                    } else if life_ratio > 80 {
                        draw_glow(buf, px, py, dr, dg, db);
                    } else {
                        pixel_add(buf, px, py, dr, dg, db);
                    }
                }
                Style::WanderingStar => {
                    // Bright bead with glow, always visible
                    draw_big_glow(buf, px, py, dr, dg, db);
                }
                Style::Starfield => {
                    // Twinkling: randomly skip ~30% of frames for flicker
                    let flicker = rng.range(100);
                    if flicker < 30 {
                        // Skip this frame → star "blinks off"
                    } else if flicker < 50 {
                        // Dim flash
                        pixel_add(buf, px, py, dr / 2, dg / 2, db / 2);
                    } else {
                        // Normal single pixel star
                        pixel_add(buf, px, py, dr, dg, db);
                    }
                }
            }
        }

        // Draw flashes
        for f in flashes.iter_mut() {
            if !f.active { continue; }
            draw_flash(buf, f);
            f.life = f.life.saturating_sub(1);
            if f.life == 0 { f.active = false; }
        }

        display.write_frame(buf).await.unwrap();
        Timer::after_millis(16).await;
    }
}
