# SiFli SPI 驱动实现计划

## 目录

- [1. Embassy-STM32 SPI 设计分析](#1-embassy-stm32-spi-设计分析)
- [2. C SDK SPI 实现关键特性](#2-c-sdk-spi-实现关键特性)
- [3. SiFli-RS SPI 实现规划](#3-sifli-rs-spi-实现规划)
- [4. 实现步骤](#4-实现步骤)
- [5. SiFli 特定注意事项](#5-sifli-特定注意事项)
- [6. 测试计划](#6-测试计划)

---

## 1. Embassy-STM32 SPI 设计分析

### 1.1 核心架构

#### 类型系统设计

```rust
pub struct Spi<'d, M: PeriMode, CM: CommunicationMode> {
    info: &'static Info,              // 寄存器和 RCC 信息
    kernel_clock: Hertz,              // 时钟频率
    sck: Option<PeripheralRef<'d, AnyPin>>,
    mosi: Option<PeripheralRef<'d, AnyPin>>,
    miso: Option<PeripheralRef<'d, AnyPin>>,
    nss: Option<PeripheralRef<'d, AnyPin>>,
    tx_dma: Option<ChannelAndRequest<'d>>,
    rx_dma: Option<ChannelAndRequest<'d>>,
    _phantom: PhantomData<(M, CM)>,
    current_word_size: word_impl::Config,
    gpio_speed: Speed,
}
```

**类型参数**：
- `M: PeriMode` - 操作模式（`Blocking` 或 `Async`）
- `CM: CommunicationMode` - 通信角色（`Master` 或 `Slave`）

#### Trait 系统

```rust
// 使用宏生成的核心 traits
peri_trait!();              // 生成 Instance trait
pin_trait!(SckPin, ...);    // 生成各 Pin traits
dma_trait!(RxDma, ...);     // 生成 DMA traits

// 宏展开后的核心结构：
pub trait Instance: SealedInstance + RccPeripheral {
    fn info() -> &'static Info;
    fn state() -> &'static State;
}
```

### 1.2 关键功能实现

#### Blocking 模式

```rust
pub fn blocking_write<W: Word>(&mut self, words: &[W]) -> Result<(), Error> {
    // 1. 设置字长
    self.set_word_size(W::CONFIG);
    self.info.regs.cr1().modify(|w| w.set_spe(true));
    
    // 2. 清空 RX FIFO
    flush_rx_fifo(self.info.regs);
    
    // 3. 逐字传输
    for word in words.iter() {
        transfer_word(self.info.regs, *word)?;
    }
    
    // 4. 等待完成
    while self.info.regs.sr().read().bsy() {}
    Ok(())
}

fn transfer_word<W: Word>(regs: Regs, tx_word: W) -> Result<W, Error> {
    spin_until_tx_ready(regs, true)?;      // 等待 TXE
    ptr::write_volatile(regs.tx_ptr(), tx_word);
    spin_until_rx_ready(regs)?;            // 等待 RXNE
    let rx_word = ptr::read_volatile(regs.rx_ptr());
    Ok(rx_word)
}
```

#### Async 模式（DMA）

```rust
pub async fn write<W: Word>(&mut self, data: &[W]) -> Result<(), Error> {
    self.set_word_size(W::CONFIG);
    let tx_dst = self.info.regs.tx_ptr();
    
    // 启动 DMA 传输
    let tx_f = unsafe { 
        self.tx_dma.as_mut().unwrap()
            .write(data, tx_dst, Default::default()) 
    };
    
    // 使能 SPI 和 DMA
    set_txdmaen(self.info.regs, true);
    self.info.regs.cr1().modify(|w| w.set_spe(true));
    
    // 等待 DMA 完成
    tx_f.await;
    finish_dma(self.info.regs);
    Ok(())
}
```

#### Word Size 支持

```rust
pub trait Word: word::Word + SealedWord + Default {}

impl SealedWord for u8 {
    const CONFIG: word_impl::Config = vals::Dff::BITS8;
}
impl Word for u8 {}

impl SealedWord for u16 {
    const CONFIG: word_impl::Config = vals::Dff::BITS16;
}
impl Word for u16 {}
```

### 1.3 embedded-hal Trait 实现

```rust
// embedded-hal 1.0
impl<W: Word, M: PeriMode, CM: CommunicationMode> 
    embedded_hal_1::spi::SpiBus<W> for Spi<'d, M, CM> {
    fn read(&mut self, words: &mut [W]) -> Result<(), Self::Error>;
    fn write(&mut self, words: &[W]) -> Result<(), Self::Error>;
    fn transfer(&mut self, read: &mut [W], write: &[W]) -> Result<(), Self::Error>;
    fn transfer_in_place(&mut self, words: &mut [W]) -> Result<(), Self::Error>;
    fn flush(&mut self) -> Result<(), Self::Error>;
}

// embedded-hal-async
impl<W: Word, CM: CommunicationMode> 
    embedded_hal_async::spi::SpiBus<W> for Spi<'d, Async, CM> {
    async fn write(&mut self, words: &[W]) -> Result<(), Self::Error>;
    async fn read(&mut self, words: &mut [W]) -> Result<(), Self::Error>;
    // ...
}
```

---

## 2. C SDK SPI 实现关键特性

### 2.1 寄存器结构

SiFli SPI 外设寄存器（`sf32lb52x/spi.h`）：

- **TOP_CTRL**: 顶层控制（模式、数据位宽、时钟极性/相位、帧格式）
- **FIFO_CTRL**: FIFO 控制（TX/RX 阈值、DMA 请求使能、字节序）
- **INTE**: 中断使能
- **TO**: 超时配置
- **DATA**: 数据寄存器
- **STATUS**: 状态寄存器（BUSY, FIFO 状态、错误标志）
- **CLK_CTRL**: 时钟分频控制
- **TRIWIRE_CTRL**: 三线模式控制
- **RWOT_CTRL/CCM/CVWRN**: Receive Without Transmit 模式

### 2.2 配置参数

```c
typedef struct {
    uint32_t Mode;                 // Master/Slave
    uint32_t Direction;            // 2-lines (全双工) / 2-lines-rxonly / 1-line (半双工)
    uint32_t DataSize;             // 4-16 bits 可配置
    uint32_t CLKPolarity;          // Low/High (CPOL)
    uint32_t CLKPhase;             // 1Edge/2Edge (CPHA)
    uint32_t BaudRatePrescaler;    // 时钟分频系数 (1-127)
    uint32_t FrameFormat;          // SPI/SSP/NM (三种帧格式)
    uint32_t SFRMPol;              // 同步信号极性
} SPI_InitTypeDef;
```

### 2.3 特殊功能

1. **FIFO 管理**：
   - TX/RX FIFO 深度约 16
   - Slave 模式需要特殊的 FIFO 阈值配置（防止 underrun）
   - DMA 请求通过 FIFO_CTRL.TSRE/RSRE 控制

2. **RWOT 模式**：
   - Receive Without Transmit（主机只接收）
   - 需要配置 cycle counter
   - 用于读取外部 ADC 等场景

3. **三线模式**：
   - 半双工 3-wire SPI
   - 通过 TRIWIRE_CTRL 控制

4. **CS 控制**：
   - 硬件 CS（自动）
   - 软件 CS（HOLD_FRAME_LOW 位）

### 2.4 错误处理

支持的错误类型：
- **OVR**: 接收溢出（RX FIFO 满时继续接收）
- **UDR**: 发送欠载（TX FIFO 空时继续发送）
- **BCE**: 比特计数错误
- **TINT**: 超时错误
- **PINT**: Peripheral trailing byte 错误

---

## 3. SiFli-RS SPI 实现规划

### 3.1 文件结构

```
sifli-hal/src/spi/
├── mod.rs          # 主驱动实现
└── _version.rs     # (可选) 针对不同芯片版本的特定实现
```

### 3.2 基本结构定义

```rust
// sifli-hal/src/spi/mod.rs

use crate::pac::spi::{Spi as Regs, regs, vals};
use crate::gpio::{AnyPin, Pin as GpioPin};
use crate::dma::{ChannelAndRequest, word};
use crate::mode::{Blocking, Async, Mode as PeriMode};
use crate::rcc::SealedRccPeripheral;
use crate::time::Hertz;
use embassy_hal_internal::{into_ref, Peripheral, PeripheralRef};
use core::marker::PhantomData;

/// SPI 错误类型
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error {
    /// 接收溢出
    Overrun,
    /// 发送欠载
    Underrun,
    /// 帧错误（比特计数错误）
    Framing,
    /// 模式错误
    ModeFault,
    /// 超时错误
    Timeout,
}

/// SPI 位序
#[derive(Copy, Clone)]
pub enum BitOrder {
    /// LSB first
    LsbFirst,
    /// MSB first (默认)
    MsbFirst,
}

/// SPI 配置
#[non_exhaustive]
#[derive(Clone)]
pub struct Config {
    /// SPI 模式 (CPOL/CPHA)
    pub mode: Mode,
    /// 位序
    pub bit_order: BitOrder,
    /// 时钟频率
    pub frequency: Hertz,
    /// MISO 引脚上拉配置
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

/// SPI 驱动结构
pub struct Spi<'d, M: PeriMode> {
    info: &'static Info,
    kernel_clock: Hertz,
    sck: Option<PeripheralRef<'d, AnyPin>>,
    mosi: Option<PeripheralRef<'d, AnyPin>>,
    miso: Option<PeripheralRef<'d, AnyPin>>,
    tx_dma: Option<ChannelAndRequest<'d>>,
    rx_dma: Option<ChannelAndRequest<'d>>,
    current_word_size: word_impl::Config,
    _phantom: PhantomData<M>,
}

struct Info {
    regs: Regs,
    rcc: RccInfo,
}
```

### 3.3 Word Trait 定义

```rust
pub(crate) trait SealedWord {
    const CONFIG: word_impl::Config;
}

/// SPI 支持的字长类型
#[allow(private_bounds)]
pub trait Word: word::Word + SealedWord + Default {}

// SiFli SPI 支持 4-16 bits
mod word_impl {
    use super::*;
    
    pub type Config = u8; // DSS 字段值（实际位数-1）
    
    // 实现常用字长
    impl SealedWord for u8 {
        const CONFIG: Config = 7; // 8-1
    }
    impl Word for u8 {}
    
    impl SealedWord for u16 {
        const CONFIG: Config = 15; // 16-1
    }
    impl Word for u16 {}
    
    // 可选：支持更多字长
    // impl SealedWord for word::U4 { const CONFIG: Config = 3; }
    // impl Word for word::U4 {}
    // ... 4-16 bits
}
```

---

## 4. 实现步骤

### 阶段 1: 基础 Blocking 模式（最小可行实现）

#### Step 1.1: 创建文件和基础结构

```rust
// sifli-hal/src/spi/mod.rs

// 1. 定义 Error, Config, BitOrder
// 2. 定义 Spi<'d, M> 结构
// 3. 定义 Info 结构
```

#### Step 1.2: 实现 Instance Trait

```rust
trait SealedInstance {
    fn info() -> &'static Info;
}

/// SPI 外设实例 trait
#[allow(private_bounds)]
pub trait Instance: SealedInstance + RccPeripheral + 'static {
    /// 获取寄存器块
    fn regs() -> Regs {
        Self::info().regs
    }
}

// 为每个 SPI 实例实现
impl SealedInstance for peripherals::SPI1 {
    fn info() -> &'static Info {
        static INFO: Info = Info {
            regs: crate::pac::SPI1,
            rcc: <peripherals::SPI1 as RccPeripheral>::RCC_INFO,
        };
        &INFO
    }
}
impl Instance for peripherals::SPI1 {}

impl SealedInstance for peripherals::SPI2 {
    fn info() -> &'static Info {
        static INFO: Info = Info {
            regs: crate::pac::SPI2,
            rcc: <peripherals::SPI2 as RccPeripheral>::RCC_INFO,
        };
        &INFO
    }
}
impl Instance for peripherals::SPI2 {}
```

#### Step 1.3: 实现 Pin Traits

```rust
/// SPI SCK 引脚 trait
pub trait SckPin<T: Instance>: GpioPin {
    /// 获取 AF 编号
    fn af_num(&self) -> u8;
}

/// SPI MOSI 引脚 trait
pub trait MosiPin<T: Instance>: GpioPin {
    fn af_num(&self) -> u8;
}

/// SPI MISO 引脚 trait
pub trait MisoPin<T: Instance>: GpioPin {
    fn af_num(&self) -> u8;
}

// 通过宏或手动为每个引脚实现（参考 pinmux_signals.yaml）
// 例如：
impl SckPin<peripherals::SPI1> for peripherals::PA05 {
    fn af_num(&self) -> u8 { /* SPI1_CLK */ }
}
```

#### Step 1.4: 实现 Blocking 构造函数

```rust
impl<'d> Spi<'d, Blocking> {
    /// 创建新的 blocking SPI 驱动（全双工）
    pub fn new_blocking<T: Instance>(
        peri: impl Peripheral<P = T> + 'd,
        sck: impl Peripheral<P = impl SckPin<T>> + 'd,
        mosi: impl Peripheral<P = impl MosiPin<T>> + 'd,
        miso: impl Peripheral<P = impl MisoPin<T>> + 'd,
        config: Config,
    ) -> Self {
        into_ref!(peri, sck, mosi, miso);
        
        // 1. 使能时钟
        T::enable_and_reset();
        
        // 2. 配置引脚
        sck.set_as_af(sck.af_num(), AFType::OutputPushPull);
        mosi.set_as_af(mosi.af_num(), AFType::OutputPushPull);
        miso.set_as_af(miso.af_num(), AFType::Input);
        
        // 3. 配置 SPI
        let regs = T::regs();
        
        // 禁用 SPI
        regs.top_ctrl().modify(|w| w.set_sse(false));
        
        // 配置时钟分频
        let kernel_clock = T::frequency();
        let br = compute_baud_rate(kernel_clock, config.frequency);
        regs.clk_ctrl().modify(|w| {
            w.set_clk_div(br);
        });
        
        // 配置 TOP_CTRL
        regs.top_ctrl().write(|w| {
            w.set_dss(7); // 默认 8-bit
            w.set_spo(config.mode.polarity == Polarity::IdleHigh);
            w.set_sph(config.mode.phase == Phase::CaptureOnSecondTransition);
            w.set_frf(0); // SPI 模式
            // Master 模式：sclkdir=0, sfrmdir=0
        });
        
        // 使能 SPI
        regs.top_ctrl().modify(|w| w.set_sse(true));
        
        Self {
            info: T::info(),
            kernel_clock,
            sck: Some(sck.map_into()),
            mosi: Some(mosi.map_into()),
            miso: Some(miso.map_into()),
            tx_dma: None,
            rx_dma: None,
            current_word_size: <u8 as SealedWord>::CONFIG,
            _phantom: PhantomData,
        }
    }
    
    /// 创建 TX-only 驱动
    pub fn new_blocking_txonly<T: Instance>(
        peri: impl Peripheral<P = T> + 'd,
        sck: impl Peripheral<P = impl SckPin<T>> + 'd,
        mosi: impl Peripheral<P = impl MosiPin<T>> + 'd,
        config: Config,
    ) -> Self {
        // 类似，但不配置 MISO
        ...
    }
}
```

#### Step 1.5: 实现核心传输函数

```rust
impl<'d, M: PeriMode> Spi<'d, M> {
    /// 设置字长
    fn set_word_size(&mut self, word_size: word_impl::Config) {
        if self.current_word_size == word_size {
            return;
        }
        
        let regs = self.info.regs;
        regs.top_ctrl().modify(|w| {
            w.set_sse(false);
        });
        regs.top_ctrl().modify(|w| {
            w.set_dss(word_size);
        });
        regs.top_ctrl().modify(|w| {
            w.set_sse(true);
        });
        
        self.current_word_size = word_size;
    }
    
    /// 清空 RX FIFO
    fn flush_rx_fifo(&mut self) {
        let regs = self.info.regs;
        while regs.status().read().rne() {
            let _ = regs.data().read();
        }
    }
    
    /// 等待 TX FIFO 非满
    fn spin_until_tx_ready(&self) -> Result<(), Error> {
        loop {
            let sr = self.info.regs.status().read();
            
            // 检查错误标志
            if sr.tur() {
                return Err(Error::Underrun);
            }
            if sr.ror() {
                return Err(Error::Overrun);
            }
            
            if sr.tnf() {
                return Ok(());
            }
        }
    }
    
    /// 等待 RX FIFO 非空
    fn spin_until_rx_ready(&self) -> Result<(), Error> {
        loop {
            let sr = self.info.regs.status().read();
            
            // 检查错误
            if sr.ror() {
                return Err(Error::Overrun);
            }
            
            if sr.rne() {
                return Ok(());
            }
        }
    }
    
    /// 传输单个字
    fn transfer_word<W: Word>(&mut self, tx_word: W) -> Result<W, Error> {
        self.spin_until_tx_ready()?;
        
        // 写入 TX FIFO
        unsafe {
            core::ptr::write_volatile(
                self.info.regs.data().as_ptr() as *mut W,
                tx_word
            );
        }
        
        self.spin_until_rx_ready()?;
        
        // 读取 RX FIFO
        let rx_word = unsafe {
            core::ptr::read_volatile(
                self.info.regs.data().as_ptr() as *const W
            )
        };
        
        Ok(rx_word)
    }
}

impl<'d> Spi<'d, Blocking> {
    /// Blocking 写入
    pub fn blocking_write<W: Word>(&mut self, words: &[W]) -> Result<(), Error> {
        if words.is_empty() {
            return Ok(());
        }
        
        self.set_word_size(W::CONFIG);
        self.flush_rx_fifo();
        
        for word in words {
            self.transfer_word(*word)?;
        }
        
        // 等待传输完成
        while self.info.regs.status().read().bsy() {}
        
        Ok(())
    }
    
    /// Blocking 读取
    pub fn blocking_read<W: Word>(&mut self, words: &mut [W]) -> Result<(), Error> {
        if words.is_empty() {
            return Ok(());
        }
        
        self.set_word_size(W::CONFIG);
        self.flush_rx_fifo();
        
        for word in words.iter_mut() {
            *word = self.transfer_word(W::default())?;
        }
        
        Ok(())
    }
    
    /// Blocking 双向传输
    pub fn blocking_transfer<W: Word>(
        &mut self,
        read: &mut [W],
        write: &[W]
    ) -> Result<(), Error> {
        self.set_word_size(W::CONFIG);
        self.flush_rx_fifo();
        
        let len = read.len().max(write.len());
        for i in 0..len {
            let wb = write.get(i).copied().unwrap_or_default();
            let rb = self.transfer_word(wb)?;
            if let Some(r) = read.get_mut(i) {
                *r = rb;
            }
        }
        
        Ok(())
    }
    
    /// Blocking 原地双向传输
    pub fn blocking_transfer_in_place<W: Word>(
        &mut self,
        words: &mut [W]
    ) -> Result<(), Error> {
        self.set_word_size(W::CONFIG);
        self.flush_rx_fifo();
        
        for word in words.iter_mut() {
            *word = self.transfer_word(*word)?;
        }
        
        Ok(())
    }
}
```

#### Step 1.6: 实现 embedded-hal Traits

```rust
// embedded-hal 1.0
impl<'d, M: PeriMode> embedded_hal_1::spi::ErrorType for Spi<'d, M> {
    type Error = Error;
}

impl<'d, W: Word> embedded_hal_1::spi::SpiBus<W> for Spi<'d, Blocking> {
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

impl embedded_hal_1::spi::Error for Error {
    fn kind(&self) -> embedded_hal_1::spi::ErrorKind {
        match *self {
            Self::Framing => embedded_hal_1::spi::ErrorKind::FrameFormat,
            Self::ModeFault => embedded_hal_1::spi::ErrorKind::ModeFault,
            Self::Overrun => embedded_hal_1::spi::ErrorKind::Overrun,
            Self::Underrun => embedded_hal_1::spi::ErrorKind::Other,
            Self::Timeout => embedded_hal_1::spi::ErrorKind::Other,
        }
    }
}
```

#### Step 1.7: 辅助函数

```rust
/// 计算波特率分频系数
fn compute_baud_rate(kernel_clock: Hertz, target_freq: Hertz) -> u8 {
    // SiFli SPI: spi_clk = source_clk / (2 * (CLK_DIV + 1))
    // 如果 CLK_SEL=1，则 spi_clk = source_clk（不分频）
    
    let div = (kernel_clock.0 + target_freq.0) / (2 * target_freq.0);
    let div = div.saturating_sub(1).min(127) as u8;
    div
}
```

---

### 阶段 2: DMA Async 模式

#### Step 2.1: 实现 DMA Traits

```rust
/// SPI TX DMA 请求 trait
pub trait TxDma<T: Instance>: crate::dma::Channel {}

/// SPI RX DMA 请求 trait
pub trait RxDma<T: Instance>: crate::dma::Channel {}

// 通过 build.rs 或宏为每个 DMA 通道实现
// 示例：
impl TxDma<peripherals::SPI1> for peripherals::DMA1_CH1 {}
impl RxDma<peripherals::SPI1> for peripherals::DMA1_CH2 {}
```

#### Step 2.2: 实现 Async 构造函数

```rust
impl<'d> Spi<'d, Async> {
    /// 创建新的 async SPI 驱动
    pub fn new<T: Instance>(
        peri: impl Peripheral<P = T> + 'd,
        sck: impl Peripheral<P = impl SckPin<T>> + 'd,
        mosi: impl Peripheral<P = impl MosiPin<T>> + 'd,
        miso: impl Peripheral<P = impl MisoPin<T>> + 'd,
        tx_dma: impl Peripheral<P = impl TxDma<T>> + 'd,
        rx_dma: impl Peripheral<P = impl RxDma<T>> + 'd,
        config: Config,
    ) -> Self {
        into_ref!(peri, sck, mosi, miso, tx_dma, rx_dma);
        
        // 类似 blocking 构造，但保存 DMA 通道
        // ...
        
        Self {
            info: T::info(),
            // ...
            tx_dma: Some(new_dma!(tx_dma)),
            rx_dma: Some(new_dma!(rx_dma)),
            // ...
        }
    }
}
```

#### Step 2.3: 实现 Async 传输方法

```rust
impl<'d> Spi<'d, Async> {
    /// Async 写入
    pub async fn write<W: Word>(&mut self, data: &[W]) -> Result<(), Error> {
        if data.is_empty() {
            return Ok(());
        }
        
        let regs = self.info.regs;
        
        // 设置字长
        self.set_word_size(W::CONFIG);
        
        // 使能 TX DMA 请求
        regs.fifo_ctrl().modify(|w| w.set_tsre(true));
        
        // 启动 DMA 传输
        let tx_dst = regs.data().as_ptr() as u32;
        self.tx_dma.as_mut().unwrap()
            .write(data, tx_dst, Default::default())
            .await;
        
        // 等待 SPI 完成
        while regs.status().read().bsy() {}
        
        // 禁用 DMA 请求
        regs.fifo_ctrl().modify(|w| w.set_tsre(false));
        
        Ok(())
    }
    
    /// Async 读取
    pub async fn read<W: Word>(&mut self, data: &mut [W]) -> Result<(), Error> {
        if data.is_empty() {
            return Ok(());
        }
        
        let regs = self.info.regs;
        self.set_word_size(W::CONFIG);
        
        // 使能 RX DMA 请求
        regs.fifo_ctrl().modify(|w| w.set_rsre(true));
        
        // 启动 RX DMA
        let rx_src = regs.data().as_ptr() as u32;
        let rx_fut = self.rx_dma.as_mut().unwrap()
            .read(rx_src, data, Default::default());
        
        // 启动 TX DMA (发送 dummy 数据以产生时钟)
        // 注意：这需要一个 dummy buffer
        let tx_dst = regs.data().as_ptr() as u32;
        let dummy = vec![W::default(); data.len()];
        let tx_fut = self.tx_dma.as_mut().unwrap()
            .write(&dummy, tx_dst, Default::default());
        
        // 等待两个 DMA 完成
        join(tx_fut, rx_fut).await;
        
        // 禁用 DMA 请求
        regs.fifo_ctrl().modify(|w| {
            w.set_tsre(false);
            w.set_rsre(false);
        });
        
        Ok(())
    }
    
    /// Async 双向传输
    pub async fn transfer<W: Word>(
        &mut self,
        read: &mut [W],
        write: &[W]
    ) -> Result<(), Error> {
        let regs = self.info.regs;
        self.set_word_size(W::CONFIG);
        
        // 使能 TX/RX DMA 请求
        regs.fifo_ctrl().modify(|w| {
            w.set_tsre(true);
            w.set_rsre(true);
        });
        
        // 启动 DMA
        let tx_dst = regs.data().as_ptr() as u32;
        let rx_src = regs.data().as_ptr() as u32;
        
        let tx_fut = self.tx_dma.as_mut().unwrap()
            .write(write, tx_dst, Default::default());
        let rx_fut = self.rx_dma.as_mut().unwrap()
            .read(rx_src, read, Default::default());
        
        // 等待完成
        join(tx_fut, rx_fut).await;
        
        // 禁用 DMA
        regs.fifo_ctrl().modify(|w| {
            w.set_tsre(false);
            w.set_rsre(false);
        });
        
        Ok(())
    }
    
    /// Async 原地传输
    pub async fn transfer_in_place<W: Word>(
        &mut self,
        words: &mut [W]
    ) -> Result<(), Error> {
        // 需要临时 buffer 保存原始数据
        // 或者分块处理
        // 简化实现：使用 blocking 方式
        Spi::<Blocking>::blocking_transfer_in_place(self, words)
    }
}
```

#### Step 2.4: 实现 embedded-hal-async Traits

```rust
impl<'d, W: Word> embedded_hal_async::spi::SpiBus<W> for Spi<'d, Async> {
    async fn read(&mut self, words: &mut [W]) -> Result<(), Self::Error> {
        self.read(words).await
    }
    
    async fn write(&mut self, words: &[W]) -> Result<(), Self::Error> {
        self.write(words).await
    }
    
    async fn transfer(&mut self, read: &mut [W], write: &[W]) -> Result<(), Self::Error> {
        self.transfer(read, write).await
    }
    
    async fn transfer_in_place(&mut self, words: &mut [W]) -> Result<(), Self::Error> {
        self.transfer_in_place(words).await
    }
    
    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}
```

---

### 阶段 3: 高级特性（可选）

#### 3.1 支持更多字长

```rust
// 在 word_impl 中添加
impl SealedWord for word::U4 { const CONFIG: Config = 3; }  // 4-1
impl Word for word::U4 {}

impl SealedWord for word::U5 { const CONFIG: Config = 4; }
impl Word for word::U5 {}
// ... 一直到 U16
```

#### 3.2 Slave 模式支持

```rust
pub mod mode {
    pub struct Master;
    pub struct Slave;
    
    pub trait CommunicationMode: sealed::Sealed {
        const IS_MASTER: bool;
    }
    
    impl CommunicationMode for Master {
        const IS_MASTER: bool = true;
    }
    
    impl CommunicationMode for Slave {
        const IS_MASTER: bool = false;
    }
}

pub struct Spi<'d, M: PeriMode, CM: CommunicationMode> {
    // 添加 CM 类型参数
    // ...
}

impl<'d> Spi<'d, Blocking, Slave> {
    pub fn new_blocking_slave<T: Instance>(
        // ...
        cs: impl Peripheral<P = impl CsPin<T>> + 'd,
        // ...
    ) -> Self {
        // 配置为 slave 模式
        regs.top_ctrl().modify(|w| {
            w.set_sclkdir(true);
            w.set_sfrmdir(true);
        });
        
        // Slave 模式的特殊 FIFO 配置
        regs.fifo_ctrl().modify(|w| {
            w.set_tft(5); // TX FIFO 阈值
        });
        
        // ...
    }
}
```

#### 3.3 三线半双工模式

```rust
pub enum Direction {
    /// 全双工（4线）
    FullDuplex,
    /// 半双工（3线）
    HalfDuplex,
}

impl Config {
    pub fn set_direction(&mut self, dir: Direction) {
        self.direction = dir;
    }
}

// 在初始化时配置
if config.direction == Direction::HalfDuplex {
    regs.triwire_ctrl().modify(|w| {
        w.set_spi_tri_wire_en(true);
    });
    regs.top_ctrl().modify(|w| {
        w.set_tte(true); // Trailing transmit enable
    });
}
```

#### 3.4 可配置的 CS 控制

```rust
pub enum CsMode {
    /// 硬件自动控制 CS
    Hardware,
    /// 软件手动控制 CS
    Software,
}

impl<'d, M: PeriMode> Spi<'d, M> {
    /// 拉低 CS（仅软件模式）
    pub fn assert_cs(&mut self) {
        self.info.regs.top_ctrl().modify(|w| {
            w.set_hold_frame_low(true);
        });
    }
    
    /// 拉高 CS（仅软件模式）
    pub fn deassert_cs(&mut self) {
        self.info.regs.top_ctrl().modify(|w| {
            w.set_hold_frame_low(false);
        });
    }
}
```

---

## 5. SiFli 特定注意事项

### 5.1 时钟配置

SiFli SPI 时钟计算公式：
```
spi_clk = source_clk / (2 * (CLK_DIV + 1))  // 当 CLK_SEL=0
spi_clk = source_clk                        // 当 CLK_SEL=1（不分频）
```

**注意事项**：
- `CLK_DIV` 范围：0-127
- 当目标频率等于源时钟时，设置 `CLK_SEL=1`
- 需要考虑最小/最大频率限制

### 5.2 FIFO 管理

**TX FIFO**：
- 深度约 16
- Slave 模式建议设置 `TFT=5`（阈值 6）防止 underrun
- Master 模式可以使用默认值

**RX FIFO**：
- 深度约 16
- 需要及时读取防止 overrun
- DMA 模式下由硬件自动管理

### 5.3 DMA 配置

从 C SDK 看，DMA 传输时：
1. 设置 FIFO_CTRL.TSRE/RSRE 使能 DMA 请求
2. 配置 DMA 传输（数据宽度需匹配 SPI 字长）
3. 启动 SPI
4. 等待 DMA 完成
5. 等待 SPI BUSY 标志清除
6. 禁用 DMA 请求

### 5.4 错误处理

**必须检查的错误**：
- `STATUS.ROR`：RX 溢出
- `STATUS.TUR`：TX 欠载
- `STATUS.BCE`：比特计数错误

**清除错误的方法**：
```rust
// 清除 OVR
regs.status().write(|w| w.set_ror(true));

// 清除 UDR
regs.status().write(|w| w.set_tur(true));
```

### 5.5 已知硬件问题

从 C SDK 注释发现：
1. **Issue 1401**：需要在传输前切换 SPE 使 SPO 生效
   ```rust
   regs.top_ctrl().modify(|w| w.set_sse(true));
   regs.top_ctrl().modify(|w| w.set_sse(false));
   ```

2. **Slave 模式 FIFO**：不能为 0，否则可能 underrun；但也不能太大（>6），否则 DMA 会提前完成

### 5.6 Pin Mux 配置

需要参考 `pinmux_signals.yaml` 确定每个引脚的 AF 编号：
- SPI1_CLK, SPI1_DO, SPI1_DI, SPI1_CS
- SPI2_CLK, SPI2_DO, SPI2_DI, SPI2_CS

示例（sf32lb52x）：
```yaml
# 需要查看具体的 yaml 文件确认
```

---

## 6. 测试计划

### 6.1 单元测试

```rust
#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_baud_rate_calculation() {
        // 测试各种时钟和目标频率
        assert_eq!(compute_baud_rate(Hertz(48_000_000), Hertz(1_000_000)), ...);
    }
    
    #[test]
    fn test_word_config() {
        // 测试字长配置
        assert_eq!(<u8 as SealedWord>::CONFIG, 7);
        assert_eq!(<u16 as SealedWord>::CONFIG, 15);
    }
}
```

### 6.2 硬件集成测试

#### Test 1: Loopback 测试（MOSI 连接 MISO）

```rust
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_sifli::init(Default::default());
    
    let mut spi = Spi::new_blocking(
        p.SPI1,
        p.PA5,  // SCK
        p.PA7,  // MOSI
        p.PA6,  // MISO
        Config::default(),
    );
    
    // 发送和接收数据
    let tx_data = [0x55, 0xAA, 0x12, 0x34];
    let mut rx_data = [0u8; 4];
    
    spi.blocking_transfer(&mut rx_data, &tx_data).unwrap();
    
    // Loopback 模式下应该相等
    assert_eq!(rx_data, tx_data);
}
```

#### Test 2: 读取 LSM6DSL 传感器（参考 C SDK 示例）

```rust
const LSM6DSL_WHO_AM_I: u8 = 0x0F;
const LSM6DSL_ID: u8 = 0x6A;

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_sifli::init(Default::default());
    
    let mut spi = Spi::new_blocking(
        p.SPI1,
        p.PB13, // SCK
        p.PB16, // MOSI
        p.PB19, // MISO
        Config {
            frequency: Hertz(6_000_000),
            mode: MODE_3, // CPOL=1, CPHA=1
            ..Default::default()
        },
    );
    
    // 读取 WHO_AM_I 寄存器
    let cmd = [LSM6DSL_WHO_AM_I | 0x80, 0x00]; // 读命令
    let mut response = [0u8; 2];
    
    spi.blocking_transfer(&mut response, &cmd).unwrap();
    
    assert_eq!(response[1], LSM6DSL_ID);
    info!("LSM6DSL detected: 0x{:02X}", response[1]);
}
```

#### Test 3: DMA 大数据传输

```rust
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_sifli::init(Default::default());
    
    let mut spi = Spi::new(
        p.SPI1,
        p.PA5,  // SCK
        p.PA7,  // MOSI
        p.PA6,  // MISO
        p.DMA1_CH1, // TX DMA
        p.DMA1_CH2, // RX DMA
        Config::default(),
    );
    
    // 发送大块数据
    let tx_data = [0x55u8; 1024];
    spi.write(&tx_data).await.unwrap();
    
    info!("DMA transfer completed");
}
```

### 6.3 性能测试

测试目标：
- 最大传输速率
- DMA vs Blocking 性能对比
- CPU 占用率
- 不同字长的性能

---

## 附录

### A. 相关文件清单

**需要创建的文件**：
- `sifli-hal/src/spi/mod.rs` - 主实现
- `docs/spi_implementation_summary.md` - 实现总结文档

**需要修改的文件**：
- `sifli-hal/src/lib.rs` - 添加 `pub mod spi;`
- `sifli-hal/Cargo.toml` - 可能需要添加依赖

**参考的文件**：
- `SiFli-SDK/drivers/Include/bf0_hal_spi.h` - C SDK 头文件
- `SiFli-SDK/drivers/hal/bf0_hal_spi.c` - C SDK 实现
- `SiFli-SDK/drivers/cmsis/sf32lb52x/spi.h` - 寄存器定义
- `sifli-pac/src/sf32lb52x/spi.rs` - PAC 层
- `embassy/embassy-stm32/src/spi/mod.rs` - Embassy 参考实现

### B. 参考资源

- [embedded-hal documentation](https://docs.rs/embedded-hal/latest/embedded_hal/)
- [embedded-hal-async documentation](https://docs.rs/embedded-hal-async/latest/embedded_hal_async/)
- [Embassy SPI documentation](https://docs.embassy.dev/embassy-stm32/git/stm32f429zi/spi/index.html)
- SiFli SF32LB52X 用户手册（如果有）

### C. 实现优先级

**P0 (必须，阶段1)**：
- [x] 基础结构定义
- [ ] Blocking 模式构造函数
- [ ] blocking_write/read/transfer
- [ ] embedded-hal SpiBus trait
- [ ] u8/u16 Word 支持

**P1 (重要，阶段2)**：
- [ ] DMA Async 模式
- [ ] async write/read/transfer
- [ ] embedded-hal-async trait
- [ ] 错误处理完善

**P2 (可选，阶段3)**：
- [ ] Slave 模式
- [ ] 三线半双工模式
- [ ] 更多字长支持 (4-15 bits)
- [ ] 软件 CS 控制
- [ ] RWOT 模式

---

## 变更记录

| 日期 | 版本 | 变更内容 | 作者 |
|------|------|----------|------|
| 2025-11-27 | 0.1 | 初始版本 | Assistant |








