# SF32LB52x Audio Driver 开发计划

## 硬件架构

```
                    ┌─────────────────────────────────────────┐
                    │              AUDPRC (0x50005000)         │
  DMA ──────────►   │  TX_CH0 FIFO ──► DAC Path (mixer/vol)  │──► AUDCODEC DAC
  (audprc_tx_ch0)   │  TX_CH1 FIFO ──► ...                   │
                    │                                         │
  DMA ◄────────     │  RX_CH0 FIFO ◄── ADC Path (mixer/vol)  │◄── AUDCODEC ADC
  (audprc_rx_ch0)   │  RX_CH1 FIFO ◄── ...                   │
                    └─────────────────────────────────────────┘
                                        │
                                        ▼ (internal bus, op_mode=0)
                    ┌─────────────────────────────────────────┐
                    │            AUDCODEC (0x50088000)         │
                    │  PLL + VCO calibration                   │
                    │  Bandgap + Refgen (analog biasing)       │
                    │  DAC1 (analog output → Class-D PA)       │
                    │  ADC1/ADC2 (analog input ← mic)          │
                    └─────────────────────────────────────────┘
```

SF32LB52x 音频子系统由两个外设组成：
- **AUDPRC**：数字音频处理器（FIFO、mixer、EQ、SRC），有独立中断 `AUDPRC` (IRQ 90)
- **AUDCODEC**：模拟编解码器（PLL、DAC、ADC），无独立中断，通过 AUDPRC 中断状态间接管理

两者通过内部总线连接 (`op_mode=0`)，不需要外部引脚。

## 设计目标

1. **Phase 1 (TX only)**：实现 DAC 输出，支持 blocking 和 async 模式
2. **Phase 2 (RX, 未来)**：实现 ADC 输入
3. **Phase 3 (未来)**：I2S 外部编解码器支持

## API 设计

### 模块结构

```
sifli-hal/src/audio/
├── mod.rs          // 公共类型、Config、Instance trait、re-exports
├── codec.rs        // AUDCODEC 底层：PLL、bandgap、DAC/ADC 模拟控制
└── dac.rs          // AudioDac 驱动（Phase 1 实现）
// 未来:
// ├── adc.rs       // AudioAdc 驱动（Phase 2）
// └── i2s.rs       // I2S 外部编解码器（Phase 3）
```

### 核心类型

```rust
// ===== mod.rs =====

/// 采样率
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleRate {
    Hz8000,
    Hz16000,
    Hz32000,
    Hz44100,
    Hz48000,
}

impl SampleRate {
    /// 返回 AUDPRC STB 寄存器的 dac_div 值
    /// 来自 C SDK audprc_clk_cfg_tb 表
    pub(crate) fn dac_div(&self) -> u16 { ... }
    pub(crate) fn stb_clk_sel(&self) -> bool { ... }
    pub fn hz(&self) -> u32 { ... }
}

/// 声道模式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelMode {
    Mono,       // TX_CH0 mode=0, 每个 FIFO entry = 1 个 16-bit 样本
    Stereo,     // TX_CH0 mode=1, 每个 FIFO entry = packed [R:hi16|L:lo16]
}

/// DAC 输出配置
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub struct DacConfig {
    pub sample_rate: SampleRate,
    pub channel_mode: ChannelMode,
    /// DAC path 粗调音量 (0-15), 默认 6
    pub volume: u8,
}

impl Default for DacConfig {
    fn default() -> Self {
        Self {
            sample_rate: SampleRate::Hz48000,
            channel_mode: ChannelMode::Stereo,
            volume: 6,
        }
    }
}
```

### DAC 驱动

```rust
// ===== dac.rs =====

/// Audio DAC 驱动
///
/// 通过 AUDPRC TX + AUDCODEC DAC 输出音频。
/// 支持 blocking（CPU 等待 DMA 完成）和 async（DMA + 中断）模式。
///
/// # Example (async)
/// ```rust
/// bind_interrupts!(struct Irqs {
///     AUDPRC => audio::InterruptHandler<peripherals::AUDPRC>;
/// });
///
/// let mut dac = audio::AudioDac::new(
///     p.AUDPRC,           // AUDPRC 外设
///     p.DMAC1_CH1,        // DMA 通道
///     Irqs,
///     audio::DacConfig::default(),
/// );
///
/// // 单次写入（等待 DMA 完成）
/// dac.write(&samples).await?;
///
/// // 流式播放（双缓冲，需要持续 feed 数据）
/// let mut stream = dac.start_stream(&mut dma_buf);
/// loop {
///     let buf = stream.next_buf().await;
///     fill_audio_data(buf);
///     stream.commit(buf.len());
/// }
/// ```
pub struct AudioDac<'d, M: Mode> {
    _peri: PeripheralRef<'d, peripherals::AUDPRC>,
    tx_dma: ChannelAndRequest<'d>,
    config: DacConfig,
    _phantom: PhantomData<M>,
}

