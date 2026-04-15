//! Serial Peripheral Interface (SPI) driver
//!
//! SiFli SPI controller implementation supporting Master mode
//! with blocking operations.

use core::marker::PhantomData;
use core::ptr;

pub use embedded_hal_02::spi::{Mode, Phase, Polarity, MODE_0, MODE_1, MODE_2, MODE_3};

use crate::gpio::{AfType, AnyPin, Pin as GpioPin, Pull, SealedPin};
use crate::mode::{Blocking, Mode as PeriMode};
use crate::rcc::{self, RccEnableReset, RccGetFreq};
use crate::time::Hertz;
use crate::{into_ref, Peripheral, PeripheralRef};

mod sealed {
    pub trait Sealed {}
}
use sealed::Sealed;

/// SPI error
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error {
    /// RX FIFO overrun
    Overrun,
    /// TX FIFO underrun
    Underrun,
    /// Framing error
    Framing,
    /// Timeout
    Timeout,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Overrun => write!(f, "RX FIFO overrun"),
            Self::Underrun => write!(f, "TX FIFO underrun"),
            Self::Framing => write!(f, "Framing error"),
            Self::Timeout => write!(f, "Timeout"),
        }
    }
}

/// SPI bit order
#[derive(Debug, Copy, Clone, Eq, PartialEq, Default)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BitOrder {
    /// LSB first
    LsbFirst,
    /// MSB first (default for SPI)
    #[default]
    MsbFirst,
}

/// SPI configuration
#[derive(Clone)]
#[non_exhaustive]
pub struct Config {
    /// SPI mode (clock polarity and phase)
    pub mode: Mode,
    /// Bit order
    pub bit_order: BitOrder,
    /// Clock frequency
    pub frequency: Hertz,
    /// MISO pin pull configuration
    pub miso_pull: Pull,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: MODE_0,
            bit_order: BitOrder::MsbFirst,
            frequency: Hertz(1_000_000),
            miso_pull: Pull::None,
        }
    }
}

/// SPI driver
pub struct Spi<'d, T: Instance, M: PeriMode> {
    _peri: PeripheralRef<'d, T>,
    #[allow(dead_code)]
    sck: Option<PeripheralRef<'d, AnyPin>>,
    #[allow(dead_code)]
    mosi: Option<PeripheralRef<'d, AnyPin>>,
    #[allow(dead_code)]
    miso: Option<PeripheralRef<'d, AnyPin>>,
    _mode: PhantomData<M>,
    current_word_size: u8,
}

impl<'d, T: Instance> Spi<'d, T, Blocking> {
    /// Create a new blocking SPI driver (full-duplex mode)
    pub fn new_blocking(
        peri: impl Peripheral<P = T> + 'd,
        sck: impl Peripheral<P = impl SckPin<T>> + 'd,
        mosi: impl Peripheral<P = impl MosiPin<T>> + 'd,
        miso: impl Peripheral<P = impl MisoPin<T>> + 'd,
        config: Config,
    ) -> Self {
        into_ref!(peri, sck, mosi, miso);

        // Get fsel values from pin traits
        let sck_fsel = sck.fsel();
        let mosi_fsel = mosi.fsel();
        let miso_fsel = miso.fsel();

        // Convert to AnyPin
        let sck = sck.map_into();
        let mosi = mosi.map_into();
        let miso = miso.map_into();

        Self::new_inner(
            peri,
            Some(sck),
            Some(mosi),
            Some(miso),
            Some(sck_fsel),
            Some(mosi_fsel),
            Some(miso_fsel),
            config,
        )
    }

    /// Create a new blocking SPI driver (TX-only mode, no MISO)
    pub fn new_blocking_txonly(
        peri: impl Peripheral<P = T> + 'd,
        sck: impl Peripheral<P = impl SckPin<T>> + 'd,
        mosi: impl Peripheral<P = impl MosiPin<T>> + 'd,
        config: Config,
    ) -> Self {
        into_ref!(peri, sck, mosi);

        let sck_fsel = sck.fsel();
        let mosi_fsel = mosi.fsel();

        let sck = sck.map_into();
        let mosi = mosi.map_into();

        Self::new_inner(
            peri,
            Some(sck),
            Some(mosi),
            None,
            Some(sck_fsel),
            Some(mosi_fsel),
            None,
            config,
        )
    }

