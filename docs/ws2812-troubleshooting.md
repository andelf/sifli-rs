# WS2812 故障排查指南

## 🔴 症状：白色闪动/不规律闪烁

### 可能原因分析

#### 1. **时序问题**（最可能）
- ✅ PWM 频率正确 (800kHz)
- ❌ **软件延迟不准确**
- ❌ bit 位时间不是精确的 1.25us

#### 2. **颜色编码错误**
- ❌ GRB 顺序错误
- ❌ MSB/LSB 顺序错误  
- ❌ bit1/bit0 占空比反了

#### 3. **硬件问题**
- ❌ 电压不足（3.3V vs 5V）
- ❌ 连接问题

---

## 🔬 **验证步骤**

### Step 1: 运行测试程序

```bash
cargo run --bin ws2812_test --release
```

**观察每个颜色**：
- BLACK (0,0,0): LED 应该关闭
- RED (255,0,0): 红色
- GREEN (0,255,0): 绿色  
- BLUE (0,0,255): 蓝色

**如果都显示白色或随机颜色 → 时序问题！**

### Step 2: 检查 UART 输出

```
SYSCLK: ??????? Hz           ← 记录这个值
GPTIM2 Clock: 24000000 Hz
Delay cycles: ??? (for 1.25us) ← 记录这个值

Testing: RED (R=255, G=0, B=0)
  GRB bits: 00000000 11111111 00000000  ← 检查是否正确
```

**计算是否正确**：
```
SYSCLK = 96 MHz → delay = 96 * 1.25 = 120 cycles
SYSCLK = 48 MHz → delay = 48 * 1.25 = 60 cycles
SYSCLK = 24 MHz → delay = 24 * 1.25 = 30 cycles
```

### Step 3: 示波器验证（最准确）

在 PA32 上测量：

**测试模式 1: 发送全0（BLACK）**
- 应该看到：24 个低脉冲（32% duty）
- 每个脉冲：~0.4us high, ~0.85us low
- 总时长：24 × 1.25us = 30us

**测试模式 2: 发送全1（WHITE）**  
- 应该看到：24 个高脉冲（64% duty）
- 每个脉冲：~0.8us high, ~0.45us low
- 总时长：24 × 1.25us = 30us

**测试模式 3: 发送 0xAA (10101010)**
- 应该看到：交替的高低脉冲
- 验证 bit1 和 bit0 是否正确

---

## 🔧 **常见问题修复**

### 问题 1: SYSCLK 与延迟不匹配

**症状**: 白色闪动，颜色随机

**解决**:
```rust
// 方法 1: 手动调整延迟
cortex_m::asm::delay(60);   // 试试不同的值: 30, 60, 90, 120

// 方法 2: 完全不延迟，让 PWM 自由运行
for &duty in &ws2812_data {
    ch1.set_duty_cycle(duty);
    // 移除 delay，依靠寄存器写入时间
}
```

### 问题 2: 颜色编码错误

**验证编码**：
```
RED (255, 0, 0) → GRB:
  G = 0x00 = 00000000  ← bits 0-7
  R = 0xFF = 11111111  ← bits 8-15
  B = 0x00 = 00000000  ← bits 16-23

期望输出: 00000000 11111111 00000000
```

**如果输出不对**：
- 检查 MSB/LSB 顺序
- 检查 bit1/bit0 是否反了

### 问题 3: 软件延迟根本不靠谱

**根本问题**：
```rust
ch1.set_duty_cycle(duty);  // 这个函数执行需要时间！
cortex_m::asm::delay(30);  // 延迟可能不够或太多
```

**真正的解决方案**：
```rust
// 方法 1: 轮询 Timer Update 标志（精确！）
for &duty in &ws2812_data {
    ch1.set_duty_cycle(duty);
    
    // 等待一个 PWM 周期完成
    let gptim2 = sifli_hal::pac::GPTIM2;
    gptim2.sr().modify(|w| w.set_uif(false));  // 清除标志
    while !gptim2.sr().read().uif() {}          // 等待 update
}

// 方法 2: 使用 DMA（最佳）
pwm.waveform_up_blocking(dma, Channel::Ch1, &ws2812_data);
```

---

## 🎯 **立即测试方案**

### 快速验证 1: 移除延迟

```rust
// 尝试完全不延迟
for &duty in &ws2812_data {
    ch1.set_duty_cycle(duty);
    // 无延迟，寄存器写入时间可能刚好
}
```

### 快速验证 2: 尝试不同延迟值

```rust
// 如果 SYSCLK = 96MHz
cortex_m::asm::delay(60);   // 试试一半
cortex_m::asm::delay(90);   // 试试 3/4
cortex_m::asm::delay(150);  // 试试 1.5倍
```

### 快速验证 3: 测试固定颜色

修改 ws2812_pa32.rs，只发送一个颜色：
```rust
// 只测试纯红色
let color = Color { r: 255, g: 0, b: 0 };
loop {
    // ... 发送 color
    Timer::after_millis(100).await;  // 10Hz 刷新
}
```

观察 LED：
- 如果一直是红色 → 时序OK，颜色编码OK
- 如果一直是绿色 → 颜色通道可能错了
- 如果随机闪 → 时序不对

---

## 📊 **调试优先级**

### 高优先级
1. ✅ 运行 `ws2812_test.rs` 观察单色测试
2. ✅ 用示波器测量 PA32 实际波形
3. ✅ 检查 SYSCLK 实际值

### 中优先级
4. ⏳ 尝试不同的延迟值
5. ⏳ 验证颜色编码（bit 打印）

### 低优先级
6. ⏳ 实现 Timer Update 标志轮询
7. ⏳ 修复 DMA 重复调用问题

---

## 💡 **我的建议**

### 立即尝试（2分钟）

修改 ws2812_pa32.rs 中的延迟：
```rust
// 尝试完全不延迟
cortex_m::asm::delay(0);  // 或注释掉这行
```

如果还是闪烁，说明 `set_duty_cycle()` 本身的执行时间就不对。

### 终极解决方案（30分钟）

实现基于 Timer Update 标志的同步：
```rust
for &duty in &ws2812_data {
    // 设置占空比
    sifli_hal::pac::GPTIM2.ccr(0).write(|w| w.set_ccr(duty));
    
    // 清除并等待 Update 标志
    sifli_hal::pac::GPTIM2.sr().modify(|w| w.set_uif(false));
    while !sifli_hal::pac::GPTIM2.sr().read().uif() {}
}
```

这样就能保证**每个 bit 正好一个 PWM 周期**！

---

## 🚀 **现在开始验证**

1. **先运行 `ws2812_test`**，告诉我每个颜色的效果
2. **检查 UART 输出**，看 SYSCLK 和 delay_cycles 的值
3. **用示波器测**最后的白色循环阶段

根据结果我们再调整！🔍