// --- Blocking 模式 ---
impl<'d> AudioDac<'d, Blocking> {
    /// 创建 blocking 模式 DAC
    /// 不需要中断绑定，DMA 完成通过轮询等待
    pub fn new_blocking(
        peri: impl Peripheral<P = peripherals::AUDPRC> + 'd,
        tx_dma: impl Peripheral<P = impl Channel> + 'd,
        config: DacConfig,
    ) -> Self { ... }
}

// --- Async 模式 ---
impl<'d> AudioDac<'d, Async> {
    /// 创建 async 模式 DAC
    pub fn new(
        peri: impl Peripheral<P = peripherals::AUDPRC> + 'd,
        tx_dma: impl Peripheral<P = impl Channel> + 'd,
        _irq: impl Binding<interrupt::typelevel::AUDPRC, InterruptHandler> + 'd,
        config: DacConfig,
    ) -> Self { ... }

    /// 写入一段音频数据，等待 DMA 传输完成
    ///
    /// `samples` 格式取决于 ChannelMode：
    /// - Mono: &[i16]（每个元素一个样本）
    /// - Stereo: &[u32]（每个元素 packed [R:hi16|L:lo16]）
    ///
    /// 内部自动处理 D-Cache clean。
    pub async fn write(&mut self, samples: &[u32]) -> Result<(), Error> { ... }

    /// 启动流式播放，返回 AudioStream 用于持续 feed 数据
    ///
    /// `dma_buf` 必须在 SRAM 中（DMAC1 无法访问 PSRAM）。
    /// 内部使用 WritableRingBuffer 实现双缓冲 circular DMA。
    pub fn start_stream<'buf>(
        &mut self,
        dma_buf: &'buf mut [u32],
    ) -> AudioStream<'buf, 'd> { ... }
}

// --- 共享方法 ---
impl<'d, M: Mode> AudioDac<'d, M> {
    /// 初始化 AUDCODEC（PLL、bandgap、DAC 模拟）+ AUDPRC
    fn init(config: &DacConfig) { ... }

    /// 设置音量 (0-15)
    pub fn set_volume(&mut self, vol: u8) { ... }

    /// 静音/取消静音
    pub fn set_mute(&mut self, mute: bool) { ... }

    /// 获取当前配置
    pub fn config(&self) -> &DacConfig { ... }
}

/// 流式播放句柄
pub struct AudioStream<'buf, 'd> {
    ring: WritableRingBuffer<'buf, u32>,
    _dac: PhantomData<&'d ()>,
}

impl<'buf, 'd> AudioStream<'buf, 'd> {
    /// 写入样本到环形缓冲区
    /// 会等待缓冲区有足够空间
    pub async fn write(&mut self, samples: &[u32]) -> Result<usize, Error> { ... }

    /// 停止播放
    pub async fn stop(self) { ... }
}
```

### 中断处理

```rust
// AUDPRC 只有一个中断，TX/RX 共享
pub struct InterruptHandler {
    _phantom: PhantomData<()>,
}

