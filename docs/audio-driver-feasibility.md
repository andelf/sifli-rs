# SF32LB52x 音频驱动可行性分析

## 1. 外设概述

SF32LB52x 的音频子系统由两个外设协同工作：

| 外设 | 基地址 | IRQ | 功能 |
|------|--------|-----|------|
| **AUDPRC** | `0x5000_5000` | #90 | 数字音频处理：SRC/EQ/Mixer/音量，4TX+2RX 通道，DMA |
| **AUDCODEC** | `0x5008_8000` | #96 (AUD_HP) | 模拟转换：24-bit ADC×2 + 24-bit DAC×2，内置 PLL/MICBIAS |

数据流：
```
录音: MEMS MIC → [MICBIAS] → AUDCODEC ADC → AUDPRC RX → DMA → Memory
播放: Memory → DMA → AUDPRC TX → AUDCODEC DAC → Class-D PA → Speaker
```

音频信号走片内模拟通路，**不需要 GPIO pinmux**（与 I2C/SPI 不同）。

## 2. PAC 支持情况

### 已有（可直接使用）

| 项目 | 状态 | 位置 |
|------|------|------|
| AUDPRC 寄存器定义 | ✅ 完整 (78 寄存器) | `sifli-pac/src/sf32lb52x/audprc/` |
| AUDCODEC 寄存器定义 | ✅ 完整 (47 寄存器) | `sifli-pac/src/sf32lb52x/audcodec/` |
| I2S1 寄存器定义 | ✅ 完整 (42 寄存器) | `sifli-pac/src/sf32lb52x/i2s/` |
| 中断向量 | ✅ AUDPRC=#90, AUD_HP=#96, I2S1=#64 | `interrupts.yaml` |
| SVD 源文件 | ✅ | `sifli-pac/svd/SF32LB52x.svd` |

### 未实现（需要新增）

| 项目 | 备注 |
|------|------|
| HAL audio 模块 | 无 `audprc.rs` / `audcodec.rs` |
| RCC 时钟使能 | 需要添加 AUDPRC/AUDCODEC 的 clock gate |
| DMA 通道分配 | 需要在 `dma.yaml` 中添加音频 DMA 请求 |
| Audio PLL 管理 | RCC 中有 `ClkAudPll` token，但未实现 |

## 3. C SDK 参考实现

### 关键文件

```
SiFli-SDK/drivers/hal/bf0_hal_audprc.c      — AUDPRC 驱动 (DMA/通道/SRC/EQ)
SiFli-SDK/drivers/hal/bf0_hal_audcodec.c     — AUDCODEC 驱动 (PLL/ADC/DAC 模拟配置)
SiFli-SDK/drivers/Include/bf0_hal_audprc.h   — AUDPRC API
SiFli-SDK/drivers/Include/bf0_hal_audcodec.h — AUDCODEC API
SiFli-SDK/example/rt_device/audprc/src/main.c — 示例代码
```

### 时钟与 RCC

```
// 需要使能的时钟门控：
HPSYS_RCC->ENR2 |= AUDCODEC (bit 19) | AUDPRC (bit 20)
LPSYS_RCC->ENR1 |= AUDCODEC (bit 24)
PMUC->HXT_CR1   |= BUF_AUD_EN          // PMU 音频缓冲
```

### Audio PLL 初始化序列

PLL 位于 AUDCODEC 内部，产生音频采样时钟：

```
1. 使能 PMU 音频缓冲:  PMUC.HXT_CR1 |= BUF_AUD_EN
2. 使能 RCC 时钟门控
3. 带隙基准上电:        BG_CFG0.EN = 1, 等待 100us
4. PLL 模拟上电:        PLL_CFG0: EN_IARY → EN_VCO → EN_ANA → ICP_SEL=8
5. PLL 数字使能:        PLL_CFG2.EN_DIG = 1
6. SDM 使能:            PLL_CFG3.EN_SDM = 1
7. VCO 校准:            二分搜索找最优 FC_VCO (对比 PLL 与 XTAL 计数)
8. 设置频率参数:        PLL_CFG3: FCW + SDIN (决定输出频率)
9. 锁定检查:            PLL_STAT.UNLOCK == 0
```

