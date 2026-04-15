# Audio Driver Progress: Rust vs C SDK

## Overview

Rust audio driver (`sifli-hal/src/audio/` + `sifli-hal/src/aud_pll.rs`) 对标 SiFli C SDK (`drivers/hal/bf0_hal_audcodec.c`, `bf0_hal_audprc.c`, `bf0_hal_pdm.c`, `bf0_hal_i2s.c`)。

## HAL 层功能对比

### Audio PLL

| 功能 | C SDK | Rust | 状态 |
|------|-------|------|------|
| 49.152 MHz (48kHz 系列) | ✅ | ✅ | 完成 |
| 45.1584 MHz (44.1kHz 系列) | ✅ | ✅ | 完成 |
| VCO 校准 (binary search + neighbor) | ✅ | ✅ | 完成 |
| PLL Lock 检测 | ✅ | ✅ | 完成 |
| Chopping clocks (bandgap/refgen/DAC) | ✅ | ✅ | 完成 |
| PLL 状态跟踪 (多实例共享) | ✅ 引用计数 | ⚠️ 单例 | Rust 用 singleton 替代, 暂够用 |
| Drop 自动清理 | N/A | ✅ | Rust 优势 |

### AUDCODEC DAC

| 功能 | C SDK | Rust | 状态 |
|------|-------|------|------|
| DAC 基本初始化 | ✅ | ✅ | 完成 |
| DAC 模拟通路 (VCM/amp/OS/DAC) | ✅ | ✅ | 完成 |
| Mute/Unmute | ✅ | ✅ | 完成 |
| 粗调音量 (rough volume 0-15) | ✅ | ✅ | 完成 |
| 细调音量 (fine volume, 0.5dB 步进) | ✅ -36~+54dB | ❌ | 未实现 |
| Dither (抖动) | ✅ | ❌ | 未实现 |
| Sinc gain 配置 | ✅ | ❌ | 未实现 (使用默认值) |
| Ramp 控制 (渐入渐出) | ✅ | ✅ | 完成 |
| DC offset 调整 | ✅ | ❌ | 未实现 |
| 2 路独立 DAC 通道 | ✅ CH0+CH1 | ⚠️ CH0 only | 仅实现 1 路 |
| DMA 传输 | ✅ | ✅ | 完成 |
| 模拟通路关断 | ✅ | ✅ Drop 自动执行 | 完成 |

### AUDCODEC ADC

| 功能 | C SDK | Rust | 状态 |
|------|-------|------|------|
| ADC 基本初始化 | ✅ | ✅ | 完成 |
| MICBIAS 启用 + chopping | ✅ | ✅ | 完成 |
| ADC1/ADC2 模拟上电 | ✅ | ✅ | 完成 (保留校准值) |
| PGA 增益 (GC 18dB) | ✅ 可配置 | ⚠️ 固定 18dB | 未暴露配置 |
| 粗调音量 (rough volume 0-15) | ✅ | ✅ | 完成 |
| 细调音量 (fine volume) | ✅ -36~+60dB | ❌ | 未实现 |
| HPF (高通滤波器) | ✅ | ✅ | 完成 |
| HPF 系数可配置 | ✅ | ❌ | 使用默认值 |
| Saturation 检测 | ✅ | ❌ | 未实现 |
| 2 路独立 ADC 通道 | ✅ CH0+CH1 | ⚠️ 同步配置 | 两路同步, 无独立控制 |
| DMA 传输 | ✅ | ✅ | 完成 |
| 模拟通路关断 | ✅ | ✅ Drop 自动执行 | 完成 |

### AUDPRC (Audio Processor)

| 功能 | C SDK | Rust | 状态 |
|------|-------|------|------|
| TX 通道 | ✅ 4 路 (TX0-3) | ⚠️ 1 路 (TX0) | 仅 TX_CH0 |
| RX 通道 | ✅ 2 路 (RX0-1) | ⚠️ 1 路 (RX0) | 仅 RX_CH0 |
| TX OUT 通道 | ✅ 2 路 | ❌ | 未实现 |
| DAC Path Mixer (2 源混合) | ✅ | ⚠️ 固定路由 | TX_CH0→L/R, 未暴露混合配置 |
| ADC Path 源选择 (codec/I2S) | ✅ | ⚠️ 固定 codec | 未暴露选择 |
| 粗调音量 | ✅ -36~+60dB | ✅ 0-15 | 完成 |
| SRC (采样率转换, 3级 HBF + SINC) | ✅ | ❌ | 未实现 |
| EQ (均衡器) | ⚠️ 字段存在但禁用 | ❌ | 双方均未完成 |
| Loopback (RX→TX) | ✅ | ❌ | 未实现 |
| 软复位 (DAC/ADC/全局) | ✅ | ⚠️ 部分 | 仅 FIFO flush |
| 自动时钟门控 | ✅ | ❌ | 未实现 |
| 16-bit 格式 | ✅ | ✅ | 完成 |
| 24-bit 格式 | ✅ | ❌ | 未实现 |
| DMA 传输 | ✅ | ✅ | 完成 |
| 目标路由 (codec/I2S/memory) | ✅ | ⚠️ 固定 codec | 未暴露路由选择 |

