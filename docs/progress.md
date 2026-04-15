# sifli-rs HAL 实现进度

## 总览

sifli-rs 对标 SiFli C SDK (62+ HAL 驱动)，基于 embassy 异步框架实现 SF32LB52x 的 Rust HAL。

## 外设实现状态

### 已实现

| 模块 | Rust 模块 | C SDK 对标 | 完成度 | 说明 |
|------|-----------|-----------|--------|------|
| GPIO | `gpio/` | `bf0_hal_gpio` | **90%** | PA0-PA43, Input/Output/Analog, 中断, Pull 配置; 缺 pinmux 独立模块 |
| USART | `usart/` | `bf0_hal_uart` | **85%** | Blocking/Async, 环形缓冲, 多种帧格式; 流控可能不完整 |
| I2C | `i2c.rs` | `bf0_hal_i2c` | **80%** | Blocking/Async, DesignWare IP, Write/Read/WriteRead; 缺 slave 模式 |
| SPI | `spi.rs` | `bf0_hal_spi` | **60%** | Blocking only, Master only; 缺 Async, 缺 Slave 模式 |
| Timer/PWM | `timer/` | `bf0_hal_tim` | **70%** | PWM 输出, 频率/占空比控制; 缺输入捕获/编码器/高级定时器特性 |
| LCDC | `lcdc.rs` | `bf0_hal_lcdc` | **75%** | SPI 接口完整, DMA 传输, 图层管理; 缺 DBI/DSI/DPI/JDI 接口 |
| Audio DAC | `audio/dac.rs` | `bf0_hal_audcodec` (DAC) | **80%** | Blocking/Async/Stream, DMA 环形缓冲; 缺细调音量/dither |
| Audio ADC | `audio/adc.rs` | `bf0_hal_audcodec` (ADC) | **75%** | Blocking/Async/Stream; 缺细调音量/PGA 增益配置 |
| Audio PLL | `aud_pll.rs` | `bf0_hal_audcodec` (PLL) | **95%** | 双频率族, VCO 校准, 自动清理 |
| AUDPRC | `audio/mod.rs` | `bf0_hal_audprc` | **60%** | 单通道基础路由; 缺多通道/SRC/mixer |
| DMA | `dma/` | `bf0_hal_dma` | **85%** | 通道管理, 环形缓冲, Transfer 抽象; 覆盖 DMAC1 |
| ADC (通用) | `adc.rs` | `bf0_hal_adc` | **75%** | Blocking/Async, 单通道/多通道, 12/13-bit; 缺连续转换模式 |
| RNG | `rng.rs` | `bf0_hal_rng` | **85%** | Blocking/Async, 种子生成 |
| EFUSE | `efuse/` | `bf0_hal_efuse` | **70%** | UID 读取, Bank1 校准数据; 缺写入, 缺其他 bank |
| RCC | `rcc/` | `bf0_hal_rcc` | **80%** | 时钟树配置, 频率读取, 外设使能/复位; DVFS 基础支持 |
| PMU | `pmu/` | `bf0_hal_pmu` | **60%** | 电源域控制, DVFS; 缺深度睡眠/唤醒配置 |
| USB | `usb.rs` | `bf0_hal_pcd` | **65%** | MUSB 控制器, Device 模式; 缺 Host 模式 |
| LCPU/BLE | `lcpu/` | `bf0_hal_lcpu_config` | **70%** | 固件加载, 补丁安装, BLE 配置; IPC 队列通信 |
| Mailbox | `mailbox.rs` | `bf0_hal_mailbox` | **80%** | MAILBOX1/2, 异步通知, 多通道 |
| BT HCI | `bt_hci.rs` | — | **60%** | HCI 传输层; feature-gated |
| Patch | `patch.rs` | `bf0_hal_patch` | **75%** | 硬件/软件补丁, 32 通道 |
| SYSCFG | `syscfg.rs` | — | **90%** | 芯片 ID 解析 |

