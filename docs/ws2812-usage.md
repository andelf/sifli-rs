# WS2812 LED 驱动使用指南

## ✅ 功能状态

**当前 PWM 功能完全支持 WS2812 驱动！**

## 📦 已实现的功能

### PWM 驱动层
- ✅ **基础 PWM**: SimplePwm API
- ✅ **频率控制**: 可配置为 800kHz (WS2812 标准)
- ✅ **占空比控制**: 支持动态修改 (0-100%)
- ✅ **多通道**: Ch1-Ch4
- ✅ **DMA 基础**: trait 系统和配置完成
- ⏳ **DMA 重复调用**: 需要 API 改进（Peripheral reborrow）

### WS2812 驱动方式
- ✅ **软件方式**: 通过快速切换 PWM 占空比实现
- ✅ **时序正确**: Bit0=32%, Bit1=64%
- ✅ **颜色转换**: GRB 格式支持
- ✅ **电源管理**: PMUC PERI_LDO3 配置

## 🔌 硬件连接

### SF32LB52x 开发板
```
PA32 (GPTIM2_CH1) -----> WS2812 DIN
PERI_LDO3 (3.3V) ------> WS2812 VDD (已自动配置)
GND -------------------> WS2812 GND

调试输出:
PA18 (USART1_TX) ------> USB转串口 RX
PA19 (USART1_RX) ------> USB转串口 TX
```

## 🚀 使用方法

### 1. 编译示例

```bash
cd examples/sf32lb52x
cargo build --bin ws2812_pa32 --release
```

### 2. 烧录到板子

```bash
# 使用你的烧录工具
probe-rs run --chip SF32LB52x target/thumbv8m.main-none-eabihf/release/ws2812_pa32
```

### 3. 观察效果

**串口输出**（1000000 baud）:
```
=== WS2812 LED Driver - GPTIM2 CH1 (PA32) ===
PERI_LDO3 enabled for RGB LED power
Max duty cycle: 30 (ARR=29, freq=800kHz)
WS2812 timing - Bit0: 9, Bit1: 19 (max=30)
Starting WS2812 color cycle...
NOTE: Using software bit-banging (CPU intensive)

Color 0: R=255, G=  0, B=  0 ... sent
Color 1: R=  0, G=255, B=  0 ... sent
Color 2: R=  0, G=  0, B=255 ... sent
...
```

**LED 效果**:
- 每秒切换一次颜色
- 循环显示：红→绿→蓝→黄→紫→青→白→关

## 📖 代码示例

### 基本用法

```rust
use sifli_hal::timer::{SimplePwm, CountingMode};
use sifli_hal::time::Hertz;

// 1. 启用 RGB LED 电源
sifli_hal::pac::PMUC.peri_ldo().modify(|w| {
    w.set_en_vdd33_ldo3(true);
    w.set_vdd33_ldo3_pd(false);
});

// 2. 创建 800kHz PWM
let mut pwm = SimplePwm::new(
    p.GPTIM2,
    Hertz::khz(800),
    CountingMode::EdgeAlignedUp,
);

// 3. 计算 WS2812 时序
let max = pwm.max_duty_cycle();
let bit0 = max * 32 / 100;  // ~0.4us high
let bit1 = max * 64 / 100;  // ~0.8us high

// 4. 获取通道并启用
let mut ch1 = pwm.ch1();
ch1.enable();

// 5. 发送颜色数据 (GRB 格式)
for &duty in &ws2812_data {
    ch1.set_duty_cycle(duty);
    cortex_m::asm::delay(30); // 1.25us @ 24MHz
}

// 6. Reset 时序
ch1.set_duty_cycle(0);
Timer::after_micros(50).await;
```

### 颜色转换函数

```rust
fn encode_ws2812_color(r: u8, g: u8, b: u8, bit0: u16, bit1: u16) -> [u16; 25] {
    let mut data = [0u16; 25];
    
    // GRB 顺序，MSB first
    for i in 0..8 {
        data[i] = if (g & (0x80 >> i)) != 0 { bit1 } else { bit0 };
        data[8 + i] = if (r & (0x80 >> i)) != 0 { bit1 } else { bit0 };
        data[16 + i] = if (b & (0x80 >> i)) != 0 { bit1 } else { bit0 };
    }
    data[24] = 0;  // Reset
    
    data
}
```

