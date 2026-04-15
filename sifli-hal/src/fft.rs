//! FFT Hardware Accelerator driver
//!
//! Supports complex/real FFT and IFFT with 16 to 512 points.
//! Data is read from and written to memory buffers via internal DMA.
//!
//! Input/output buffers must be 4-byte aligned. The driver handles
//! D-Cache maintenance (clean before start, invalidate after completion).

use core::future::poll_fn;
use core::marker::PhantomData;
use core::sync::atomic::{compiler_fence, Ordering};
use core::task::Poll;

use embassy_hal_internal::Peripheral;
use embassy_sync::waitqueue::AtomicWaker;

use crate::interrupt::typelevel::Binding;
use crate::interrupt::InterruptExt;
use crate::mode::{Async, Blocking, Mode};
use crate::pac::FFT1;
use crate::{interrupt, peripherals, rcc};

static WAKER: AtomicWaker = AtomicWaker::new();

/// FFT error types.
#[derive(Debug, Eq, PartialEq, Copy, Clone)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error {
    /// FFT operation timed out.
    Timeout,
    /// Input buffer alignment error (must be 4-byte aligned).
    AlignmentError,
    /// Invalid FFT length.
    InvalidLength,
}

/// FFT point count.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[repr(u8)]
pub enum FftLength {
    /// 16 points
    N16 = 0,
    /// 32 points
    N32 = 1,
    /// 64 points
    N64 = 2,
    /// 128 points
    N128 = 3,
    /// 256 points
    N256 = 4,
    /// 512 points (max on SF32LB52x)
    N512 = 5,
}

impl FftLength {
    /// Returns the number of points.
    pub const fn points(self) -> usize {
        match self {
            Self::N16 => 16,
            Self::N32 => 32,
            Self::N64 => 64,
            Self::N128 => 128,
            Self::N256 => 256,
            Self::N512 => 512,
        }
    }
}

/// Data bitwidth selection.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[repr(u8)]
pub enum Bitwidth {
    /// 8-bit per component
    Bits8 = 0,
    /// 16-bit per component (Q1.15 format)
    Bits16 = 1,
    /// 32-bit per component
    Bits32 = 2,
}

impl Bitwidth {
    /// Bytes per component (real or imaginary part).
    pub const fn bytes_per_component(self) -> usize {
        match self {
            Self::Bits8 => 1,
            Self::Bits16 => 2,
            Self::Bits32 => 4,
        }
    }
}

/// FFT operation mode.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum FftMode {
    /// Forward FFT (time domain -> frequency domain)
    Forward,
    /// Inverse FFT (frequency domain -> time domain)
    Inverse,
}

/// FFT input data type.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum InputType {
    /// Complex input: interleaved [Re0, Im0, Re1, Im1, ...]
    Complex,
    /// Real input: [x0, x1, x2, ...] (N real values)
    Real,
}

/// FFT configuration.
#[derive(Debug, Copy, Clone)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct FftConfig {
    /// Number of FFT points.
    pub length: FftLength,
    /// Input data bitwidth.
    pub input_bitwidth: Bitwidth,
    /// Output data bitwidth.
    pub output_bitwidth: Bitwidth,
    /// Forward or inverse FFT.
    pub mode: FftMode,
    /// Complex or real input data.
    pub input_type: InputType,
}

impl Default for FftConfig {
    fn default() -> Self {
        Self {
            length: FftLength::N256,
            input_bitwidth: Bitwidth::Bits16,
            output_bitwidth: Bitwidth::Bits16,
            mode: FftMode::Forward,
            input_type: InputType::Complex,
        }
    }
}

impl FftConfig {
    /// Calculate the required input buffer size in bytes.
    pub const fn input_size_bytes(&self) -> usize {
        let n = self.length.points();
        let bpc = self.input_bitwidth.bytes_per_component();
        match self.input_type {
            // Complex: N * 2 components (re + im)
            InputType::Complex => n * 2 * bpc,
            // Real: N components
            InputType::Real => n * bpc,
        }
    }

    /// Calculate the required output buffer size in bytes.
    pub const fn output_size_bytes(&self) -> usize {
        let n = self.length.points();
        let bpc = self.output_bitwidth.bytes_per_component();
        // Output is always complex: N * 2 components
        // (for real FFT, hardware still outputs N complex values)
        n * 2 * bpc
    }
}

/// FFT hardware accelerator driver.
pub struct Fft<'d, M: Mode> {
    _phantom: PhantomData<(&'d peripherals::FFT1, M)>,
}

impl<'d, M: Mode> Fft<'d, M> {
    fn new_inner(_peri: impl Peripheral<P = peripherals::FFT1> + 'd) -> Self {
        rcc::enable_and_reset::<peripherals::FFT1>();
        Self {
            _phantom: PhantomData,
        }
    }