PLL 频率参数：
| 采样率族 | PLL 频率 | FCW | SDIN |
|---------|---------|-----|------|
| 48kHz (8/16/24/32/48k) | 48 MHz | 5 | 0 |
| 16kHz (精确) | 49.152 MHz | 5 | 201327 |
| 44.1kHz (11.025/22.05/44.1k) | ~45.158 MHz | 4 | 0x5999A |

### DAC 模拟路径上电序列（严格时序）

```
1. PLL_CFG4: 配置 DAC 时钟分频、时钟源、使能
2. PLL_CFG5: 配置 chop 时钟
3. PLL_CFG2: 复位 PLL 数字 (RSTB=0), 等 100us, RSTB=1
4. DAC1_CFG: EN_VCM=1, 等 5us        ← 共模电压建立
5. DAC1_CFG: EN_AMP=1, 等 1us        ← 输出放大器
6. DAC1_CFG: EN_OS_DAC=1, 等 10us    ← 过采样 DAC
7. DAC1_CFG: EN_DAC=1, 等 10us       ← DAC 核心
8. DAC1_CFG: SR=0                     ← 释放软复位
```

### ADC 模拟路径上电序列

```
1. BG_CFG0: EN_SMPL=0 (关采样)
2. ADC_ANA_CFG: MICBIAS_EN=1          ← MEMS MIC 偏置电压
3. 等 2ms                              ← MICBIAS 稳定（关键！）
4. BG_CFG0: EN_SMPL=1
5. PLL_CFG6: 配置 ADC 时钟
6. PLL_CFG2: 复位/释放 PLL
7. ADC1_CFG1: 配置 FSP, GC(增益)=0x1E, VREF_SEL=2
8. ADC1_CFG2: CLEAR=1 → EN=1 → RSTB=0
9. 等 20ms                              ← ADC 建立（关键！）
10. ADC1_CFG2: RSTB=1, 清除 CLEAR, VCMST
```

### DMA 配置

| 通道 | DMA 请求号 | 方向 | FIFO 地址 |
|------|-----------|------|----------|
| AUDPRC TX0 | 51 | Mem→Periph | `0x5000_5008` |
| AUDPRC TX1 | 50 | Mem→Periph | `0x5000_5010` |
| AUDPRC RX0 | 53 | Periph→Mem | `0x5000_5028` |
| AUDPRC RX1 | 52 | Periph→Mem | `0x5000_5030` |
| AUDCODEC DAC0 | 41 | Mem→Periph | `0x5008_8050` |
| AUDCODEC ADC0 | 39 | Periph→Mem | `0x5008_8044` |

DMA 模式：**循环 (Circular) + 双缓冲 (Ping-Pong)**
- DMA Half-Complete 中断 → 处理前半缓冲区
- DMA Complete 中断 → 处理后半缓冲区

## 4. 实现方案评估

### 方案 A：最小可行 — 仅 AUDCODEC 直连 DMA（推荐起步）

绕过 AUDPRC，直接用 AUDCODEC 的 DMA 请求读写 ADC/DAC FIFO。

**优点**：
- 最简架构，只需配置 AUDCODEC 寄存器 + DMA
- 不需要 AUDPRC 的 SRC/EQ/Mixer 复杂逻辑
- 适合固定采样率场景

**缺点**：
- 无硬件采样率转换
- 无硬件 EQ

**工作量**：~300-400 行 HAL 代码
- AUDCODEC PLL 初始化 (~100 行)
- ADC/DAC 模拟路径配置 (~100 行)
- DMA 配置与回调 (~100 行)
- 音量控制 (~50 行)