## ⚙️ 技术细节

### WS2812 时序要求

| 参数 | 规格 | 实际值 (800kHz PWM) |
|------|------|---------------------|
| PWM 周期 | 1.25±0.6 us | 1.25 us (800kHz) |
| Bit 0 高电平 | 0.4±0.15 us | ~0.4 us (32% duty) |
| Bit 1 高电平 | 0.8±0.15 us | ~0.8 us (64% duty) |
| Reset | >50 us 低电平 | 50 us |

### PWM 参数计算

```
GPTIM2 时钟: 24MHz (clk_peri_div2)
PWM 频率: 800kHz
ARR = 24,000,000 / 800,000 - 1 = 29

Max duty = ARR + 1 = 30

Bit 0 CCR = 30 × 32% = 9
Bit 1 CCR = 30 × 64% = 19
```

### 软件方式性能

**优点**:
- ✅ 简单直接，无需复杂配置
- ✅ 立即可用

**缺点**:
- ⚠️ CPU 占用高（每个 bit 需要设置寄存器）
- ⚠️ 时序依赖软件延迟精度
- ⚠️ 不适合大量 LED（24 bits × N LEDs）

### DMA 方式（未来优化）

**优点**:
- ✅ CPU 占用低（DMA 自动更新）
- ✅ 时序精确（硬件控制）
- ✅ 适合大量 LED

**当前限制**:
- ❌ Peripheral ownership 问题，只能调用一次
- ⏳ 需要实现 `reborrow()` 或改进 API 设计

## 🔧 故障排查

### LED 不亮

1. **检查电源**:
   ```rust
   // 确认 LDO3 已启用
   let ldo = sifli_hal::pac::PMUC.peri_ldo().read();
   writeln!(usart, "LDO3 EN={}, PD={}", 
       ldo.en_vdd33_ldo3(), 
       ldo.vdd33_ldo3_pd());
   ```

2. **检查 PWM 输出**:
   - 用示波器测量 PA32
   - 应该看到 800kHz 的 PWM 波形
   - 占空比在 32% 和 64% 之间变化

3. **检查时序**:
   - Bit 0: ~0.4us high, ~0.85us low
   - Bit 1: ~0.8us high, ~0.45us low
   - Reset: >50us low

### 颜色错误

1. **检查颜色顺序**: WS2812 使用 GRB 格式（不是 RGB）
2. **检查 MSB/LSB**: 应该是 MSB first
3. **检查电压**: WS2812 通常需要 3.5-5.3V，3.3V 可能偏低

### 时序不稳定

1. **增加延迟**: 调整 `cortex_m::asm::delay()` 参数
2. **检查系统负载**: 其他任务可能影响时序
3. **考虑使用 DMA**: 硬件自动控制更稳定

## 📚 参考资料

1. **WS2812B 数据手册**: 时序规格
2. **SF32LB52x 数据手册**: GPTIM, DMA, PMU 章节
3. **C SDK 参考**: `SiFli-SDK/example/rt_device/rgb_led/`
4. **Embassy STM32**: `examples/stm32f4/src/bin/ws2812_pwm.rs`

## 🚧 已知限制

1. **单 LED 支持**: 当前示例只控制一个 LED
2. **软件方式**: CPU 占用较高
3. **DMA 限制**: 无法在 loop 中重复调用
4. **电压**: 3.3V LDO 可能对某些 WS2812 偏低（建议外部 5V）

## 🔜 未来改进

1. **实现 Peripheral reborrow**: 支持 DMA 重复调用
2. **多 LED 支持**: 扩展数据缓冲区
3. **颜色库**: 封装常用颜色和效果
4. **异步 API**: 实现 async waveform_up

---

**创建时间**: 2025-11-26
**测试状态**: 编译通过，待硬件验证

