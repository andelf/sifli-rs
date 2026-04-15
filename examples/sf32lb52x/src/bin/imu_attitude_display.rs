//! 9-Axis IMU Attitude Display
//!
//! Reads LSM6DS3TR-C (accel+gyro) + MMC5603NJ (mag) via I2C,
//! computes attitude with Madgwick 9DOF filter, renders artificial
//! horizon + compass + numeric readout on CO5300 AMOLED (390x450).

#![no_std]
#![no_main]

use defmt::info;
use defmt_rtt as _;
use panic_probe as _;

use core::mem::MaybeUninit;
use embassy_executor::Spawner;
use embassy_time::{Delay, Instant, Timer};
use embedded_io::Write as _;

use sifli_hal::bind_interrupts;
use sifli_hal::i2c::{self, I2c};
use sifli_hal::lcdc::{self, SpiConfig};
use sifli_hal::rcc::{ConfigBuilder, Dll, DllStage, Sysclk};
use sifli_hal::time::mhz;
use sifli_hal::usart::{Config as UartConfig, Uart};
use sifli_hal::{gpio, peripherals};

use display_driver::bus::QspiFlashBus;
use display_driver::panel::reset::LCDResetOption;
use display_driver::{ColorFormat, DisplayDriver};
use display_driver_co5300::spec::{Co5300Spec, PanelSpec};
use display_driver_co5300::Co5300;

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

use libm::{asinf, atan2f, cosf, sinf, sqrtf};

// ============================================================
// Display constants
// ============================================================
const WIDTH: usize = 390;
const HEIGHT: usize = 450;
const WIDTH_I: i32 = WIDTH as i32;
const HEIGHT_I: i32 = HEIGHT as i32;
const FB_SIZE: usize = WIDTH * HEIGHT * 2;

const PI: f32 = core::f32::consts::PI;

// RGB565 colors
const COL_SKY: u16 = 0x34BF; // light blue
const COL_GROUND: u16 = 0x8A22; // brown
const COL_BG: u16 = 0x0000; // black
const COL_WHITE: u16 = 0xFFFF;
const COL_YELLOW: u16 = 0xFFE0;
const COL_RED: u16 = 0xF800;
const COL_DARK_GRAY: u16 = 0x4208;

// Horizon layout
const HORIZON_CX: i32 = WIDTH_I / 2;
const HORIZON_CY: i32 = 160;
const HORIZON_R: i32 = 140;

// Compass layout
const COMPASS_CX: i32 = WIDTH_I / 2;
const COMPASS_CY: i32 = 350;
const COMPASS_R: i32 = 55;

// ============================================================
// Panel spec
// ============================================================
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

#[link_section = ".psram_bss"]
static mut FB_BUF: MaybeUninit<[u8; FB_SIZE]> = MaybeUninit::uninit();

// ============================================================
// Interrupt bindings
// ============================================================
bind_interrupts!(struct Irqs {
    LCDC1 => sifli_hal::lcdc::InterruptHandler<peripherals::LCDC1>;
    I2C3 => i2c::InterruptHandler<peripherals::I2C3>;
});

// ============================================================
// Sensor registers
// ============================================================
const LSM6_ADDR: u8 = 0x6A;
const LSM6_WHO_AM_I: u8 = 0x0F;
const LSM6_CTRL1_XL: u8 = 0x10;
const LSM6_CTRL2_G: u8 = 0x11;
const LSM6_CTRL3_C: u8 = 0x12;
const LSM6_STATUS: u8 = 0x1E;
const LSM6_OUT_GYRO: u8 = 0x22;
const LSM6_OUT_ACCEL: u8 = 0x28;

const MMC_ADDR: u8 = 0x30;
const MMC_XOUT0: u8 = 0x00;
const MMC_STATUS: u8 = 0x18;
const MMC_CTRL0: u8 = 0x1B;

// ============================================================
// Madgwick 9DOF filter
// ============================================================
struct MadgwickFilter {
    q0: f32,
    q1: f32,
    q2: f32,
    q3: f32,
    beta: f32,
    sample_period: f32,
}

impl MadgwickFilter {
    fn new(sample_period: f32, beta: f32) -> Self {
        Self {
            q0: 1.0,
            q1: 0.0,
            q2: 0.0,
            q3: 0.0,
            beta,
            sample_period,
        }
    }

