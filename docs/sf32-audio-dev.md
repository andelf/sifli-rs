# SF32LB52x Audio DAC 开发笔记

## 数据流

```
Memory (DMA circular) → AUDPRC TX_CH0 FIFO → DAC Path (mixer/EQ/SRC)
    → AUDCODEC DAC (op_mode=0, 内部总线) → DAC1 模拟输出 → Class-D PA (PA26)
```

## 尝试过的方案

| # | 方案 | 结果 | 原因 |
|---|------|------|------|
| 1 | CPU 轮询写 TX_CH0_ENTRY | 哒哒声 | FIFO 仅 8 entry，CPU 无法保证实时性 |
| 2 | AUDCODEC APB 模式 (op_mode=1) | 无声 | SF32LB52x 不支持 AUDCODEC 侧 DMA |
| 3 | WritableRingBuffer 圆形 DMA | 哒哒声 | RingBuffer 内部游标与预填充 buffer 冲突 |
| 4 | Transfer circular + dac_div=1 | 启动一声嗒后沉默 | strobe 速率错误 (48MHz/1=48MHz)，DMA 几乎不触发 |
| 5 | Transfer circular + dac_div=1000 + 双 word 立体声 | 有声但 500Hz | 数据打包格式错误，每样本占 2 word |
| 6 | **dac_div=1000 + packed stereo** | **1kHz 正弦波 ✓** | 正确方案 |

## 最终关键要素（缺一不可）

### 1. DMA 模式：Transfer + circular（非 WritableRingBuffer）

预填充 buffer，`Transfer::new_write()` + `circular: true`，DMA 硬件自动循环播放，无需运行时干预。
`core::mem::forget(transfer)` 防止 Drop 停止 DMA。

```rust
let mut opts = TransferOptions::default();
opts.circular = true;
let transfer = unsafe {
    dma::Transfer::new_write(p.DMAC1_CH1, dma::Request::AudprcTxCh0, &buf, tx_entry_addr, opts)
};
core::mem::forget(transfer);
```

### 2. STB 分频：dac_div=1000

来自 C SDK `audprc_clk_cfg_tb` 表：`{48000, 0, 1000}`。
`stb_clk_sel=false` 选择 XTAL 48MHz 作为时钟源，48MHz / 1000 = 48kHz strobe。

```rust
audprc.cfg().modify(|w| { w.set_stb_clk_sel(false); }); // XTAL 48MHz
audprc.stb().write(|w| { w.set_dac_div(1000); w.set_adc_div(1000); });
```

### 3. 立体声打包格式：一个 u32 = [R:hi16 | L:lo16]

`mode=1`(stereo) + `format=0`(16-bit) 时，每个 FIFO entry 是一个打包的立体声对。

```rust
// 错误：两个独立 word → 频率减半
buf[i * 2]     = sample as i32 as u32;  // L
buf[i * 2 + 1] = sample as i32 as u32;  // R

// 正确：打包到一个 u32
let s16 = sample as u16 as u32;
buf[i] = s16 | (s16 << 16); // lo16=L, hi16=R
```

### 4. TX_CH0 使能时序：先启动 DMA，再 unmask

初始 `dma_msk=true` → 启动 DMA → 再 `dma_msk=false, enable=true`。
避免 DMA 未就绪时 FIFO underrun。

```rust
// 1. 配置但 mask DMA 请求
audprc.tx_ch0_cfg().write(|w| { w.set_enable(false); w.set_dma_msk(true); w.set_mode(true); });
// 2. 启动 DMA
let transfer = dma::Transfer::new_write(...);
// 3. unmask + enable
audprc.tx_ch0_cfg().modify(|w| { w.set_dma_msk(false); w.set_enable(true); });
```

### 5. DAC_CH0_DEBUG 寄存器

C SDK 必设，缺少则数据路径不通。

```rust
codec.dac_ch0_debug().write(|w| { w.set_bypass(false); w.set_data_out(0xFF); });
```

### 6. Mixer 配置：右声道路由

`mixrsrc0=1` 和 `muxrsrc0=1` 指向 TX_CH0_R，不是默认的 0。

```rust
audprc.dac_path_cfg0().write(|w| {
    w.set_mixlsrc0(0); w.set_mixlsrc1(5); // L: src0=TX_CH0_L, src1=mute
    w.set_mixrsrc0(1); w.set_mixrsrc1(5);  // R: src0=TX_CH0_R, src1=mute
    // ...
});
audprc.dac_path_cfg1().write(|w| {
    w.set_muxlsrc0(0); w.set_muxrsrc0(1); // mux: L=0, R=1
    // ...
});
```

### 7. DMA buffer 必须在 SRAM（DMAC1 无法访问 PSRAM）

SF32LB52x 的通用 DMA 控制器 (DMAC1) **无法访问 PSRAM 地址空间 (0x60000000)**。
将 DMA buffer 放在 PSRAM 会导致完全静音（DMA 读到全零或无效数据）。

LCDC 可以从 PSRAM 读取 framebuffer，因为它使用内建的专用 DMA，不经过 DMAC1。

对于超出 SRAM 容量的音频数据（512KB SRAM，48kHz stereo ≈ 2.7 秒），使用**双缓冲**：