### 采样率支持

| 采样率 | C SDK | Rust | 备注 |
|--------|-------|------|------|
| 8 kHz | ✅ | ✅ | |
| 11.025 kHz | ✅ | ✅ | |
| 16 kHz | ✅ | ✅ | |
| 22.05 kHz | ✅ | ✅ | |
| 24 kHz | ✅ | ❌ | C SDK 独有 |
| 32 kHz | ✅ | ✅ | |
| 44.1 kHz | ✅ | ✅ | |
| 48 kHz | ✅ | ✅ | |
| 88.2 kHz | ❌ | ✅ | Rust 独有 |
| 96 kHz | ❌ | ✅ | Rust 独有 |
| 176.4 kHz | ❌ | ✅ | Rust 独有 |
| 192 kHz | ❌ | ✅ | Rust 独有 |

### PDM (Pulse Density Modulation)

| 功能 | C SDK | Rust | 状态 |
|------|-------|------|------|
| PDM 接收初始化 | ✅ | ❌ | **未实现** |
| 增益控制 (0-255) | ✅ | ❌ | |
| 采样率 (8k-96k) | ✅ | ❌ | |
| 单声道/立体声/交换 | ✅ | ❌ | |
| 采样深度 (8/16/24/32-bit) | ✅ | ❌ | |
| 单次/循环模式 | ✅ | ❌ | |
| DMA 接收 | ✅ | ❌ | |
| 溢出检测 (L/R) | ✅ | ❌ | |

### I2S (Inter-IC Sound)

| 功能 | C SDK | Rust | 状态 |
|------|-------|------|------|
| Master/Slave 模式 | ✅ | ❌ | **未实现** |
| 数据宽度 (8/16/24/32-bit) | ✅ | ❌ | |
| 采样率 (8k-48k) | ✅ | ❌ | |
| 单声道/立体声 | ✅ | ❌ | |
| LRCK 反相 | ✅ | ❌ | |
| 音量控制 + 左右平衡 | ✅ | ❌ | |

## Rust 独有优势

| 特性 | 说明 |
|------|------|
| Async/Await 支持 | 基于 embassy 的异步 DMA, C SDK 仅回调 |
| 流式播放 (AudioStream) | 环形缓冲区自动填充, C SDK 需手动管理 half-transfer 回调 |
| 流式录音 (AudioInputStream) | 环形缓冲区自动读取 |
| 循环播放 (CircularPlayback) | 一行代码启动循环 DMA |
| 生命周期安全 | DAC/ADC 生命周期绑定 AudioPll, 防止 use-after-free |
| 自动 D-Cache 管理 | DMA 前后自动 clean/invalidate cache |
| Drop 自动清理 | mute → 关闭模拟 → 释放外设, 防止资源泄露 |
| 高采样率 | 88.2k/96k/176.4k/192kHz (C SDK 止于 48kHz) |

## 完成度评估

### 按模块

| 模块 | 完成度 | 说明 |
|------|--------|------|
| Audio PLL | **95%** | 核心功能完整, 缺多实例引用计数 |
| AUDCODEC DAC | **80%** | 核心播放可用, 缺细调音量/dither/DC offset |
| AUDCODEC ADC | **75%** | 核心录音可用, 缺细调音量/PGA增益配置/饱和检测 |
| AUDPRC | **60%** | 仅单通道基础路由, 缺多通道/SRC/mixer配置/loopback |
| PDM | **0%** | 完全未实现 |
| I2S | **0%** | 完全未实现 |
| 中间件 (Audio Server等) | **0%** | 超出 HAL 范围, 暂不评估 |

### 总体评估

**HAL 层综合完成度: ~50%**

- **核心音频路径 (DAC+ADC via 内部总线):** 功能完整, 可用于实际项目
- **高级音频特性 (SRC/EQ/多通道混合):** 未实现
- **外部接口 (PDM/I2S):** 未实现
- **API 易用性:** Rust 版本显著优于 C SDK (async、流式、生命周期安全)

### 建议优先级

1. **Fine volume control** — 当前 16 级音量太粗, 实际应用需要 0.5dB 步进
2. **PGA gain 可配置** — ADC 录音增益影响实际录音质量
3. **I2S 驱动** — 外接 DAC/Codec 的常见需求
4. **PDM 驱动** — MEMS 麦克风的标准接口
5. **SRC (采样率转换)** — 混合不同采样率音频源
6. **多通道支持** — TX1-3, RX1, TX_OUT 通道