    /// Create a new blocking SPI driver (RX-only mode, no MOSI)
    pub fn new_blocking_rxonly(
        peri: impl Peripheral<P = T> + 'd,
        sck: impl Peripheral<P = impl SckPin<T>> + 'd,
        miso: impl Peripheral<P = impl MisoPin<T>> + 'd,
        config: Config,
    ) -> Self {
        into_ref!(peri, sck, miso);

        let sck_fsel = sck.fsel();
        let miso_fsel = miso.fsel();

        let sck = sck.map_into();
        let miso = miso.map_into();

        Self::new_inner(
            peri,
            Some(sck),
            None,
            Some(miso),
            Some(sck_fsel),
            None,
            Some(miso_fsel),
            config,
        )
    }
}

impl<'d, T: Instance, M: PeriMode> Spi<'d, T, M> {
    fn new_inner(
        peri: PeripheralRef<'d, T>,
        sck: Option<PeripheralRef<'d, AnyPin>>,
        mosi: Option<PeripheralRef<'d, AnyPin>>,
        miso: Option<PeripheralRef<'d, AnyPin>>,
        sck_fsel: Option<u8>,
        mosi_fsel: Option<u8>,
        miso_fsel: Option<u8>,
        config: Config,
    ) -> Self {
        // Enable and reset SPI peripheral
        rcc::enable_and_reset::<T>();

        // Configure GPIO pins
        if let (Some(sck), Some(fsel)) = (&sck, sck_fsel) {
            sck.set_function(fsel, AfType::new(Pull::None));
        }
        if let (Some(mosi), Some(fsel)) = (&mosi, mosi_fsel) {
            mosi.set_function(fsel, AfType::new(Pull::None));
        }
        if let (Some(miso), Some(fsel)) = (&miso, miso_fsel) {
            miso.set_function(fsel, AfType::new(config.miso_pull));
        }

        let regs = T::regs();

        // Disable SPI first
        regs.top_ctrl().modify(|w| w.set_sse(false));

        // Enable clock
        regs.clk_ctrl().modify(|w| w.set_clk_en(true));

        // Calculate and set baud rate
        let pclk = T::frequency().expect("SPI clock not configured");
        let br = compute_baud_rate(pclk, config.frequency);

        if br == 1 {
            // Use direct clock (no division)
            regs.clk_ctrl().modify(|w| w.set_clk_sel(true));
        } else {
            regs.clk_ctrl().modify(|w| {
                w.set_clk_sel(false);
                w.set_clk_div(br.saturating_sub(1) as u8);
            });
        }

        // Configure TOP_CTRL
        regs.top_ctrl().write(|w| {
            // Master mode: sclkdir=0, sfrmdir=0
            w.set_sclkdir(false);
            w.set_sfrmdir(false);
            // SPI frame format (Motorola SPI)
            w.set_frf(0);
            // Data size: 8 bits (value = bits - 1)
            w.set_dss(7);
            // Clock polarity
            w.set_spo(config.mode.polarity == Polarity::IdleHigh);
            // Clock phase
            w.set_sph(config.mode.phase == Phase::CaptureOnSecondTransition);
            // Enable three-state on DO when not transmitting (for half-duplex)
            w.set_tte(true);
        });

        // Disable all interrupts (polling mode)
        regs.inte().write(|w| {
            w.set_rim(true); // Mask RX overrun interrupt
            w.set_tim(true); // Mask TX underrun interrupt
        });

        // Clear any pending status
        regs.status().write(|w| {
            w.set_ror(true); // Clear RX overrun
            w.set_tur(true); // Clear TX underrun
        });

        // Issue: Need to toggle SSE to make SPO setting valid (from C SDK)
        regs.top_ctrl().modify(|w| w.set_sse(true));
        regs.top_ctrl().modify(|w| w.set_sse(false));

        Self {
            _peri: peri,
            sck,
            mosi,
            miso,
            _mode: PhantomData,
            current_word_size: 8,
        }
    }

    /// Set word size (data bits per transfer)
    fn set_word_size(&mut self, word_size: u8) {
        if self.current_word_size == word_size {
            return;
        }

        let regs = T::regs();

        // Disable SPI
        regs.top_ctrl().modify(|w| w.set_sse(false));

        // Set data size (DSS = bits - 1)
        regs.top_ctrl().modify(|w| w.set_dss(word_size - 1));

        self.current_word_size = word_size;
    }