```rust
// 小 SRAM buffer 做 circular DMA（两个半区交替）
const HALF_BUF: usize = 4800;  // 100ms per half
static mut DMA_BUF: [u32; HALF_BUF * 2] = [0u32; HALF_BUF * 2];

// 完整音频数据在 PSRAM（CPU 可读）
#[link_section = ".psram_bss"]
static mut MELODY_DATA: [u32; 1_536_000] = [0u32; 1_536_000];

// 主循环：监测 CNDTR 判断 DMA 在哪个半区，
// 把 PSRAM 数据拷贝到另一个半区，再 clean D-Cache
loop {
    let cndtr = dma_reg.cndtr(ch).read().0 as usize;
    let dma_half = if cndtr > HALF_BUF { 0 } else { 1 };
    if dma_half != prev_half {
        // 填充 DMA 刚读完的半区
        let fill_half = 1 - dma_half;
        dma_buf[fill_half*HALF_BUF..][..HALF_BUF]
            .copy_from_slice(&melody[pos..pos+HALF_BUF]);
        scb.clean_dcache_by_address(...);
        prev_half = dma_half;
    }
    Timer::after_millis(10).await;
}
```

### 8. 波表合成替代 sinf() 实时计算

在 48MHz CPU 上，`libm::sinf()` 每次调用约 200-500 周期。生成 1.5M 样本 × 3 次谐波 = 4.5M 次调用，需要 **20-50 秒**。

解决方案：预计算 1024 点正弦波表，运行时用 32-bit 相位累加器查表：

```rust
const WAVE_TABLE_SIZE: usize = 1024;
static mut WAVE_TABLE: [i16; WAVE_TABLE_SIZE] = [0; WAVE_TABLE_SIZE];

// 初始化：1024 次 sinf() 调用（瞬间完成）
fn init_wavetable() { /* sinf() fill */ }

// 查表：phase 高 10 位作为索引，自然溢出实现循环
fn wave_at(phase: u32) -> i32 {
    let idx = (phase >> 22) as usize;
    WAVE_TABLE[idx] as i32
}

// 相位增量：freq * 2^32 / sample_rate
fn phase_inc(freq: f32) -> u32 {
    (freq * (4294967296.0 / 48000.0)) as u32
}
```

1.5M 样本生成时间从 **~40 秒降到 ~1 秒**。

## 需要正确设置但非核心阻塞项

- **D-Cache clean**：CPU 写 buffer 后、DMA 读之前必须 `SCB::clean_dcache_by_address()`
- **PLL + VCO 校准**：AUDCODEC 模拟时钟源，fc_vco 二分搜索，sdin=0 给 ~48MHz
- **DAC1 模拟上电顺序**：en_vcm → en_amp → en_os_dac → en_dac → sr
- **启动时 mute/bypass**：模拟稳定后再 unmute，避免 pop 噪声

## 已知残留问题

### 周期性微弱哒哒声（~3-5 Hz）

双缓冲播放时存在约每秒 3-5 次的微弱点击声。频率接近 DMA buffer 循环周期（9600 / 48kHz = 200ms = 5 Hz）。

**已排除**：
- Cache-line 对齐（已加 `#[repr(align(32))]`，无改善）
- DSB 内存屏障（cache clean 后加 `dsb()`，无改善）

**待排查方向**：
- DMA circular 模式 CNDTR 重载时可能有 1 cycle 间隙导致 FIFO underrun
- 波表 1024 点无插值的量化噪声（高频音符每样本跳 ~8 个表项）
- 电源耦合：CPU 每 100ms 做 memcpy+cache clean 的功耗波动耦合到模拟音频路径
- 验证方法：用 audio_minimal 改成同样 9600 大小的纯正弦 buffer（无双缓冲），如果也有 5Hz click 则确认是 DMA circular 硬件行为

### 其他

- **audclk_div**：C SDK 默认 3，当前用 0，暂未影响功能但可能影响内部处理时序
- **PLL 频率**：sdin=0 给 ~48MHz 而非精确 49.152MHz，可能导致微小的采样率偏差

## DMA 配置参考

| 参数 | 值 |
|------|-----|
| DMA 控制器 | DMAC1 |
| 通道 | CH1 (index 0) |
| 请求号 | 51 (AudprcTxCh0) |
| 方向 | Memory → Peripheral |
| 数据宽度 | 32-bit (WORD) |
| 模式 | Circular |
| 外设地址 | `&AUDPRC.TX_CH0_ENTRY` (0x50005014) |
| 优先级 | VeryHigh |

## C SDK 参考文件

- HAL: `bf0_hal_audprc.c` / `bf0_hal_audcodec.c`
- 驱动: `drv_audprc.c`（`audprc_clk_cfg_tb` 在 line 450）
- SF32LB52x AUDCODEC 驱动: `drv_audcodec_m.c`
- DMA 配置: `dma_config.h`（AUDPRC_TX0: DMA_REQUEST_51, DMA1_Channel1）

## 示例代码

- **最小测试** (1kHz 正弦波): `examples/sf32lb52x/src/bin/audio_minimal.rs`
- **旋律播放** (欢乐颂，波表合成+双缓冲): `examples/sf32lb52x/src/bin/beethoven.rs`