    fn update(
        &mut self,
        gx: f32,
        gy: f32,
        gz: f32,
        ax: f32,
        ay: f32,
        az: f32,
        mx: f32,
        my: f32,
        mz: f32,
    ) {
        let q0 = self.q0;
        let q1 = self.q1;
        let q2 = self.q2;
        let q3 = self.q3;

        // Normalize accelerometer
        let norm = sqrtf(ax * ax + ay * ay + az * az);
        if norm < 1e-6 {
            return;
        }
        let ax = ax / norm;
        let ay = ay / norm;
        let az = az / norm;

        // Normalize magnetometer
        let norm = sqrtf(mx * mx + my * my + mz * mz);
        if norm < 1e-6 {
            // Fall back to 6DOF (IMU only)
            self.update_imu(gx, gy, gz, ax, ay, az);
            return;
        }
        let mx = mx / norm;
        let my = my / norm;
        let mz = mz / norm;

        // Auxiliary variables
        let _2q0 = 2.0 * q0;
        let _2q1 = 2.0 * q1;
        let _2q2 = 2.0 * q2;
        let _2q3 = 2.0 * q3;
        let q0q0 = q0 * q0;
        let q0q1 = q0 * q1;
        let q0q2 = q0 * q2;
        let q0q3 = q0 * q3;
        let q1q1 = q1 * q1;
        let q1q2 = q1 * q2;
        let q1q3 = q1 * q3;
        let q2q2 = q2 * q2;
        let q2q3 = q2 * q3;
        let q3q3 = q3 * q3;

        // Reference direction of Earth's magnetic field
        let hx = mx * (q0q0 + q1q1 - q2q2 - q3q3)
            + 2.0 * my * (q1q2 - q0q3)
            + 2.0 * mz * (q1q3 + q0q2);
        let hy = 2.0 * mx * (q1q2 + q0q3)
            + my * (q0q0 - q1q1 + q2q2 - q3q3)
            + 2.0 * mz * (q2q3 - q0q1);
        let _2bx = sqrtf(hx * hx + hy * hy);
        let _2bz = 2.0 * mx * (q1q3 - q0q2)
            + 2.0 * my * (q2q3 + q0q1)
            + mz * (q0q0 - q1q1 - q2q2 + q3q3);

        // Gradient descent corrective step
        let s0 = -_2q2 * (2.0 * (q1q3 - q0q2) - ax)
            + _2q1 * (2.0 * (q0q1 + q2q3) - ay)
            - _2bz * q2 * (_2bx * (0.5 - q2q2 - q3q3) + _2bz * (q1q3 - q0q2) - mx)
            + (-_2bx * q3 + _2bz * q1)
                * (_2bx * (q1q2 - q0q3) + _2bz * (q0q1 + q2q3) - my)
            + _2bx * q2 * (_2bx * (q0q2 + q1q3) + _2bz * (0.5 - q1q1 - q2q2) - mz);
        let s1 = _2q3 * (2.0 * (q1q3 - q0q2) - ax)
            + _2q0 * (2.0 * (q0q1 + q2q3) - ay)
            - 4.0 * q1 * (1.0 - 2.0 * (q1q1 + q2q2) - az)
            + _2bz * q3 * (_2bx * (0.5 - q2q2 - q3q3) + _2bz * (q1q3 - q0q2) - mx)
            + (_2bx * q2 + _2bz * q0)
                * (_2bx * (q1q2 - q0q3) + _2bz * (q0q1 + q2q3) - my)
            + (_2bx * q3 - 2.0 * _2bz * q1)
                * (_2bx * (q0q2 + q1q3) + _2bz * (0.5 - q1q1 - q2q2) - mz);
        let s2 = -_2q0 * (2.0 * (q1q3 - q0q2) - ax)
            + _2q3 * (2.0 * (q0q1 + q2q3) - ay)
            - 4.0 * q2 * (1.0 - 2.0 * (q1q1 + q2q2) - az)
            + (-2.0 * _2bx * q2 - _2bz * q0)
                * (_2bx * (0.5 - q2q2 - q3q3) + _2bz * (q1q3 - q0q2) - mx)
            + (_2bx * q1 + _2bz * q3)
                * (_2bx * (q1q2 - q0q3) + _2bz * (q0q1 + q2q3) - my)
            + (_2bx * q0 - 2.0 * _2bz * q2)
                * (_2bx * (q0q2 + q1q3) + _2bz * (0.5 - q1q1 - q2q2) - mz);
        let s3 = _2q1 * (2.0 * (q1q3 - q0q2) - ax)
            + _2q2 * (2.0 * (q0q1 + q2q3) - ay)
            + (-2.0 * _2bx * q3 + _2bz * q1)
                * (_2bx * (0.5 - q2q2 - q3q3) + _2bz * (q1q3 - q0q2) - mx)
            + (-_2bx * q0 + _2bz * q2)
                * (_2bx * (q1q2 - q0q3) + _2bz * (q0q1 + q2q3) - my)
            + _2bx * q1 * (_2bx * (q0q2 + q1q3) + _2bz * (0.5 - q1q1 - q2q2) - mz);

        let norm = sqrtf(s0 * s0 + s1 * s1 + s2 * s2 + s3 * s3);
        if norm < 1e-10 {
            return;
        }
        let s0 = s0 / norm;
        let s1 = s1 / norm;
        let s2 = s2 / norm;
        let s3 = s3 / norm;

        // Rate of change of quaternion
        let qd0 = 0.5 * (-q1 * gx - q2 * gy - q3 * gz) - self.beta * s0;
        let qd1 = 0.5 * (q0 * gx + q2 * gz - q3 * gy) - self.beta * s1;
        let qd2 = 0.5 * (q0 * gy - q1 * gz + q3 * gx) - self.beta * s2;
        let qd3 = 0.5 * (q0 * gz + q1 * gy - q2 * gx) - self.beta * s3;

        // Integrate
        self.q0 = q0 + qd0 * self.sample_period;
        self.q1 = q1 + qd1 * self.sample_period;
        self.q2 = q2 + qd2 * self.sample_period;
        self.q3 = q3 + qd3 * self.sample_period;

        // Normalize quaternion
        let norm =
            sqrtf(self.q0 * self.q0 + self.q1 * self.q1 + self.q2 * self.q2 + self.q3 * self.q3);
        self.q0 /= norm;
        self.q1 /= norm;
        self.q2 /= norm;
        self.q3 /= norm;
    }