### 方案 B：完整路径 — AUDPRC + AUDCODEC

完整实现，音频数据经 AUDPRC 处理后到 AUDCODEC。

**优点**：
- 硬件 SRC（支持任意采样率转换）
- 硬件 10 段参数 EQ
- Mixer 可混合多路音频

**缺点**：
- 配置复杂，寄存器多（AUDPRC 78 + AUDCODEC 47）
- AUDPRC 的 SRC SINC 滤波器配置需要精确计算

**工作量**：~600-800 行 HAL 代码

### 方案 C：仅播放 Demo（最小验证）

只做 DAC 播放，不做 ADC 录音。播放内置 WAV 数据或生成正弦波。

**优点**：
- 最快验证硬件通路是否可用
- 可以先不关心 MICBIAS/ADC 的复杂时序

**工作量**：~200 行 demo + 方案 A 的 DAC 部分

## 5. 风险与挑战

### 高风险

| 风险 | 说明 | 缓解措施 |
|------|------|---------|
| Audio PLL 校准 | VCO 二分搜索算法复杂，校准失败则无时钟 | 先用 XTAL 48MHz 直接分频，跳过 PLL |
| 模拟上电时序 | DAC/ADC 有严格的 us/ms 级时序要求 | 严格按 C SDK 顺序实现 |
| LPSYS_RCC 访问 | AUDCODEC 模拟寄存器属于 LP 域，可能需要跨域访问 | 检查 PAC 中是否有 LPSYS_RCC 定义 |

### 中风险

| 风险 | 说明 |
|------|------|
| DMA 双缓冲 | 当前 HAL DMA 是否支持循环模式需要确认 |
| Class-D PA 使能 | 外部 PA 的使能方式取决于板子设计（GPIO? I2C?），需要确认 |
| 音频质量 | 首次调通可能有底噪/失真，需要调整增益和 DC offset |

### 低风险

| 风险 | 说明 |
|------|------|
| PAC 寄存器覆盖 | SVD 生成的 PAC 已完整覆盖所有寄存器 |
| 中断处理 | 中断号已定义，embassy 模式可直接用 |

## 6. 建议的实施路线

```
Phase 1: 验证 (1-2天)
├── 确认 LPSYS_RCC / PMUC 寄存器可访问性
├── 写一个最小 demo：使能 PLL + DAC 输出正弦波
├── 用示波器或耳机确认 DAC 有输出
└── 确认 Class-D PA 使能方式

Phase 2: 播放驱动 (2-3天)
├── 实现 AUDCODEC PLL + DAC 初始化
├── 实现 DMA 循环缓冲播放
├── 播放内置 PCM 数据（如 1kHz 正弦波）
└── 音量控制

Phase 3: 录音驱动 (1-2天)
├── 实现 AUDCODEC ADC + MICBIAS 初始化
├── 实现 DMA 循环缓冲录音
└── 录音回放验证 (loopback)

Phase 4: HAL 抽象 (2-3天)
├── 提取为 sifli-hal 模块 (audcodec.rs)
├── 实现 embedded-hal 或自定义 trait
└── 支持配置采样率/位深/通道数
```

## 7. 前置确认项

在开始实现前需要确认：

1. **LPSYS_RCC 访问**：PAC 中是否有 `LPSYS_RCC` 定义？AUDCODEC 模拟部分的时钟门控在 LP 域
2. **PMUC.HXT_CR1**：PAC 中是否有 PMU 寄存器定义？需要使能音频缓冲
3. **DMA 循环模式**：当前 `sifli-hal` 的 DMA 驱动是否支持 circular mode？
4. **Class-D PA 连接**：板子上 PA 是 GPIO 使能还是 I2C 控制？哪个引脚？
5. **MEMS MIC 连接**：MIC 是否直连 AUDCODEC 模拟输入？是否需要外部偏置电阻？
