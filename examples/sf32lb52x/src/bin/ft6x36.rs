//! FT6x36 touch controller driver (FT6146/FT6236/FT6206 compatible)
//!
//! Lightweight driver for sifli-hal I2c. Modeled after
//! https://github.com/embedded-drivers/ft6236

use sifli_hal::i2c::{self, I2c};

pub const DEFAULT_ADDR: u8 = 0x38;

pub mod regs {
    pub const GEST_ID: u8 = 0x01;
    pub const TD_STATUS: u8 = 0x02;
    pub const THRESHHOLD: u8 = 0x80;
    pub const PERIOD_ACTIVE: u8 = 0x88;
    pub const CHIPID: u8 = 0xA3;
    pub const G_MODE: u8 = 0xA4;
    pub const FIRMID: u8 = 0xA6;
    pub const VENDID: u8 = 0xA8;
    pub const LIB_VER_H: u8 = 0xA1;
    pub const LIB_VER_L: u8 = 0xA2;
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
#[repr(u8)]
pub enum Gesture {
    MoveUp = 0x10,
    MoveRight = 0x14,
    MoveDown = 0x18,
    MoveLeft = 0x1C,
    ZoomIn = 0x48,
    ZoomOut = 0x49,
}

impl Gesture {
    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0x10 => Some(Self::MoveUp),
            0x14 => Some(Self::MoveRight),
            0x18 => Some(Self::MoveDown),
            0x1C => Some(Self::MoveLeft),
            0x48 => Some(Self::ZoomIn),
            0x49 => Some(Self::ZoomOut),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
#[repr(u8)]
pub enum EventType {
    PressDown = 0b00,
    LiftUp = 0b01,
    Contact = 0b10,
}

impl EventType {
    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0b00 => Some(Self::PressDown),
            0b01 => Some(Self::LiftUp),
            0b10 => Some(Self::Contact),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct TouchPoint {
    pub x: u16,
    pub y: u16,
    pub event: EventType,
    pub touch_id: u8,
    pub weight: u8,
    pub area: u8,
}

#[derive(Copy, Clone, Debug)]
pub struct Config {
    pub threshold: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self { threshold: 0x40 }
    }
}

pub struct Ft6x36<'d, T: i2c::Instance, M: sifli_hal::mode::Mode> {
    i2c: &'d mut I2c<'d, T, M>,
    addr: u8,
}

impl<'d, T: i2c::Instance, M: sifli_hal::mode::Mode> Ft6x36<'d, T, M> {
    pub fn new(i2c: &'d mut I2c<'d, T, M>, addr: u8) -> Self {
        Self { i2c, addr }
    }

    pub fn init(&mut self, config: Config) -> Result<(), i2c::Error> {
        self.write_reg(regs::THRESHHOLD, config.threshold)
    }

    pub fn chip_id(&mut self) -> Result<u8, i2c::Error> {
        self.read_reg(regs::CHIPID)
    }

    pub fn vendor_id(&mut self) -> Result<u8, i2c::Error> {
        self.read_reg(regs::VENDID)
    }

    pub fn firmware_id(&mut self) -> Result<u8, i2c::Error> {
        self.read_reg(regs::FIRMID)
    }

    pub fn lib_version(&mut self) -> Result<u16, i2c::Error> {
        let h = self.read_reg(regs::LIB_VER_H)? as u16;
        let l = self.read_reg(regs::LIB_VER_L)? as u16;
        Ok((h << 8) | l)
    }

    pub fn num_touches(&mut self) -> Result<u8, i2c::Error> {
        let n = self.read_reg(regs::TD_STATUS)? & 0x0F;
        Ok(if n <= 2 { n } else { 0 })
    }

    pub fn get_point(&mut self, nth: u8) -> Result<Option<TouchPoint>, i2c::Error> {
        if self.num_touches()? <= nth {
            return Ok(None);
        }

        let mut buf = [0u8; 6];
        self.i2c
            .blocking_write_read(self.addr, &[0x03 + 6 * nth], &mut buf)?;

        let event = match EventType::from_u8(buf[0] >> 6) {
            Some(e) => e,
            None => return Ok(None),
        };

        let x = (((buf[0] as u16) & 0x0F) << 8) | (buf[1] as u16);
        let touch_id = buf[2] >> 4;
        if touch_id == 0x0F {
            return Ok(None);
        }
        let y = (((buf[2] as u16) & 0x0F) << 8) | (buf[3] as u16);
        let weight = buf[4];
        let area = buf[5] & 0x0F;

        Ok(Some(TouchPoint {
            x,
            y,
            event,
            touch_id,
            weight,
            area,
        }))
    }

    pub fn get_point0(&mut self) -> Result<Option<TouchPoint>, i2c::Error> {
        self.get_point(0)
    }

    pub fn get_point1(&mut self) -> Result<Option<TouchPoint>, i2c::Error> {
        self.get_point(1)
    }

    pub fn gesture(&mut self) -> Result<Option<Gesture>, i2c::Error> {
        let v = self.read_reg(regs::GEST_ID)?;
        Ok(Gesture::from_u8(v))
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, i2c::Error> {
        let mut buf = [0u8];
        self.i2c.blocking_write_read(self.addr, &[reg], &mut buf)?;
        Ok(buf[0])
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), i2c::Error> {
        self.i2c.blocking_write(self.addr, &[reg, val])
    }
}