    fn update_imu(&mut self, gx: f32, gy: f32, gz: f32, ax: f32, ay: f32, az: f32) {
        let q0 = self.q0;
        let q1 = self.q1;
        let q2 = self.q2;
        let q3 = self.q3;

        // Gradient descent corrective step (6DOF)
        let f0 = 2.0 * (q1 * q3 - q0 * q2) - ax;
        let f1 = 2.0 * (q0 * q1 + q2 * q3) - ay;
        let f2 = 2.0 * (0.5 - q1 * q1 - q2 * q2) - az;

        let s0 = -2.0 * q2 * f0 + 2.0 * q1 * f1;
        let s1 = 2.0 * q3 * f0 + 2.0 * q0 * f1 - 4.0 * q1 * f2;
        let s2 = -2.0 * q0 * f0 + 2.0 * q3 * f1 - 4.0 * q2 * f2;
        let s3 = 2.0 * q1 * f0 + 2.0 * q2 * f1;

        let norm = sqrtf(s0 * s0 + s1 * s1 + s2 * s2 + s3 * s3);
        if norm < 1e-10 {
            return;
        }
        let s0 = s0 / norm;
        let s1 = s1 / norm;
        let s2 = s2 / norm;
        let s3 = s3 / norm;

        let qd0 = 0.5 * (-q1 * gx - q2 * gy - q3 * gz) - self.beta * s0;
        let qd1 = 0.5 * (q0 * gx + q2 * gz - q3 * gy) - self.beta * s1;
        let qd2 = 0.5 * (q0 * gy - q1 * gz + q3 * gx) - self.beta * s2;
        let qd3 = 0.5 * (q0 * gz + q1 * gy - q2 * gx) - self.beta * s3;

        self.q0 = q0 + qd0 * self.sample_period;
        self.q1 = q1 + qd1 * self.sample_period;
        self.q2 = q2 + qd2 * self.sample_period;
        self.q3 = q3 + qd3 * self.sample_period;

        let norm =
            sqrtf(self.q0 * self.q0 + self.q1 * self.q1 + self.q2 * self.q2 + self.q3 * self.q3);
        self.q0 /= norm;
        self.q1 /= norm;
        self.q2 /= norm;
        self.q3 /= norm;
    }

    fn euler_angles(&self) -> (f32, f32, f32) {
        let q0 = self.q0;
        let q1 = self.q1;
        let q2 = self.q2;
        let q3 = self.q3;

        // Roll (x-axis rotation)
        let sinr = 2.0 * (q0 * q1 + q2 * q3);
        let cosr = 1.0 - 2.0 * (q1 * q1 + q2 * q2);
        let roll = atan2f(sinr, cosr);

        // Pitch (y-axis rotation)
        let sinp = 2.0 * (q0 * q2 - q3 * q1);
        let pitch = if sinp.abs() >= 1.0 {
            if sinp > 0.0 {
                PI / 2.0
            } else {
                -PI / 2.0
            }
        } else {
            asinf(sinp)
        };

        // Yaw (z-axis rotation)
        let siny = 2.0 * (q0 * q3 + q1 * q2);
        let cosy = 1.0 - 2.0 * (q2 * q2 + q3 * q3);
        let yaw = atan2f(siny, cosy);

        (roll, pitch, yaw)
    }
}

// ============================================================
// Drawing primitives
// ============================================================

#[inline(always)]
fn set_pixel(buf: &mut [u8], x: i32, y: i32, color: u16) {
    if x >= 0 && x < WIDTH_I && y >= 0 && y < HEIGHT_I {
        let offset = (y as usize * WIDTH + x as usize) * 2;
        let bytes = color.to_le_bytes();
        buf[offset] = bytes[0];
        buf[offset + 1] = bytes[1];
    }
}