    /// Flush RX FIFO
    fn flush_rx_fifo(&self) {
        let regs = T::regs();
        while regs.status().read().rne() {
            let _ = regs.data().read();
        }
    }

    /// Check for errors
    fn check_errors(&self) -> Result<(), Error> {
        let status = T::regs().status().read();
        if status.ror() {
            // Clear flag
            T::regs().status().write(|w| w.set_ror(true));
            return Err(Error::Overrun);
        }
        if status.tur() {
            // Clear flag
            T::regs().status().write(|w| w.set_tur(true));
            return Err(Error::Underrun);
        }
        Ok(())
    }

    /// Wait for TX FIFO not full
    fn wait_tx_ready(&self) -> Result<(), Error> {
        let regs = T::regs();
        // Busy wait for TX FIFO not full
        while !regs.status().read().tnf() {
            self.check_errors()?;
        }
        Ok(())
    }

    /// Wait for RX FIFO not empty
    fn wait_rx_ready(&self) -> Result<(), Error> {
        let regs = T::regs();
        // Busy wait for RX FIFO not empty
        while !regs.status().read().rne() {
            self.check_errors()?;
        }
        Ok(())
    }

    /// Wait for SPI not busy
    fn wait_not_busy(&self) {
        let regs = T::regs();
        while regs.status().read().bsy() {}
    }

    /// Transfer a single word (full-duplex)
    fn transfer_word<W: Word>(&mut self, tx_word: W) -> Result<W, Error> {
        let regs = T::regs();

        self.wait_tx_ready()?;

        // Write TX data
        unsafe {
            ptr::write_volatile(regs.data().as_ptr() as *mut W, tx_word);
        }

        self.wait_rx_ready()?;

        // Read RX data
        let rx_word = unsafe { ptr::read_volatile(regs.data().as_ptr() as *const W) };

        Ok(rx_word)
    }
}

impl<'d, T: Instance> Spi<'d, T, Blocking> {
    /// Blocking write
    pub fn blocking_write<W: Word>(&mut self, words: &[W]) -> Result<(), Error> {
        if words.is_empty() {
            return Ok(());
        }

        self.set_word_size(W::BITS);
        let regs = T::regs();

        // Enable SPI
        regs.top_ctrl().modify(|w| w.set_sse(true));

        self.flush_rx_fifo();

        for word in words {
            self.transfer_word(*word)?;
        }

        // Wait for transfer complete
        self.wait_not_busy();

        // Disable SPI
        regs.top_ctrl().modify(|w| w.set_sse(false));

        Ok(())
    }

    /// Blocking read
    pub fn blocking_read<W: Word>(&mut self, words: &mut [W]) -> Result<(), Error> {
        if words.is_empty() {
            return Ok(());
        }

        self.set_word_size(W::BITS);
        let regs = T::regs();

        // Enable SPI
        regs.top_ctrl().modify(|w| w.set_sse(true));

        self.flush_rx_fifo();

        for word in words.iter_mut() {
            *word = self.transfer_word(W::default())?;
        }

        // Wait for transfer complete
        self.wait_not_busy();

        // Disable SPI
        regs.top_ctrl().modify(|w| w.set_sse(false));

        Ok(())
    }

    /// Blocking bidirectional transfer
    ///
    /// Transfers both buffers simultaneously. The transfer runs for
    /// `max(read.len(), write.len())` words. If `read` is shorter,
    /// extra received bytes are discarded. If `write` is shorter,
    /// zero bytes are transmitted.
    pub fn blocking_transfer<W: Word>(
        &mut self,
        read: &mut [W],
        write: &[W],
    ) -> Result<(), Error> {
        let len = read.len().max(write.len());
        if len == 0 {
            return Ok(());
        }

        self.set_word_size(W::BITS);
        let regs = T::regs();

        // Enable SPI
        regs.top_ctrl().modify(|w| w.set_sse(true));

        self.flush_rx_fifo();

        for i in 0..len {
            let tx_word = write.get(i).copied().unwrap_or_default();
            let rx_word = self.transfer_word(tx_word)?;
            if let Some(r) = read.get_mut(i) {
                *r = rx_word;
            }
        }

        // Wait for transfer complete
        self.wait_not_busy();

        // Disable SPI
        regs.top_ctrl().modify(|w| w.set_sse(false));

        Ok(())
    }