    /// Run FFT with the given configuration, reading from `input` and writing to `output`.
    ///
    /// Both buffers must be 4-byte aligned.
    fn run_inner(config: &FftConfig, input: &[u8], output: &mut [u8]) -> Result<(), Error> {
        // Validate alignment
        if input.as_ptr() as usize % 4 != 0 || output.as_ptr() as usize % 4 != 0 {
            return Err(Error::AlignmentError);
        }

        let input_size = config.input_size_bytes();
        let output_size = config.output_size_bytes();

        // Validate buffer sizes
        if input.len() < input_size || output.len() < output_size {
            return Err(Error::InvalidLength);
        }

        // D-Cache clean input, invalidate output
        unsafe {
            let mut scb = cortex_m::Peripherals::steal().SCB;
            scb.clean_dcache_by_address(input.as_ptr() as usize, input_size);
            scb.invalidate_dcache_by_address(output.as_ptr() as usize, output_size);
        }

        // Configure CR register
        FFT1.cr().write(|w| {
            w.set_fft_dct_mode(false); // FFT mode
            w.set_ifft_mode(config.mode == FftMode::Inverse);
            w.set_rfft_mode(config.input_type == InputType::Real);
            w.set_fft_length(config.length as u8);
            w.set_input_bw_sel(config.input_bitwidth as u8);
            w.set_output_bw_sel(config.output_bitwidth as u8);
        });

        // Set source and destination addresses
        FFT1.sar().write(|w| w.set_input_addr(input.as_ptr() as u32));
        FFT1.dar().write(|w| w.set_output_addr(output.as_mut_ptr() as u32));

        Ok(())
    }
}

impl<'d, M: Mode> Drop for Fft<'d, M> {
    fn drop(&mut self) {
        rcc::disable::<peripherals::FFT1>();
    }
}

impl<'d> Fft<'d, Blocking> {
    /// Create a new FFT driver in blocking mode.
    pub fn new_blocking(peri: impl Peripheral<P = peripherals::FFT1> + 'd) -> Self {
        Self::new_inner(peri)
    }

    /// Run an FFT operation (blocking).
    ///
    /// Both `input` and `output` must be 4-byte aligned.
    pub fn run(
        &mut self,
        config: &FftConfig,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), Error> {
        Self::run_inner(config, input, output)?;

        // Mask interrupt and start
        FFT1.irq().write(|w| w.set_imr(true));
        FFT1.cr().modify(|w| w.set_start(true));

        // Poll for completion
        let mut timeout = 1_000_000u32;
        while !FFT1.irq().read().irsr() {
            timeout -= 1;
            if timeout == 0 {
                return Err(Error::Timeout);
            }
        }

        // Clear interrupt
        FFT1.irq().write(|w| w.set_icr(true));

        // D-Cache invalidate output
        let output_size = config.output_size_bytes();
        unsafe {
            let mut scb = cortex_m::Peripherals::steal().SCB;
            scb.invalidate_dcache_by_address(output.as_ptr() as usize, output_size);
        }

        Ok(())
    }
}

/// FFT interrupt handler.
pub struct InterruptHandler;

impl interrupt::typelevel::Handler<interrupt::typelevel::FFT1> for InterruptHandler {
    unsafe fn on_interrupt() {
        let irq = FFT1.irq().read();
        if irq.irsr() {
            // Mask interrupt to prevent repeated triggering
            FFT1.irq().write(|w| w.set_imr(true));
            WAKER.wake();
        }
    }
}

impl<'d> Fft<'d, Async> {
    /// Create a new FFT driver in asynchronous mode.
    pub fn new(
        peri: impl Peripheral<P = peripherals::FFT1> + 'd,
        _irq: impl Binding<interrupt::typelevel::FFT1, InterruptHandler>,
    ) -> Self {
        let s = Self::new_inner(peri);

        let irq = interrupt::FFT1;
        irq.unpend();
        unsafe { irq.enable() };

        s
    }

    /// Run an FFT operation (async, interrupt-driven).
    ///
    /// Both `input` and `output` must be 4-byte aligned.
    pub async fn run(
        &mut self,
        config: &FftConfig,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), Error> {
        Self::run_inner(config, input, output)?;

        // Unmask interrupt (IMR=0 means enabled) and start
        FFT1.irq().write(|w| w.set_imr(false));
        FFT1.cr().modify(|w| w.set_start(true));

        // Wait for completion via interrupt
        poll_fn(|cx| {
            WAKER.register(cx.waker());
            compiler_fence(Ordering::SeqCst);

            if FFT1.irq().read().irsr() {
                Poll::Ready(())
            } else {
                // Re-enable interrupt
                FFT1.irq().write(|w| w.set_imr(false));
                Poll::Pending
            }
        })
        .await;

        // Clear interrupt
        FFT1.irq().write(|w| w.set_icr(true));

        // D-Cache invalidate output
        let output_size = config.output_size_bytes();
        unsafe {
            let mut scb = cortex_m::Peripherals::steal().SCB;
            scb.invalidate_dcache_by_address(output.as_ptr() as usize, output_size);
        }

        Ok(())
    }
}