fn fill_rect(buf: &mut [u8], x0: i32, y0: i32, w: i32, h: i32, color: u16) {
    let bytes = color.to_le_bytes();
    let x_start = x0.max(0) as usize;
    let x_end = (x0 + w).min(WIDTH_I) as usize;
    let y_start = y0.max(0) as usize;
    let y_end = (y0 + h).min(HEIGHT_I) as usize;
    for y in y_start..y_end {
        let row_base = y * WIDTH * 2;
        for x in x_start..x_end {
            let offset = row_base + x * 2;
            buf[offset] = bytes[0];
            buf[offset + 1] = bytes[1];
        }
    }
}

fn draw_line(buf: &mut [u8], mut x0: i32, mut y0: i32, x1: i32, y1: i32, color: u16) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;

    loop {
        set_pixel(buf, x0, y0, color);
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

fn draw_thick_line(buf: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32, color: u16, thickness: i32) {
    for t in -(thickness / 2)..=(thickness / 2) {
        let dx = (x1 - x0) as f32;
        let dy = (y1 - y0) as f32;
        let len = sqrtf(dx * dx + dy * dy);
        if len < 0.001 {
            return;
        }
        // Perpendicular offset
        let nx = (-dy / len * t as f32) as i32;
        let ny = (dx / len * t as f32) as i32;
        draw_line(buf, x0 + nx, y0 + ny, x1 + nx, y1 + ny, color);
    }
}

fn draw_circle_outline(buf: &mut [u8], cx: i32, cy: i32, r: i32, color: u16) {
    let mut x = 0i32;
    let mut y = r;
    let mut d = 1 - r;
    while x <= y {
        set_pixel(buf, cx + x, cy + y, color);
        set_pixel(buf, cx - x, cy + y, color);
        set_pixel(buf, cx + x, cy - y, color);
        set_pixel(buf, cx - x, cy - y, color);
        set_pixel(buf, cx + y, cy + x, color);
        set_pixel(buf, cx - y, cy + x, color);
        set_pixel(buf, cx + y, cy - x, color);
        set_pixel(buf, cx - y, cy - x, color);
        if d < 0 {
            d += 2 * x + 3;
        } else {
            d += 2 * (x - y) + 5;
            y -= 1;
        }
        x += 1;
    }
}

// ============================================================
// Horizon rendering
// ============================================================

fn draw_horizon(buf: &mut [u8], roll: f32, pitch: f32) {
    let cx = HORIZON_CX;
    let cy = HORIZON_CY;
    let r = HORIZON_R;
    let r_sq = (r * r) as i64;

    // Pitch offset in pixels (positive pitch = nose up = horizon moves down)
    // Scale: ±90° maps to ±R pixels
    let pitch_px = (pitch / (PI / 2.0) * r as f32) as i32;

    let cos_r = cosf(-roll);
    let sin_r = sinf(-roll);

    for dy in -r..=r {
        let yy = cy + dy;
        if yy < 0 || yy >= HEIGHT_I {
            continue;
        }
        // Horizontal extent within circle at this row
        let row_half = sqrtf((r_sq - (dy as i64 * dy as i64) as i64) as f32) as i32;
        let x_start = (cx - row_half).max(0);
        let x_end = (cx + row_half).min(WIDTH_I - 1);

        let row_base = yy as usize * WIDTH * 2;
        for xx in x_start..=x_end {
            let dx = xx - cx;
            // Rotate point by -roll to determine sky/ground
            let ry = (-dx as f32) * sin_r + (dy as f32) * cos_r;
            // Compare with pitch offset
            let color = if ry < pitch_px as f32 {
                COL_SKY
            } else {
                COL_GROUND
            };
            let offset = row_base + xx as usize * 2;
            let bytes = color.to_le_bytes();
            buf[offset] = bytes[0];
            buf[offset + 1] = bytes[1];
        }
    }

    // Draw horizon line (the boundary between sky and ground)
    {
        let line_half = r - 5;
        let lx0 = cx + ((-line_half as f32) * cos_r + pitch_px as f32 * sin_r) as i32;
        let ly0 = cy + ((-line_half as f32) * sin_r - pitch_px as f32 * cos_r) as i32;
        let lx1 = cx + ((line_half as f32) * cos_r + pitch_px as f32 * sin_r) as i32;
        let ly1 = cy + ((line_half as f32) * sin_r - pitch_px as f32 * cos_r) as i32;
        draw_thick_line(buf, lx0, ly0, lx1, ly1, COL_WHITE, 2);
    }

    // Draw pitch ladder lines (±10°, ±20°, ±30°)
    for &deg in &[10, 20, 30] {
        let pitch_offset = (deg as f32 / 90.0 * r as f32) as i32;
        let half_w = (r / 3 - deg * 1) as i32;
        if half_w < 10 {
            continue;
        }
        for &sign in &[-1i32, 1] {
            let off = pitch_px - sign * pitch_offset;
            let lx0 = cx + ((-half_w as f32) * cos_r + off as f32 * sin_r) as i32;
            let ly0 = cy + ((-half_w as f32) * sin_r - off as f32 * cos_r) as i32;
            let lx1 = cx + ((half_w as f32) * cos_r + off as f32 * sin_r) as i32;
            let ly1 = cy + ((half_w as f32) * sin_r - off as f32 * cos_r) as i32;
            // Check if center of line is within circle
            let mcx = (lx0 + lx1) / 2 - cx;
            let mcy = (ly0 + ly1) / 2 - cy;
            if (mcx as i64 * mcx as i64 + mcy as i64 * mcy as i64) < r_sq {
                draw_line(buf, lx0, ly0, lx1, ly1, COL_WHITE);
            }
        }
    }

    // Draw circle outline
    draw_circle_outline(buf, cx, cy, r, COL_WHITE);
    draw_circle_outline(buf, cx, cy, r + 1, COL_WHITE);

    // Center crosshair (fixed, yellow)
    let ch = 12;
    draw_thick_line(buf, cx - ch, cy, cx - 4, cy, COL_YELLOW, 2);
    draw_thick_line(buf, cx + 4, cy, cx + ch, cy, COL_YELLOW, 2);
    draw_thick_line(buf, cx, cy - ch, cx, cy - 4, COL_YELLOW, 2);
    draw_thick_line(buf, cx, cy + 4, cx, cy + ch, COL_YELLOW, 2);
    // Small center dot
    set_pixel(buf, cx, cy, COL_YELLOW);
    set_pixel(buf, cx + 1, cy, COL_YELLOW);
    set_pixel(buf, cx - 1, cy, COL_YELLOW);
    set_pixel(buf, cx, cy + 1, COL_YELLOW);
    set_pixel(buf, cx, cy - 1, COL_YELLOW);
}

// ============================================================
// Compass rendering
// ============================================================

fn draw_compass(buf: &mut [u8], yaw: f32) {
    let cx = COMPASS_CX;
    let cy = COMPASS_CY;
    let r = COMPASS_R;

    // Fill compass background circle
    let r_sq = (r * r) as i64;
    for dy in -r..=r {
        let yy = cy + dy;
        if yy < 0 || yy >= HEIGHT_I {
            continue;
        }
        let row_half = sqrtf((r_sq - (dy as i64 * dy as i64) as i64) as f32) as i32;
        let x_start = (cx - row_half).max(0);
        let x_end = (cx + row_half).min(WIDTH_I - 1);
        let row_base = yy as usize * WIDTH * 2;
        let bytes = COL_DARK_GRAY.to_le_bytes();
        for xx in x_start..=x_end {
            let offset = row_base + xx as usize * 2;
            buf[offset] = bytes[0];
            buf[offset + 1] = bytes[1];
        }
    }

    // Draw cardinal direction tick marks (N/E/S/W rotate with -yaw)
    let tick_inner = r - 12;
    let tick_outer = r - 2;
    let cardinals: [(f32, u16); 4] = [
        (0.0, COL_RED),         // N (top)
        (PI / 2.0, COL_WHITE),  // E
        (PI, COL_WHITE),        // S
        (-PI / 2.0, COL_WHITE), // W
    ];
    for &(dir_angle, color) in &cardinals {
        let angle = dir_angle - yaw;
        let cos_a = cosf(angle);
        let sin_a = sinf(angle);
        let ix = cx + (sin_a * tick_inner as f32) as i32;
        let iy = cy - (cos_a * tick_inner as f32) as i32;
        let ox = cx + (sin_a * tick_outer as f32) as i32;
        let oy = cy - (cos_a * tick_outer as f32) as i32;
        draw_thick_line(buf, ix, iy, ox, oy, color, 2);
    }

    // Draw minor tick marks every 30°
    for i in 0..12 {
        let angle = (i as f32) * PI / 6.0 - yaw;
        // Skip cardinals
        if i % 3 == 0 {
            continue;
        }
        let cos_a = cosf(angle);
        let sin_a = sinf(angle);
        let ix = cx + (sin_a * (r - 8) as f32) as i32;
        let iy = cy - (cos_a * (r - 8) as f32) as i32;
        let ox = cx + (sin_a * (r - 2) as f32) as i32;
        let oy = cy - (cos_a * (r - 2) as f32) as i32;
        draw_line(buf, ix, iy, ox, oy, COL_WHITE);
    }

    // Draw heading pointer (fixed at top, red triangle)
    draw_thick_line(buf, cx, cy - r + 2, cx - 5, cy - r + 10, COL_RED, 2);
    draw_thick_line(buf, cx, cy - r + 2, cx + 5, cy - r + 10, COL_RED, 2);

    // Circle outline
    draw_circle_outline(buf, cx, cy, r, COL_WHITE);

    // N marker position (rotates with heading)
    let n_angle = -yaw;
    let n_dist = r - 22;
    let nx = cx + (sinf(n_angle) * n_dist as f32) as i32;
    let ny = cy - (cosf(n_angle) * n_dist as f32) as i32;
    // Draw a small 'N' by drawing two lines
    let ns = 5; // half size
    draw_line(buf, nx - ns, ny + ns, nx - ns, ny - ns, COL_RED);
    draw_line(buf, nx - ns, ny - ns, nx + ns, ny + ns, COL_RED);
    draw_line(buf, nx + ns, ny + ns, nx + ns, ny - ns, COL_RED);
}

// ============================================================
// Text rendering helper (uses embedded-graphics on raw buffer)
// ============================================================

fn draw_text(buf: &mut [u8; FB_SIZE], text: &str, x: i32, y: i32, color: Rgb565) {
    let fb = unsafe {
        &mut *(buf as *mut [u8; FB_SIZE]
            as *mut Framebuffer<Rgb565, RawU16, LittleEndian, WIDTH, HEIGHT, FB_SIZE>)
    };
    let style = MonoTextStyle::new(&FONT_10X20, color);
    let _ = Text::with_alignment(text, Point::new(x, y), style, Alignment::Center).draw(fb);
}

// ============================================================
// Sensor helpers
// ============================================================

fn i16_from_le(buf: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes([buf[offset], buf[offset + 1]])
}

// ============================================================
// Main
// ============================================================

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    info!("Init IMU Attitude Display @ 240MHz...");

    // 240MHz clock
    let config = sifli_hal::Config::default().with_rcc(const {
        ConfigBuilder::new()
            .with_sys(Sysclk::Dll1)
            .with_dll1(Dll::new().with_stg(DllStage::Mul10))
            .checked()
    });
    let mut p = sifli_hal::init(config);

    // UART debug
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();
    let _ = writeln!(usart, "\r\n=== IMU Attitude Display ===");

    // Power enables
    let _pa26_pwr = gpio::Output::new(p.PA26, gpio::Level::High); // LCD power
    Timer::after_millis(10).await;
    // PA38: shared power, PA30: sensor power
    sifli_hal::pac::PMUC.peri_ldo().modify(|w| {
        w.set_en_vdd33_ldo3(true);
        w.set_vdd33_ldo3_pd(false);
    });
    {
        let en1 = gpio::Output::new(&mut p.PA38, gpio::Level::High);
        let en2 = gpio::Output::new(&mut p.PA30, gpio::Level::High);
        core::mem::forget(en1);
        core::mem::forget(en2);
    }
    Timer::after_millis(100).await;

    // LCDC init
    let lcdc_config = lcdc::Config {
        width: WIDTH as u16,
        height: HEIGHT as u16,
        interface_config: SpiConfig {
            line_mode: lcdc::SpiLineMode::FourLine4Data,
            write_frequency: lcdc::FrequencyConfig::Freq(mhz(120)),
            ..Default::default()
        },
        ..Default::default()
    };
    let lcdc = lcdc::Lcdc::new_qspi(
        p.LCDC1, Irqs, p.PA2, p.PA3, p.PA4, p.PA5, p.PA6, p.PA7, p.PA8, lcdc_config,
    );
    let disp_bus = QspiFlashBus::new(lcdc);
    let rst = gpio::Output::new(p.PA0, gpio::Level::Low);
    let mut bl = gpio::Output::new(p.PA1, gpio::Level::Low);
    let panel = Co5300::<MyCo5300, _, _>::new(LCDResetOption::new_pin(rst));

    let _ = writeln!(usart, "Initializing display...");
    let mut display = DisplayDriver::builder(disp_bus, panel)
        .with_color_format(ColorFormat::RGB565)
        .init(&mut Delay)
        .await
        .unwrap();
    display.set_brightness(200).await.unwrap();
    bl.set_high();
    let _ = writeln!(usart, "Display OK");

    // Framebuffer
    let buf: &mut [u8; FB_SIZE] = unsafe {
        let ptr = core::ptr::addr_of_mut!(FB_BUF) as *mut [u8; FB_SIZE];
        core::ptr::write_bytes(ptr as *mut u8, 0, FB_SIZE);
        &mut *ptr
    };

    // I2C init
    let mut i2c = I2c::new(p.I2C3, p.PA40, p.PA39, Irqs, i2c::Config::default());

    // Init LSM6DS3TR-C
    let has_imu = {
        let mut who = [0u8; 1];
        match i2c
            .write_read(LSM6_ADDR, &[LSM6_WHO_AM_I], &mut who)
            .await
        {
            Ok(_) => {
                let _ = writeln!(usart, "LSM6DS3TR-C WHO_AM_I: 0x{:02X}", who[0]);
                // CTRL3_C: BDU=1, IF_INC=1
                let _ = i2c.write(LSM6_ADDR, &[LSM6_CTRL3_C, 0x44]).await;
                // CTRL1_XL: 104Hz, ±4g
                let _ = i2c.write(LSM6_ADDR, &[LSM6_CTRL1_XL, 0x48]).await;
                // CTRL2_G: 104Hz, ±500dps
                let _ = i2c.write(LSM6_ADDR, &[LSM6_CTRL2_G, 0x44]).await;
                let _ = writeln!(usart, "LSM6DS3TR-C initialized");
                true
            }
            Err(e) => {
                let _ = writeln!(
                    usart,
                    "LSM6 error: {:?}",
                    defmt::Debug2Format(&e)
                );
                false
            }
        }
    };

    // Init MMC5603NJ
    let has_mag = {
        // SET operation for offset calibration
        match i2c.write(MMC_ADDR, &[MMC_CTRL0, 0x08]).await {
            Ok(_) => {
                let _ = writeln!(usart, "MMC5603NJ SET done");
                true
            }
            Err(e) => {
                let _ = writeln!(
                    usart,
                    "MMC5603 error: {:?}",
                    defmt::Debug2Format(&e)
                );
                false
            }
        }
    };

    Timer::after_millis(100).await;

    if !has_imu && !has_mag {
        let _ = writeln!(usart, "No sensors found!");
        // Show error on screen
        fill_rect(buf, 0, 0, WIDTH_I, HEIGHT_I, COL_BG);
        draw_text(buf, "No sensors!", WIDTH_I / 2, HEIGHT_I / 2, Rgb565::RED);
        display.write_frame(buf.as_slice()).await.unwrap();
        loop {
            Timer::after_secs(1).await;
        }
    }

    let _ = writeln!(usart, "Starting main loop...");

    // Madgwick filter: 104Hz sensor, but we process at ~30fps
    // beta: higher = faster convergence (trusts accel/mag more), lower = smoother
    let mut filter = MadgwickFilter::new(1.0 / 30.0, 0.5);
    let mut frame_count: u32 = 0;
    let mut fps_time = Instant::now();
    let mut fps_val: u32 = 0;

    // Format buffer for text rendering
    let mut text_buf = [0u8; 64];

    loop {
        let frame_start = Instant::now();

        // --- Read sensors ---
        let mut ax_f: f32 = 0.0;
        let mut ay_f: f32 = 0.0;
        let mut az_f: f32 = -1.0;
        let mut gx_f: f32 = 0.0;
        let mut gy_f: f32 = 0.0;
        let mut gz_f: f32 = 0.0;
        let mut mx_f: f32 = 0.0;
        let mut my_f: f32 = 0.0;
        let mut mz_f: f32 = 0.0;

        if has_imu {
            let mut status = [0u8; 1];
            if i2c
                .write_read(LSM6_ADDR, &[LSM6_STATUS], &mut status)
                .await
                .is_ok()
                && (status[0] & 0x03) != 0
            {
                let mut gyro_buf = [0u8; 6];
                let mut accel_buf = [0u8; 6];
                if i2c
                    .write_read(LSM6_ADDR, &[LSM6_OUT_GYRO], &mut gyro_buf)
                    .await
                    .is_ok()
                    && i2c
                        .write_read(LSM6_ADDR, &[LSM6_OUT_ACCEL], &mut accel_buf)
                        .await
                        .is_ok()
                {
                    // ±4g: 0.122 mg/LSB → g
                    // Sensor: X=top, Y=right, Z=out-of-screen (up)
                    // NED body: X=forward(top), Y=right, Z=down → negate Z
                    ax_f = i16_from_le(&accel_buf, 0) as f32 * 0.122 / 1000.0;
                    ay_f = i16_from_le(&accel_buf, 2) as f32 * 0.122 / 1000.0;
                    az_f = -(i16_from_le(&accel_buf, 4) as f32 * 0.122 / 1000.0);
                    // ±500dps: 17.50 mdps/LSB → rad/s
                    gx_f = i16_from_le(&gyro_buf, 0) as f32 * 17.50 / 1000.0 * PI / 180.0;
                    gy_f = i16_from_le(&gyro_buf, 2) as f32 * 17.50 / 1000.0 * PI / 180.0;
                    gz_f = -(i16_from_le(&gyro_buf, 4) as f32 * 17.50 / 1000.0 * PI / 180.0);
                }
            }
        }

        if has_mag {
            // Trigger single measurement
            if i2c.write(MMC_ADDR, &[MMC_CTRL0, 0x01]).await.is_ok() {
                Timer::after_millis(10).await;
                let mut status = [0u8; 1];
                if i2c
                    .write_read(MMC_ADDR, &[MMC_STATUS], &mut status)
                    .await
                    .is_ok()
                    && (status[0] & 0x40) != 0
                {
                    let mut mag_buf = [0u8; 6];
                    if i2c
                        .write_read(MMC_ADDR, &[MMC_XOUT0], &mut mag_buf)
                        .await
                        .is_ok()
                    {
                        let mx_raw =
                            ((mag_buf[0] as u16) << 8 | mag_buf[1] as u16) as i32 - 32768;
                        let my_raw =
                            ((mag_buf[2] as u16) << 8 | mag_buf[3] as u16) as i32 - 32768;
                        let mz_raw =
                            ((mag_buf[4] as u16) << 8 | mag_buf[5] as u16) as i32 - 32768;
                        // NED: negate Z axis
                        mx_f = mx_raw as f32;
                        my_f = my_raw as f32;
                        mz_f = -(mz_raw as f32);
                    }
                }
            }
        }

        // --- Update Madgwick filter ---
        filter.update(gx_f, gy_f, gz_f, ax_f, ay_f, az_f, mx_f, my_f, mz_f);
        let (roll, pitch, yaw) = filter.euler_angles();

        let roll_deg = roll * 180.0 / PI;
        let pitch_deg = pitch * 180.0 / PI;
        let yaw_deg = yaw * 180.0 / PI;
        let heading = if yaw_deg < 0.0 {
            yaw_deg + 360.0
        } else {
            yaw_deg
        };

        // --- Render ---
        // Clear screen
        fill_rect(buf, 0, 0, WIDTH_I, HEIGHT_I, COL_BG);

        // Artificial horizon
        draw_horizon(buf, roll, pitch);

        // Compass
        draw_compass(buf, yaw);

        // Text: attitude values
        let r_int = roll_deg as i32;
        let p_int = pitch_deg as i32;
        let h_int = heading as i32;

        // Roll line
        let len = fmt_i32(&mut text_buf, b"R:", r_int, b" P:", p_int, b"");
        let text = core::str::from_utf8(&text_buf[..len]).unwrap_or("?");
        draw_text(buf, text, WIDTH_I / 2, HEIGHT_I - 30, Rgb565::WHITE);

        // Heading + FPS line
        let len = fmt_i32(
            &mut text_buf,
            b"H:",
            h_int,
            b"  FPS:",
            fps_val as i32,
            b"",
        );
        let text = core::str::from_utf8(&text_buf[..len]).unwrap_or("?");
        draw_text(buf, text, WIDTH_I / 2, HEIGHT_I - 8, Rgb565::WHITE);

        // Title
        draw_text(buf, "Attitude", WIDTH_I / 2, 18, Rgb565::WHITE);

        // --- Send frame ---
        display.write_frame(buf.as_slice()).await.unwrap();

        // FPS counter
        frame_count += 1;
        let elapsed = Instant::now() - fps_time;
        if elapsed.as_millis() >= 1000 {
            fps_val = frame_count;
            frame_count = 0;
            fps_time = Instant::now();

            // Debug output
            let _ = writeln!(
                usart,
                "R:{} P:{} H:{} FPS:{}",
                r_int,
                p_int,
                h_int,
                fps_val
            );
        }

        // Target ~30fps (minus processing time)
        let elapsed_ms = (Instant::now() - frame_start).as_millis();
        if elapsed_ms < 33 {
            Timer::after_millis(33 - elapsed_ms).await;
        }
    }
}