    /// Blocking in-place bidirectional transfer
    ///
    /// Writes the contents of `words` on MOSI, and puts the received
    /// data on MISO in `words`, at the same time.
    pub fn blocking_transfer_in_place<W: Word>(&mut self, words: &mut [W]) -> Result<(), Error> {
        if words.is_empty() {
            return Ok(());
        }

        self.set_word_size(W::BITS);
        let regs = T::regs();

        // Enable SPI
        regs.top_ctrl().modify(|w| w.set_sse(true));

        self.flush_rx_fifo();

        for word in words.iter_mut() {
            *word = self.transfer_word(*word)?;
        }

        // Wait for transfer complete
        self.wait_not_busy();

        // Disable SPI
        regs.top_ctrl().modify(|w| w.set_sse(false));

        Ok(())
    }
}

/// Compute baud rate divisor
///
/// SiFli SPI clock formula:
/// - When CLK_SEL=0: spi_clk = source_clk / (2 * (CLK_DIV + 1))
/// - When CLK_SEL=1: spi_clk = source_clk (no division)
fn compute_baud_rate(source_clk: Hertz, target_freq: Hertz) -> u32 {
    if target_freq.0 >= source_clk.0 {
        return 1; // No division needed
    }

    // div = source_clk / (2 * target_freq)
    // CLK_DIV = div - 1
    let div = (source_clk.0 + target_freq.0) / (2 * target_freq.0);
    div.max(1).min(128) // CLK_DIV is 7 bits (0-127), so max div is 128
}

// ==================== Traits ====================

/// Sealed trait for SPI words
pub(crate) trait SealedWord: Copy + Default + 'static {
    const BITS: u8;
}

/// Trait for SPI word types
#[allow(private_bounds)]
pub trait Word: SealedWord {}

impl SealedWord for u8 {
    const BITS: u8 = 8;
}
impl Word for u8 {}

impl SealedWord for u16 {
    const BITS: u8 = 16;
}
impl Word for u16 {}

// Instance trait
pub(crate) trait SealedInstance {
    fn regs() -> crate::pac::spi::Spi;
}

/// SPI instance trait
#[allow(private_bounds)]
pub trait Instance: SealedInstance + RccEnableReset + RccGetFreq + 'static {}

// Pin traits
pub(crate) trait SealedSckPin<T: Instance>: Sealed {
    fn fsel(&self) -> u8;
}

pub(crate) trait SealedMosiPin<T: Instance>: Sealed {
    fn fsel(&self) -> u8;
}

pub(crate) trait SealedMisoPin<T: Instance>: Sealed {
    fn fsel(&self) -> u8;
}

pub(crate) trait SealedCsPin<T: Instance>: Sealed {
    #[allow(dead_code)]
    fn fsel(&self) -> u8;
}

/// SPI SCK pin trait
#[allow(private_bounds)]
pub trait SckPin<T: Instance>: GpioPin + SealedSckPin<T> {}

/// SPI MOSI pin trait  
#[allow(private_bounds)]
pub trait MosiPin<T: Instance>: GpioPin + SealedMosiPin<T> {}

/// SPI MISO pin trait
#[allow(private_bounds)]
pub trait MisoPin<T: Instance>: GpioPin + SealedMisoPin<T> {}

/// SPI CS pin trait (optional, for hardware CS)
#[allow(private_bounds)]
pub trait CsPin<T: Instance>: GpioPin + SealedCsPin<T> {}

// ==================== Instance Implementations ====================

impl SealedInstance for crate::peripherals::SPI1 {
    fn regs() -> crate::pac::spi::Spi {
        crate::pac::SPI1
    }
}
impl Instance for crate::peripherals::SPI1 {}

impl SealedInstance for crate::peripherals::SPI2 {
    fn regs() -> crate::pac::spi::Spi {
        crate::pac::SPI2
    }
}
impl Instance for crate::peripherals::SPI2 {}

// ==================== Pin Implementations ====================
// SPI1: PA28(CLK), PA24(DIO/MOSI), PA25(DI/MISO), PA29(CS) - FSEL=2
// SPI2: PA39(CLK), PA37(DIO/MOSI), PA38(DI/MISO), PA40(CS) - FSEL=2

// SPI1 pins
impl Sealed for crate::peripherals::PA28 {}
impl SealedSckPin<crate::peripherals::SPI1> for crate::peripherals::PA28 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl SckPin<crate::peripherals::SPI1> for crate::peripherals::PA28 {}

