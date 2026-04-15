# PWM API 对比：embassy-stm32 vs sifli-hal

## 📊 **API 功能对比表**

### SimplePwm 主结构

| 功能 | embassy-stm32 | sifli-hal | 状态 |
|------|---------------|-----------|------|
| `new()` | ✅ | ✅ | 完全兼容 |
| `channel()` | ✅ | ✅ | 完全兼容 |
| `ch1/2/3/4()` | ✅ | ✅ | 完全兼容 |
| `split()` | ✅ | ❌ | 缺失 |
| `set_frequency()` | ✅ | ✅ | 完全兼容 |
| `max_duty_cycle()` | ✅ | ✅ | 完全兼容 |
| **`waveform_up()`** | ✅ async | ✅ blocking | **部分兼容** |
| `waveform_up_multi_channel()` | ✅ | ❌ | 缺失 |
| `waveform()` (CCx DMA) | ✅ | ❌ | 缺失 |

### SimplePwmChannel

| 功能 | embassy-stm32 | sifli-hal | 状态 |
|------|---------------|-----------|------|
| `enable()` | ✅ | ✅ | 完全兼容 |
| `disable()` | ✅ | ✅ | 完全兼容 |
| `is_enabled()` | ✅ | ❌ | 缺失 |
| `max_duty_cycle()` | ✅ | ✅ | 完全兼容 |
| `set_duty_cycle()` | ✅ | ✅ | 完全兼容 |
| `get/current_duty_cycle()` | ✅ | ✅ | 完全兼容 |
| `set_duty_cycle_fully_off/on()` | ✅ | ❌ | 缺失 |
| `set_duty_cycle_fraction()` | ✅ | ❌ | 缺失 |
| `set_duty_cycle_percent()` | ✅ | ✅ | 完全兼容 |
| `set_polarity()` | ✅ | ❌ | 缺失 |
| `set_output_compare_mode()` | ✅ | ❌ | 缺失 |

### PwmPin

| 功能 | embassy-stm32 | sifli-hal | 状态 |
|------|---------------|-----------|------|
| `new()` | ✅ | ✅ | 完全兼容 |
| `new_with_config()` | ✅ | ❌ | 缺失 |
| 自动 GPIO 配置 | ✅ | ✅ | 完全兼容 |
| **自动 PINR 配置** | ❌ N/A | ✅ | **SiFli 增强** |

---

## 🎯 **WS2812 相关 API**

### embassy-stm32 的实现

```rust
// 使用 Update DMA（推荐）
pwm.waveform_up(dma, channel, duty).await;

// 或使用 CCx DMA
pwm.waveform(dma, duty).await;
```

### sifli-hal 的实现

```rust
// 当前：blocking 版本
pwm.waveform_up_blocking(dma, channel, duty);
// 问题：只能调用一次（Peripheral ownership）

// 推荐：Update 同步方式
let gptim2 = sifli_hal::pac::GPTIM2;
for &duty in &ws2812_data {
    gptim2.ccr(0).write(|w| w.set_ccr(duty));
    gptim2.sr().modify(|w| w.set_uif(false));
    while !gptim2.sr().read().uif() {}
}
```

---

## 🔴 **当前 WS2812 问题分析**

### 颜色不准确的可能原因

#### 1. **软件同步时序误差**
```
Update 标志轮询：
  gptim2.sr().modify()   ← 3-5 cycles
  while !read().uif() {} ← 5-10 cycles
  写CCR                   ← 3-5 cycles
  
总延迟：10-20 cycles @ 240MHz = 40-80ns
但 PWM 周期只有 1.25us = 1250ns
误差：3-6% → 累积后颜色偏移！
```

#### 2. **Preload 和 Update 事件的时序**
```
问题：CCR 更新何时生效？

当前代码：
  写 CCR → 等 Update → 下一个 CCR
  
正确应该：
  等 Update → 写 CCR（立即生效下个周期）
```

#### 3. **第一个 bit 的时序**
```
可能问题：第一个 bit 的 CCR 何时加载？
需要在启动前预加载第一个值
```

---

## 🔧 **改进方案**

### 方案 1: 优化 Update 同步逻辑

```rust
// 改进版：先等 Update，再写 CCR
cortex_m::interrupt::free(|_| {
    for &duty in &ws2812_data {
        // 先等待 Update（确保当前周期完成）
        gptim2.sr().modify(|w| w.set_uif(false));
        while !gptim2.sr().read().uif() {}
        
        // 再写下一个占空比（立即生效）
        gptim2.ccr(0).write(|w| w.set_ccr(duty));
    }
});
```

### 方案 2: 使用 DMA（完美方案）

**关键优势**：
- 硬件自动更新，零延迟
- 不受软件执行时间影响
- 时序完美

**需要修复**：
```rust
// 问题：Peripheral 被移动
pwm.waveform_up_blocking(dma, ...);  // dma 被消耗

// 解决：使用可变引用
pub fn waveform_up_blocking(
    &mut self,
    dma: &mut impl Peripheral<P = impl super::UpDma<T>>, // ← 引用
    channel: Channel,
    duty: &[u16],
) { ... }
```

---

## 📋 **缺失 API 实现优先级**

### 高优先级（影响 WS2812）
1. ✅ **DMA 重复调用支持** - 解决根本问题
2. ⏳ `waveform()` (CCx DMA) - 备选方案

### 中优先级（便利功能）
3. ⏳ `is_enabled()` - 查询状态
4. ⏳ `set_duty_cycle_fraction()` - 分数占空比
5. ⏳ `set_duty_cycle_fully_off/on()` - 便利方法

### 低优先级（高级功能）
6. ⏳ `split()` - 独立通道
7. ⏳ `set_polarity()` - 极性控制
8. ⏳ `set_output_compare_mode()` - 模式切换

---

## 🚀 **立即改进：优化 Update 同步顺序**

让我现在就修改 ws2812_pwm_sync.rs：

```rust
// 改进前（可能有时序偏移）
for &duty in &ws2812_data {
    gptim2.ccr(0).write(...);    // 写 CCR
    gptim2.sr().modify(...);      // 清除标志
    while !sr().read().uif() {}   // 等 Update
}

// 改进后（时序更准确）
// 预加载第一个值
gptim2.ccr(0).write(|w| w.set_ccr(ws2812_data[0]));

for i in 1..ws2812_data.len() {
    // 等待当前周期完成
    gptim2.sr().modify(|w| w.set_uif(false));
    while !gptim2.sr().read().uif() {}
    
    // 立即写下一个值（在新周期开始时）
    gptim2.ccr(0).write(|w| w.set_ccr(ws2812_data[i]));
}

// 等待最后一个值输出完成
gptim2.sr().modify(|w| w.set_uif(false));
while !gptim2.sr().read().uif() {}
```

需要我实现这个改进吗？或者直接去修复 DMA reborrow 问题？🔧