// ============================================================
// Minimal integer formatting (no alloc, no core::fmt bloat)
// ============================================================

fn fmt_i32(out: &mut [u8], prefix1: &[u8], val1: i32, prefix2: &[u8], val2: i32, suffix: &[u8]) -> usize {
    let mut pos = 0;

    // prefix1
    for &b in prefix1 {
        if pos < out.len() {
            out[pos] = b;
            pos += 1;
        }
    }
    pos = write_i32(out, pos, val1);

    // prefix2
    for &b in prefix2 {
        if pos < out.len() {
            out[pos] = b;
            pos += 1;
        }
    }
    pos = write_i32(out, pos, val2);

    // suffix
    for &b in suffix {
        if pos < out.len() {
            out[pos] = b;
            pos += 1;
        }
    }
    pos
}

fn write_i32(out: &mut [u8], mut pos: usize, val: i32) -> usize {
    if val < 0 {
        if pos < out.len() {
            out[pos] = b'-';
            pos += 1;
        }
        pos = write_u32(out, pos, (-(val as i64)) as u32);
    } else {
        pos = write_u32(out, pos, val as u32);
    }
    pos
}

fn write_u32(out: &mut [u8], mut pos: usize, val: u32) -> usize {
    if val == 0 {
        if pos < out.len() {
            out[pos] = b'0';
            pos += 1;
        }
        return pos;
    }
    let mut digits = [0u8; 10];
    let mut n = val;
    let mut count = 0;
    while n > 0 {
        digits[count] = (n % 10) as u8 + b'0';
        n /= 10;
        count += 1;
    }
    for i in (0..count).rev() {
        if pos < out.len() {
            out[pos] = digits[i];
            pos += 1;
        }
    }
    pos
}
