# WS2812 快速开始指南

## 🚀 **推荐使用：ws2812_pwm_sync.rs**

### 为什么选择这个版本？

✅ **Update 同步方式**
- 时序精确（硬件控制，不受 SYSCLK 影响）
- PwmPin 自动配置（FSEL, DOER, PINR）
- 代码简洁

❌ **不推荐 ws2812_pa32.rs**
- 软件延迟不准确（SYSCLK=240MHz）
- 时序不稳定

---

## 📦 **编译和运行**

```bash
cd examples/sf32lb52x

# 编译
cargo build --bin ws2812_pwm_sync --release

# 运行
cargo run --bin ws2812_pwm_sync --release
```

---

## 🔌 **硬件连接**

```
SF32LB52x 开发板:
  PA32 -----> WS2812 DIN
  GND  -----> WS2812 GND
  PERI_LDO3 (3.3V) 已自动启用

调试输出 (1Mbaud):
  PA18 (TX) -> USB串口 RX
  PA19 (RX) -> USB串口 TX
```

---

## 📝 **代码示例**

### 完整示例

```rust
use sifli_hal::timer::{SimplePwm, PwmPin, CountingMode};
use sifli_hal::time::Hertz;

// 1. 启用 RGB LED 电源
sifli_hal::pac::PMUC.peri_ldo().modify(|w| {
    w.set_en_vdd33_ldo3(true);
    w.set_vdd33_ldo3_pd(false);
});

// 2. 创建 PWM（PwmPin 自动配置 GPIO）
let mut pwm = SimplePwm::new(
    p.GPTIM2,
    Some(PwmPin::new(p.PA32)),  // ← 三个配置全自动！
    None, None, None,
    Hertz::khz(800),
    CountingMode::EdgeAlignedUp,
);

// 3. 编码颜色
let max = pwm.max_duty_cycle();
let bit0 = max * 32 / 100;  // WS2812 Bit 0
let bit1 = max * 64 / 100;  // WS2812 Bit 1

let mut ws2812_data = [0u16; 25];
// GRB format: Green, Red, Blue
for i in 0..8 {
    ws2812_data[i]      = if (g & (0x80 >> i)) != 0 { bit1 } else { bit0 };
    ws2812_data[8 + i]  = if (r & (0x80 >> i)) != 0 { bit1 } else { bit0 };
    ws2812_data[16 + i] = if (b & (0x80 >> i)) != 0 { bit1 } else { bit0 };
}
ws2812_data[24] = 0;  // Reset

// 4. 发送（Update 同步，精确！）
let gptim2 = sifli_hal::pac::GPTIM2;
gptim2.ccer().modify(|w| w.set_cce(0, true));  // 启用通道

cortex_m::interrupt::free(|_| {
    for &duty in &ws2812_data {
        gptim2.ccr(0).write(|w| w.set_ccr(duty));
        gptim2.sr().modify(|w| w.set_uif(false));
        while !gptim2.sr().read().uif() {}  // 等待一个周期
    }
});

// 5. Reset 时序
gptim2.ccr(0).write(|w| w.set_ccr(0));
Timer::after_micros(80).await;
```

---

## 🎨 **预期效果**

运行 `ws2812_pwm_sync` 应该看到：

**LED 效果**:
- 每秒切换颜色
- 顺序：红 → 绿 → 蓝 → 黄 → 紫 → 青 → 白 → 暗红 → 关闭

**UART 输出**:
```
=== WS2812 with Update Sync ===
PWM configured: max=30, bit0=9, bit1=19
Using Timer Update sync for precise timing

Color 0: R=255, G=  0, B=  0
Color 1: R=  0, G=255, B=  0
...
```

---

## 🔧 **如果还是不准确**

### 微调占空比

```rust
// 尝试不同的占空比值
let bit0 = max * 30 / 100;  // 30% instead of 32%
let bit1 = max * 65 / 100;  // 65% instead of 64%

// 或
let bit0 = max * 35 / 100;  // 35%
let bit1 = max * 70 / 100;  // 70%
```

### 增加 Reset 时间

```rust
Timer::after_micros(100).await;  // 从 80us 增加到 100us
```

### 降低亮度

```rust
// 使用较低的值测试
Color { r: 32, g: 0, b: 0 }  // 而不是 255
```

---

## 📚 **参考文档**

- `docs/pwm-final-summary.md` - 完整技术总结
- `docs/ws2812-troubleshooting.md` - 故障排查
- `timer_verify.rs` - Timer 验证工具

---

## 🎯 **总结**

✅ **PwmPin 实现完成** - 自动配置 GPIO  
✅ **Update 同步方式** - 时序精确  
✅ **ws2812_pwm_sync** - 立即可用  
⏳ **DMA 优化** - 下一步  

**现在就可以测试 WS2812 了！** 🎨