impl interrupt::typelevel::Handler<interrupt::typelevel::AUDPRC> for InterruptHandler {
    unsafe fn on_interrupt() {
        // 读 AUDPRC 中断状态
        // 唤醒对应 waker
        on_interrupt();
    }
}
```

### 为什么不用 Instance trait

AUDPRC 和 AUDCODEC 在 SF32LB52x 上各只有一个实例，不像 I2C/USART 有多个。
因此**不需要** `Instance` trait 泛型，直接硬编码 `peripherals::AUDPRC`。
这简化了 API，避免了不必要的泛型开销。如果未来芯片有多个音频实例，可以重构。

### DMA 请求映射

当前使用（对应 dma.yaml）：

| 用途 | DMA Request | ID | 说明 |
|------|-------------|----|----|
| DAC TX | `audprc_tx_ch0` | 51 | AUDPRC TX Channel 0 FIFO |
| ADC RX (未来) | `audprc_rx_ch0` | 53 | AUDPRC RX Channel 0 FIFO |

需要在 `dma.yaml` 中标记 `used: true` 并添加 `module: audio`。

## 实现计划

### Step 1: 基础框架

1. 创建 `sifli-hal/src/audio/mod.rs`
   - 公共类型：`SampleRate`, `ChannelMode`, `DacConfig`, `Error`
   - 中断处理器
   - re-exports

2. 创建 `sifli-hal/src/audio/codec.rs`
   - 提取 AUDCODEC 初始化逻辑（PLL、bandgap、DAC 模拟上电）
   - `pub(crate) fn init_codec_dac(config: &DacConfig)`
   - `pub(crate) fn codec_set_mute(mute: bool)`
   - 这些函数直接操作 `pac::AUDCODEC` 单例

3. 更新 `sifli-hal/src/lib.rs`
   - 添加 `pub mod audio;`

4. 更新 `dma.yaml`
   - `audprc_tx_ch0`: `used: true`, `module: audio`
   - `audprc_rx_ch0`: `used: true`, `module: audio`（预留）

### Step 2: DAC Blocking 模式

1. 实现 `AudioDac::new_blocking()`
   - 使能 RCC 时钟
   - 调用 `codec::init_codec_dac()`
   - 配置 AUDPRC（STB、DAC path、TX_CH0）
   - 上电 DAC 模拟（codec.rs 封装）

2. 实现 `AudioDac::write_blocking()`（非 DMA，用于简单测试）
   - D-Cache clean
   - 创建 `Transfer::new_write()` (非 circular)
   - `transfer.is_running()` 轮询等待

3. 写 example：`audio_blocking_test.rs`

### Step 3: DAC Async 模式

1. 实现 `InterruptHandler`
2. 实现 `AudioDac::new()` (async)
3. 实现 `AudioDac::write()` — 单次 DMA + await
4. 写 example：`audio_async_test.rs`

### Step 4: 流式播放 (AudioStream)

1. 实现 `AudioDac::start_stream()`
   - 包装 `WritableRingBuffer<u32>`
   - 设置 circular DMA + half-transfer 中断

2. 实现 `AudioStream::write()` / `stop()`

3. 改写 `beethoven.rs` 使用新 API

### Step 5: 完善

1. 音量控制 (`set_volume`, `set_mute`)
2. 错误处理 (`Error` enum: Overrun, DmaError, etc.)
3. `Drop` 实现：停止 DMA、mute DAC、关闭模拟部分
4. 文档和 doc-tests

## RX 预留设计（Phase 2, 暂不实现）

```rust
pub struct AudioAdc<'d, M: Mode> {
    _peri: PeripheralRef<'d, peripherals::AUDPRC>,
    rx_dma: ChannelAndRequest<'d>,
    config: AdcConfig,
    _phantom: PhantomData<M>,
}

impl<'d> AudioAdc<'d, Async> {
    pub fn new(
        peri: impl Peripheral<P = peripherals::AUDPRC> + 'd,
        rx_dma: impl Peripheral<P = impl Channel> + 'd,
        _irq: impl Binding<interrupt::typelevel::AUDPRC, InterruptHandler> + 'd,
        config: AdcConfig,
    ) -> Self { ... }

    pub async fn read(&mut self, buf: &mut [u32]) -> Result<(), Error> { ... }
    pub fn start_capture(&mut self, dma_buf: &mut [u32]) -> AudioCapture { ... }
}
```

RX 和 TX 共享 AUDPRC 外设。如果需要同时使用，考虑拆分为 `AudioDac` 持有 TX 部分、`AudioAdc` 持有 RX 部分，类似 USART 的 `UartTx` / `UartRx` 拆分模式。共享的 AUDPRC 全局配置在 `new()` 时初始化一次。

## 关键实现细节

### D-Cache 一致性
- `write()` 前自动 `SCB::clean_dcache_by_address()`
- DMA buffer 必须在 SRAM（DMAC1 无法访问 PSRAM 0x60000000）
- `AudioStream` 内部的 `WritableRingBuffer` 自动处理 cache

### AUDCODEC 初始化顺序（从 C SDK 提取）
```
1. RCC 使能 AUDCODEC + AUDPRC
2. Bandgap enable + settling (2ms)
3. PLL enable + VCO calibration (binary search)
4. PLL frequency config (fcw=5, sdin=0 → ~48MHz)
5. AUDCODEC DAC channel config (ch0, 16-bit, sinc_gain, dem_mode)
6. DAC_CH0_DEBUG: bypass=0, data_out=0xFF
7. AUDPRC config (STB divider, DAC path, mixer)
8. Start DMA → unmask TX_CH0
9. Enable AUDCODEC DAC → mute → analog power-up → unmute
```

### 数据格式
- Stereo packed: 每个 `u32` = `[R:hi16 | L:lo16]`
- Mono: 每个 `u32` 低 16 位有效（或用 `&[i16]` + 内部转换）
- `write()` 接受 `&[u32]` 保持灵活性，用户按格式填充