### 未实现

| 模块 | C SDK | 优先级 | 说明 |
|------|-------|--------|------|
| **I2S** | `bf0_hal_i2s` | 高 | 外接音频 Codec 的标准接口 |
| **PDM** | `bf0_hal_pdm` | 高 | MEMS 麦克风标准接口 |
| **QSPI** | `bf0_hal_qspi` | 中 | 外部 Flash 访问 (bootloader 已初始化 XIP) |
| **PSRAM** | `bf0_hal_psram` | 低 | bootloader 已初始化, 直接内存映射访问 |
| **SD/MMC** | `bf0_hal_sdhci` | 中 | SD 卡存储 |
| **RTC** | `bf0_hal_rtc` | 中 | 实时时钟, 闹钟, 低功耗唤醒 |
| **LPTIM** | `bf0_hal_lptim` | 中 | 低功耗定时器 |
| **WDT** | `bf0_hal_wdt` | 中 | 看门狗 |
| **AES** | `bf0_hal_aes` | 低 | 硬件加密加速 |
| **MPI** | `bf0_hal_mpi` | 低 | RSA/ECC 大数运算 |
| **FFT** | `bf0_hal_fft` | 低 | 硬件 FFT 加速 (音频频谱分析可用) |
| **NN Acc** | `bf0_hal_nn_acc` | 低 | 神经网络加速器 |
| **DSI** | `bf0_hal_dsi` | 低 | MIPI DSI 显示接口 |
| **SDADC** | `bf0_hal_sdadc` | 低 | Sigma-Delta ADC |
| **TSEN** | `bf0_hal_tsen` | 低 | 温度传感器 |
| **LPCOMP** | `bf0_hal_lpcomp` | 低 | 低功耗比较器 |
| **CRC** | `bf0_hal_crc` | 低 | 硬件 CRC 计算 |
| **EZIP** | `bf0_hal_ezip` | 低 | 压缩/解压加速 |
| **EPIC** | `bf0_hal_epic` | 低 | 2D 图形加速 |
| **PTC** | `bf0_hal_ptc` | 低 | 触摸控制器 |

## 整体完成度

```
已实现外设:  21 / 42+  (~50%)
核心外设:    GPIO, UART, I2C, SPI, Timer, DMA, RCC — 全部已实现
音频子系统:  DAC/ADC 可用, 缺 I2S/PDM
显示子系统:  LCDC SPI 可用, 缺 DSI/EPIC
BLE 子系统:  LCPU 启动 + HCI 传输基本可用
存储子系统:  未实现 (QSPI/SD)
安全子系统:  仅 RNG, 缺 AES/MPI
```

## 架构优势 (vs C SDK)

- **Async 全覆盖**: UART, I2C, ADC, Audio, DMA 均支持 async/await
- **类型安全**: 外设单例, 生命周期绑定, Mode trait (Blocking/Async)
- **自动资源管理**: Drop trait 自动释放外设, 防止泄露
- **embassy 生态**: 与 embassy-executor/time/sync 无缝集成
- **D-Cache 透明**: DMA 操作自动处理 cache 一致性
- **embedded-hal 兼容**: 实现 embedded-hal 0.2 + 1.0 traits

## 建议开发优先级

### P0 — 完善已有模块
1. SPI async 模式 + DMA
2. Audio fine volume (0.5dB 步进)
3. Timer 输入捕获

### P1 — 高价值新模块
4. I2S 驱动 (外接音频 Codec)
5. PDM 驱动 (MEMS 麦克风)
6. RTC (低功耗应用必需)
7. WDT (产品化必需)

### P2 — 中等价值
8. QSPI (外部 Flash 读写, 非 XIP)
9. SD/MMC (数据存储)
10. LPTIM (低功耗定时)

### P3 — 按需实现
11. AES/MPI (安全场景)
12. FFT (音频频谱)
13. DSI (MIPI 显示)
14. EPIC (2D 图形加速)