impl Sealed for crate::peripherals::PA24 {}
impl SealedMosiPin<crate::peripherals::SPI1> for crate::peripherals::PA24 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl MosiPin<crate::peripherals::SPI1> for crate::peripherals::PA24 {}

impl Sealed for crate::peripherals::PA25 {}
impl SealedMisoPin<crate::peripherals::SPI1> for crate::peripherals::PA25 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl MisoPin<crate::peripherals::SPI1> for crate::peripherals::PA25 {}

impl Sealed for crate::peripherals::PA29 {}
impl SealedCsPin<crate::peripherals::SPI1> for crate::peripherals::PA29 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl CsPin<crate::peripherals::SPI1> for crate::peripherals::PA29 {}

// SPI2 pins
impl Sealed for crate::peripherals::PA39 {}
impl SealedSckPin<crate::peripherals::SPI2> for crate::peripherals::PA39 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl SckPin<crate::peripherals::SPI2> for crate::peripherals::PA39 {}

impl Sealed for crate::peripherals::PA37 {}
impl SealedMosiPin<crate::peripherals::SPI2> for crate::peripherals::PA37 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl MosiPin<crate::peripherals::SPI2> for crate::peripherals::PA37 {}

impl Sealed for crate::peripherals::PA38 {}
impl SealedMisoPin<crate::peripherals::SPI2> for crate::peripherals::PA38 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl MisoPin<crate::peripherals::SPI2> for crate::peripherals::PA38 {}

impl Sealed for crate::peripherals::PA40 {}
impl SealedCsPin<crate::peripherals::SPI2> for crate::peripherals::PA40 {
    fn fsel(&self) -> u8 {
        2
    }
}
impl CsPin<crate::peripherals::SPI2> for crate::peripherals::PA40 {}

// ==================== embedded-hal Implementations ====================

// embedded-hal 0.2
impl<'d, T: Instance> embedded_hal_02::blocking::spi::Write<u8> for Spi<'d, T, Blocking> {
    type Error = Error;

    fn write(&mut self, words: &[u8]) -> Result<(), Self::Error> {
        self.blocking_write(words)
    }
}

impl<'d, T: Instance> embedded_hal_02::blocking::spi::Transfer<u8> for Spi<'d, T, Blocking> {
    type Error = Error;

    fn transfer<'w>(&mut self, words: &'w mut [u8]) -> Result<&'w [u8], Self::Error> {
        self.blocking_transfer_in_place(words)?;
        Ok(words)
    }
}

impl<'d, T: Instance> embedded_hal_02::blocking::spi::Write<u16> for Spi<'d, T, Blocking> {
    type Error = Error;

    fn write(&mut self, words: &[u16]) -> Result<(), Self::Error> {
        self.blocking_write(words)
    }
}

impl<'d, T: Instance> embedded_hal_02::blocking::spi::Transfer<u16> for Spi<'d, T, Blocking> {
    type Error = Error;

    fn transfer<'w>(&mut self, words: &'w mut [u16]) -> Result<&'w [u16], Self::Error> {
        self.blocking_transfer_in_place(words)?;
        Ok(words)
    }
}

// embedded-hal 1.0
impl<'d, T: Instance, M: PeriMode> embedded_hal_1::spi::ErrorType for Spi<'d, T, M> {
    type Error = Error;
}

impl embedded_hal_1::spi::Error for Error {
    fn kind(&self) -> embedded_hal_1::spi::ErrorKind {
        match self {
            Error::Overrun => embedded_hal_1::spi::ErrorKind::Overrun,
            Error::Underrun => embedded_hal_1::spi::ErrorKind::Other,
            Error::Framing => embedded_hal_1::spi::ErrorKind::FrameFormat,
            Error::Timeout => embedded_hal_1::spi::ErrorKind::Other,
        }
    }
}

impl<'d, T: Instance, W: Word> embedded_hal_1::spi::SpiBus<W> for Spi<'d, T, Blocking> {
    fn read(&mut self, words: &mut [W]) -> Result<(), Self::Error> {
        self.blocking_read(words)
    }

    fn write(&mut self, words: &[W]) -> Result<(), Self::Error> {
        self.blocking_write(words)
    }

    fn transfer(&mut self, read: &mut [W], write: &[W]) -> Result<(), Self::Error> {
        self.blocking_transfer(read, write)
    }

    fn transfer_in_place(&mut self, words: &mut [W]) -> Result<(), Self::Error> {
        self.blocking_transfer_in_place(words)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

