//! Text Firework Effect - Explode → Coalesce → Dissolve
//!
//! Displays "HAPPY NEW YEAR 2026!" one word at a time.
//! Sparks explode from a center point, fly outward with trails,
//! then converge to form text. The bright heads form the letters
//! while dim trails fade behind. After hovering, sparks fall away.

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

/// Soft circular blob with smooth falloff
fn draw_blob(buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8) {
    pixel_add(buf, x, y, r, g, b);
    let r1 = (r as u16 * 155 / 256) as u8;
    let g1 = (g as u16 * 155 / 256) as u8;
    let b1 = (b as u16 * 155 / 256) as u8;
    pixel_add(buf, x - 1, y, r1, g1, b1);
    pixel_add(buf, x + 1, y, r1, g1, b1);
    pixel_add(buf, x, y - 1, r1, g1, b1);
    pixel_add(buf, x, y + 1, r1, g1, b1);
    let r2 = (r as u16 * 80 / 256) as u8;
    let g2 = (g as u16 * 80 / 256) as u8;
    let b2 = (b as u16 * 80 / 256) as u8;
    pixel_add(buf, x - 1, y - 1, r2, g2, b2);
    pixel_add(buf, x + 1, y - 1, r2, g2, b2);
    pixel_add(buf, x - 1, y + 1, r2, g2, b2);
    pixel_add(buf, x + 1, y + 1, r2, g2, b2);
    let r3 = (r as u16 * 30 / 256) as u8;
    let g3 = (g as u16 * 30 / 256) as u8;
    let b3 = (b as u16 * 30 / 256) as u8;
    pixel_add(buf, x - 2, y, r3, g3, b3);
    pixel_add(buf, x + 2, y, r3, g3, b3);
    pixel_add(buf, x, y - 2, r3, g3, b3);
    pixel_add(buf, x, y + 2, r3, g3, b3);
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

// --- 5x7 bitmap font ---
fn font_glyph(ch: u8) -> [u8; 5] {
    match ch {
        b'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        b'A' => [0x7E, 0x09, 0x09, 0x09, 0x7E],
        b'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        b'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        b'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        b'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        b'W' => [0x3F, 0x40, 0x30, 0x40, 0x3F],
        b'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        b'!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
        b' ' => [0x00, 0x00, 0x00, 0x00, 0x00],
        b'2' => [0x71, 0x49, 0x49, 0x49, 0x46],
        b'0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        b'6' => [0x3E, 0x49, 0x49, 0x49, 0x30],
        _ =>    [0x00, 0x00, 0x00, 0x00, 0x00],
    }
}

// ============================================================
// Text Spark system: particles that fly out then converge to text
// ============================================================

const MAX_TEXT_SPARKS: usize = 100;
const TRAIL_HIST: usize = 8;

#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
enum TMode {
    Fly = 0,    // flying: first outward burst, then homing to target
    Hover = 1,  // holding at target, twinkling
    Fall = 2,   // falling with gravity
}

#[derive(Clone, Copy)]
struct TextSpark {
    active: bool,
    x: i32, y: i32,       // fixed-point <<8
    vx: i32, vy: i32,     // fixed-point <<8
    target_x: i32,         // screen coords
    target_y: i32,
    mode: TMode,
    age: u16,              // frames since spawn
    hover_timer: u8,
    life: u8,              // for fall phase
    r: u8, g: u8, b: u8,
    // Trail history (screen coords)
    trail_x: [i16; TRAIL_HIST],
    trail_y: [i16; TRAIL_HIST],
    trail_len: u8,
}

impl TextSpark {
    const fn new() -> Self {
        Self {
            active: false, x: 0, y: 0, vx: 0, vy: 0,
            target_x: 0, target_y: 0,
            mode: TMode::Fly, age: 0, hover_timer: 0, life: 0,
            r: 0, g: 0, b: 0,
            trail_x: [0; TRAIL_HIST], trail_y: [0; TRAIL_HIST], trail_len: 0,
        }
    }
}

/// Get the screen-x center of a character within a word layout
fn char_center_x(word: &[u8], char_idx: usize, scale: i32) -> i32 {
    let char_count = word.len() as i32;
    let text_w = char_count * 6 - 1;
    let half_w = text_w * scale / 2;
    let text_cx = WIDTH_I / 2;
    // Character occupies glyph columns [char_idx*6 .. char_idx*6+4]
    let char_gx = char_idx as i32 * 6 + 2; // center column
    text_cx - half_w + char_gx * scale
}

/// Spawn text sparks for a single character within the word
/// center_x/center_y = explosion screen coords for this letter's rocket
/// char_idx = which character in the word
fn spawn_text_char(tsparks: &mut [TextSpark; MAX_TEXT_SPARKS],
                   word: &[u8], char_idx: usize,
                   center_x: i32, center_y: i32,
                   color: (u8, u8, u8), scale: i32, rng: &mut Rng) {
    let char_count = word.len() as i32;
    let text_w = char_count * 6 - 1;
    let text_h = 7i32;
    let half_w = text_w * scale / 2;
    let half_h = text_h * scale / 2;
    let text_cx = WIDTH_I / 2;
    let text_cy = HEIGHT_I / 2 - 20;

    let cx_fp = center_x << 8;
    let cy_fp = center_y << 8;

    let ch = word[char_idx];
    let glyph = font_glyph(ch);
    let char_x = char_idx as i32 * 6;

    for col in 0..5i32 {
        let bits = glyph[col as usize];
        for row in 0..7i32 {
            if bits & (1 << row) == 0 { continue; }

            let gx = char_x + col;
            let gy = row;
            let target_x = text_cx - half_w + gx * scale;
            let target_y = text_cy - half_h + gy * scale;

            // Find a free slot
            let ts = match tsparks.iter_mut().find(|t| !t.active) {
                Some(t) => t,
                None => return, // no free slots
            };

            ts.active = true;
            ts.x = cx_fp;
            ts.y = cy_fp;
            ts.target_x = target_x;
            ts.target_y = target_y;
            ts.mode = TMode::Fly;
            ts.age = 0;
            ts.hover_timer = 55 + rng.range(20) as u8;
            ts.life = 50;
            ts.trail_len = 0;

            // Initial velocity: burst outward from this rocket's explosion point
            let dx = target_x - center_x;
            let dy = target_y - center_y;
            ts.vx = (dx << 8) / 6 + rng.range_i(-4, 5) * 256;
            ts.vy = (dy << 8) / 6 + rng.range_i(-4, 5) * 256;

            ts.r = color.0.saturating_add(rng.range(30) as u8).saturating_sub(15);
            ts.g = color.1.saturating_add(rng.range(30) as u8).saturating_sub(15);
            ts.b = color.2.saturating_add(rng.range(30) as u8).saturating_sub(15);
        }
    }
}

/// Update and draw all text sparks
fn update_text_sparks(tsparks: &mut [TextSpark; MAX_TEXT_SPARKS],
                      buf: &mut [u8], rng: &mut Rng) {
    for ts in tsparks.iter_mut() {
        if !ts.active { continue; }
        ts.age += 1;

        // --- Update trail history ---
        if ts.trail_len < TRAIL_HIST as u8 { ts.trail_len += 1; }
        for i in (1..ts.trail_len as usize).rev() {
            ts.trail_x[i] = ts.trail_x[i - 1];
            ts.trail_y[i] = ts.trail_y[i - 1];
        }
        ts.trail_x[0] = (ts.x >> 8) as i16;
        ts.trail_y[0] = (ts.y >> 8) as i16;

        // --- Physics by mode ---
        match ts.mode {
            TMode::Fly => {
                // Phase 1 (age < 14): outward burst, light drag
                // Phase 2 (age >= 14): gentle homing toward target
                if ts.age < 14 {
                    // Light drag during burst - fly outward freely
                    ts.vx = ts.vx * 245 / 256;
                    ts.vy = ts.vy * 245 / 256;
                } else {
                    // Homing: gently steer toward target
                    let dx = (ts.target_x << 8) - ts.x;
                    let dy = (ts.target_y << 8) - ts.y;
                    // Softer correction: ~12% per frame for gradual curve
                    ts.vx = ts.vx * 200 / 256 + dx / 8;
                    ts.vy = ts.vy * 200 / 256 + dy / 8;
                }

                ts.x += ts.vx;
                ts.y += ts.vy;

                // Check arrival (close to target)
                let dx = (ts.target_x << 8) - ts.x;
                let dy = (ts.target_y << 8) - ts.y;
                let dist_sq = (dx >> 8) * (dx >> 8) + (dy >> 8) * (dy >> 8);
                if dist_sq < 6 || ts.age > 55 {
                    // Snap to target
                    ts.x = ts.target_x << 8;
                    ts.y = ts.target_y << 8;
                    ts.vx = 0;
                    ts.vy = 0;
                    ts.mode = TMode::Hover;
                }
            }
            TMode::Hover => {
                // Tiny jitter at target
                ts.x = (ts.target_x << 8) + rng.range_i(-1, 2) * 48;
                ts.y = (ts.target_y << 8) + rng.range_i(-1, 2) * 48;

                if ts.hover_timer > 0 {
                    ts.hover_timer -= 1;
                } else {
                    ts.mode = TMode::Fall;
                    ts.vx = rng.range_i(-3, 4) << 7;
                    ts.vy = rng.range_i(-1, 2) << 7;
                    ts.life = 40 + rng.range(20) as u8;
                }
            }
            TMode::Fall => {
                ts.vy += 1 << 6; // gravity
                ts.vx = ts.vx * 250 / 256;
                ts.x += ts.vx;
                ts.y += ts.vy;
                ts.life = ts.life.saturating_sub(1);
                if ts.life == 0 {
                    ts.active = false;
                    continue;
                }
            }
        }

        let px = ts.x >> 8;
        let py = ts.y >> 8;
        if px < -20 || px >= WIDTH_I + 20 || py >= HEIGHT_I + 10 || py < -30 {
            ts.active = false;
            continue;
        }

        // --- Draw ---
        match ts.mode {
            TMode::Fly => {
                // Head: bright blob
                draw_blob(buf, px, py, ts.r, ts.g, ts.b);
                // Trail: fading dots from history
                for i in 0..ts.trail_len as usize {
                    let fade = (TRAIL_HIST - i) as u16;
                    let tr = (ts.r as u16 * fade / (TRAIL_HIST as u16 + 2)) as u8;
                    let tg = (ts.g as u16 * fade / (TRAIL_HIST as u16 + 2)) as u8;
                    let tb = (ts.b as u16 * fade / (TRAIL_HIST as u16 + 2)) as u8;
                    let tx = ts.trail_x[i] as i32;
                    let ty = ts.trail_y[i] as i32;
                    if i < 2 {
                        draw_glow(buf, tx, ty, tr, tg, tb);
                    } else {
                        pixel_add(buf, tx, ty, tr, tg, tb);
                    }
                }
            }
            TMode::Hover => {
                // Twinkling blob at target
                let flicker = rng.range(100);
                let (fr, fg, fb) = if flicker < 10 {
                    (ts.r / 2, ts.g / 2, ts.b / 2)
                } else if flicker < 18 {
                    (255u8.min(ts.r.saturating_add(50)),
                     255u8.min(ts.g.saturating_add(50)),
                     255u8.min(ts.b.saturating_add(50)))
                } else {
                    (ts.r, ts.g, ts.b)
                };
                draw_blob(buf, px, py, fr, fg, fb);
            }
            TMode::Fall => {
                let fade = (ts.life as u16 * 255 / 60).min(255) as u8;
                let fr = ((ts.r as u16 * fade as u16) >> 8) as u8;
                let fg = ((ts.g as u16 * fade as u16) >> 8) as u8;
                let fb = ((ts.b as u16 * fade as u16) >> 8) as u8;
                if ts.life > 30 {
                    draw_glow(buf, px, py, fr, fg, fb);
                } else {
                    pixel_add(buf, px, py, fr, fg, fb);
                }
            }
        }
    }
}

// ============================================================
// Background firework system (normal sparks as filler)
// ============================================================

const MAX_ROCKETS: usize = 4;
const MAX_SPARKS: usize = 180;
const MAX_FLASHES: usize = 4;
const ROCKET_TRAIL: usize = 12;

#[derive(Clone, Copy)]
struct Rocket {
    active: bool,
    x: i32, y: i32,
    vx: i32, vy: i32,
    fuse: u16,
    r: u8, g: u8, b: u8,
    trail_x: [i32; ROCKET_TRAIL],
    trail_y: [i32; ROCKET_TRAIL],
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
            trail_x: [0; ROCKET_TRAIL], trail_y: [0; ROCKET_TRAIL], trail_len: 0,
        }
    }
}
impl Spark {
    const fn new() -> Self {
        Self { active: false, x: 0, y: 0, vx: 0, vy: 0, life: 0, max_life: 0, r: 0, g: 0, b: 0 }
    }
}
impl Flash {
    const fn new() -> Self {
        Self { active: false, x: 0, y: 0, life: 0, r: 255, g: 255, b: 255, ray_len: [0; 8] }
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

fn spawn_flash(flashes: &mut [Flash; MAX_FLASHES], x: i32, y: i32, r: u8, g: u8, b: u8, rng: &mut Rng) {
    for f in flashes.iter_mut() {
        if !f.active {
            f.active = true;
            f.x = x >> 8; f.y = y >> 8;
            f.life = 2;
            f.r = r; f.g = g; f.b = b;
            for ray in f.ray_len.iter_mut() { *ray = 4 + rng.range(10) as u8; }
            break;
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
    match rng.range(8) {
        0 => (255, 30, 20),
        1 => (255, 180, 20),
        2 => (255, 220, 80),
        3 => (240, 240, 240),
        4 => (30, 220, 60),
        5 => (160, 40, 220),
        6 => (255, 100, 20),
        _ => (255, 40, 150),
    }
}

fn explode_normal(sparks: &mut [Spark; MAX_SPARKS], flashes: &mut [Flash; MAX_FLASHES],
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
        s.r = base_r.saturating_add(rng.range(40) as u8).saturating_sub(20);
        s.g = base_g.saturating_add(rng.range(40) as u8).saturating_sub(20);
        s.b = base_b.saturating_add(rng.range(40) as u8).saturating_sub(20);
        spawned += 1;
        if spawned >= 28 + rng.range(10) as usize { break; }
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

// --- Text state ---
#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
enum TextPhase {
    Idle = 0,     // normal fireworks only
    Active = 1,   // text sparks are alive (fly/hover/fall)
}

fn word_color(idx: usize) -> (u8, u8, u8) {
    match idx % 4 {
        0 => (255, 210, 60),   // gold
        1 => (255, 70, 50),    // red
        2 => (60, 255, 120),   // green
        _ => (255, 245, 210),  // warm white
    }
}

static WORDS: &[&[u8]] = &[b"HAPPY", b"NEW", b"YEAR", b"2026!"];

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

    let mut rng = Rng::new(0xF10E_0000);
    let mut rockets = [const { Rocket::new() }; MAX_ROCKETS];
    let mut sparks = [const { Spark::new() }; MAX_SPARKS];
    let mut flashes = [const { Flash::new() }; MAX_FLASHES];
    let mut tsparks = [const { TextSpark::new() }; MAX_TEXT_SPARKS];
    let mut frame: u32 = 0;

    let mut word_idx: usize = 0;
    let mut text_phase = TextPhase::Idle;
    let mut idle_timer: u16 = 40; // initial delay before first word

    // Text rockets: one per character (max 6 chars per word)
    const MAX_TEXT_ROCKETS: usize = 6;
    let mut tr_active = [false; MAX_TEXT_ROCKETS];
    let mut tr_x = [0i32; MAX_TEXT_ROCKETS];
    let mut tr_y = [0i32; MAX_TEXT_ROCKETS];
    let mut tr_vx = [0i32; MAX_TEXT_ROCKETS];
    let mut tr_vy = [0i32; MAX_TEXT_ROCKETS];
    let mut tr_fuse = [0u16; MAX_TEXT_ROCKETS];
    let mut tr_char_idx = [0u8; MAX_TEXT_ROCKETS]; // which char this rocket is for
    let mut tr_trail_x = [[0i32; ROCKET_TRAIL]; MAX_TEXT_ROCKETS];
    let mut tr_trail_y = [[0i32; ROCKET_TRAIL]; MAX_TEXT_ROCKETS];
    let mut tr_trail_len = [0usize; MAX_TEXT_ROCKETS];
    let mut text_rockets_flying = false;

    loop {
        frame += 1;

        // --- Text state machine ---
        match text_phase {
            TextPhase::Idle => {
                idle_timer = idle_timer.saturating_sub(1);
                if idle_timer == 0 && !text_rockets_flying {
                    // Launch one rocket per character
                    let word = WORDS[word_idx % WORDS.len()];
                    let n = word.len().min(MAX_TEXT_ROCKETS);
                    text_rockets_flying = true;

                    let text_cy = HEIGHT_I / 2 - 20; // text vertical center
                    let fuse: u16 = 25;
                    let g = 1i32 << 6; // gravity per frame (fixed-point <<8)
                    let t = fuse as i32;
                    let y0 = HEIGHT_I - 2;

                    for i in 0..n {
                        tr_active[i] = true;
                        tr_char_idx[i] = i as u8;

                        // Evenly spaced launch positions across bottom edge
                        let target_cx = char_center_x(word, i, 9);
                        let margin = 40;
                        let span = WIDTH_I - margin * 2;
                        let launch_x = margin + span * i as i32 / (n as i32 - 1).max(1);

                        tr_x[i] = launch_x << 8;
                        tr_y[i] = y0 << 8;
                        // Compute vx/vy so all rockets arrive at char center in exactly `fuse` frames
                        // x: no drag, vx = (target_x - launch_x) / t
                        tr_vx[i] = ((target_cx - launch_x) << 8) / t;
                        // y: with gravity g applied each frame before position update
                        // y(t) = y0 + vy0*t + g*t*(t+1)/2
                        // vy0 = ((target_cy - y0) << 8) / t - g*(t+1)/2
                        tr_vy[i] = ((text_cy - y0) << 8) / t - g * (t + 1) / 2;
                        tr_fuse[i] = fuse;
                        tr_trail_len[i] = 0;
                    }
                    // Deactivate unused slots
                    for i in n..MAX_TEXT_ROCKETS {
                        tr_active[i] = false;
                    }
                    // Clear old text sparks
                    for ts in tsparks.iter_mut() { ts.active = false; }
                }
            }
            TextPhase::Active => {
                // Check if all text sparks are done
                let any_alive = tsparks.iter().any(|ts| ts.active);
                if !any_alive {
                    text_phase = TextPhase::Idle;
                    idle_timer = 70 + rng.range(30) as u16;
                }
            }
        }

        // --- Fade ---
        fade_screen(buf);
        draw_title(buf);

        // --- Update text rockets ---
        if text_rockets_flying {
            let mut any_flying = false;
            for ri in 0..MAX_TEXT_ROCKETS {
                if !tr_active[ri] { continue; }
                any_flying = true;

                // Trail history
                if tr_trail_len[ri] < ROCKET_TRAIL { tr_trail_len[ri] += 1; }
                for i in (1..tr_trail_len[ri]).rev() {
                    tr_trail_x[ri][i] = tr_trail_x[ri][i - 1];
                    tr_trail_y[ri][i] = tr_trail_y[ri][i - 1];
                }
                tr_trail_x[ri][0] = tr_x[ri] >> 8;
                tr_trail_y[ri][0] = tr_y[ri] >> 8;

                tr_vy[ri] += 1 << 6;
                tr_x[ri] += tr_vx[ri];
                tr_y[ri] += tr_vy[ri];
                tr_fuse[ri] = tr_fuse[ri].saturating_sub(1);

                if tr_fuse[ri] == 0 || tr_vy[ri] > 0 {
                    // This rocket explodes → spawn sparks for its character
                    let cx = tr_x[ri] >> 8;
                    let cy = tr_y[ri] >> 8;
                    let color = word_color(word_idx % WORDS.len());
                    let word = WORDS[word_idx % WORDS.len()];
                    let ci = tr_char_idx[ri] as usize;

                    spawn_flash(&mut flashes, tr_x[ri], tr_y[ri],
                               color.0, color.1, color.2, &mut rng);
                    spawn_text_char(&mut tsparks, word, ci, cx, cy, color, 9, &mut rng);

                    tr_active[ri] = false;
                    // If this was the last rocket, switch to Active phase
                    if !tr_active.iter().any(|&a| a) {
                        text_phase = TextPhase::Active;
                        word_idx += 1;
                        text_rockets_flying = false;
                    }
                } else {
                    // Draw this rocket + trail
                    for i in 0..tr_trail_len[ri] {
                        let fade = 255 - (i as u16 * 255 / ROCKET_TRAIL as u16) as u8;
                        let tr_r = ((255u16 * fade as u16) >> 9) as u8;
                        let tr_g = ((220u16 * fade as u16) >> 9) as u8;
                        let tr_b = ((140u16 * fade as u16) >> 9) as u8;
                        pixel_add(buf, tr_trail_x[ri][i], tr_trail_y[ri][i], tr_r, tr_g, tr_b);
                    }
                    draw_glow(buf, tr_x[ri] >> 8, tr_y[ri] >> 8, 255, 240, 180);
                }
            }
            if !any_flying {
                text_rockets_flying = false;
            }
        }

        // --- Background fireworks (sparse during text) ---
        let launch_ok = if text_phase == TextPhase::Active {
            frame % 60 == 0 && rng.range(100) < 35
        } else if text_rockets_flying {
            false // don't launch during text rocket flight
        } else {
            frame % 35 == 0 || (frame % 18 == 0 && rng.range(100) < 25)
        };
        if launch_ok {
            for r in rockets.iter_mut() {
                if !r.active {
                    spawn_rocket(r, &mut rng);
                    break;
                }
            }
        }

        // Update normal rockets
        for r in rockets.iter_mut() {
            if !r.active { continue; }
            if r.trail_len < ROCKET_TRAIL { r.trail_len += 1; }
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
            if r.fuse == 0 || r.vy > 0 {
                explode_normal(&mut sparks, &mut flashes, r.x, r.y, &mut rng);
                r.active = false;
                continue;
            }
            for i in 0..r.trail_len {
                let fade = 255 - (i as u16 * 255 / ROCKET_TRAIL as u16) as u8;
                let tr = ((r.r as u16 * fade as u16) >> 9) as u8;
                let tg = ((r.g as u16 * fade as u16) >> 9) as u8;
                let tb = ((r.b as u16 * fade as u16) >> 9) as u8;
                pixel_add(buf, r.trail_x[i], r.trail_y[i], tr, tg, tb);
            }
            draw_glow(buf, r.x >> 8, r.y >> 8, r.r, r.g, r.b);
        }

        // Update normal sparks
        for s in sparks.iter_mut() {
            if !s.active { continue; }
            s.vy += 1 << 7;
            s.vx = s.vx * 252 / 256;
            s.vy = s.vy * 253 / 256;
            s.vx += rng.range_i(-1, 2) << 6;
            s.x += s.vx;
            s.y += s.vy;
            s.life = s.life.saturating_sub(1);
            if s.life == 0 { s.active = false; continue; }
            let px = s.x >> 8;
            let py = s.y >> 8;
            if px < -10 || px >= WIDTH_I + 10 || py >= HEIGHT_I || py < -50 {
                s.active = false; continue;
            }
            let life_ratio = (s.life as u16 * 255 / s.max_life as u16) as u8;
            let bright = if life_ratio > 180 { 255u8 }
                         else if life_ratio > 60 { life_ratio + 60 }
                         else { life_ratio * 3 };
            let dr = ((s.r as u16 * bright as u16) >> 8) as u8;
            let dg = ((s.g as u16 * bright as u16) >> 8) as u8;
            let db = ((s.b as u16 * bright as u16) >> 8) as u8;
            if life_ratio > 170 { draw_big_glow(buf, px, py, dr, dg, db); }
            else if life_ratio > 80 { draw_glow(buf, px, py, dr, dg, db); }
            else { pixel_add(buf, px, py, dr, dg, db); }
        }

        // Draw flashes
        for f in flashes.iter_mut() {
            if !f.active { continue; }
            draw_flash(buf, f);
            f.life = f.life.saturating_sub(1);
            if f.life == 0 { f.active = false; }
        }

        // --- Update & draw text sparks ---
        update_text_sparks(&mut tsparks, buf, &mut rng);

        display.write_frame(buf).await.unwrap();
        Timer::after_millis(16).await;
    }
}
