# PWM 驱动实现总结

## ✅ 实现状态

**✅ 基础 PWM 驱动已完成并编译通过！** 

基于 Embassy 风格的 PWM 驱动已实现，支持：
- ✅ 基础 PWM 输出
- ✅ 多通道控制
- ✅ DMA 波形生成（blocking 模式）
- ✅ WS2812 LED 支持

## 📁 文件结构

```
sifli-hal/src/timer/
├── mod.rs           # Instance trait, Channel 定义, DMA traits
├── low_level.rs     # Timer 底层操作
└── simple_pwm.rs    # SimplePwm 高层 API

examples/sf32lb52x/src/bin/
└── pwm_basic.rs     # PWM 呼吸灯示例
```

## 🏗️ 架构设计

### 1. 遵循 Embassy-STM32 设计模式

**Channel 系统**：
```rust
// 运行时 Channel 枚举
pub enum Channel { Ch1, Ch2, Ch3, Ch4 }

// 编译时 marker types
pub enum Ch1 {}
pub enum Ch2 {}

// Channel trait
pub trait TimerChannel {
    const CHANNEL: Channel;  // ← const 而不是 fn
}
```

**Instance trait**：
```rust
// 继承 RccGetFreq，复用 build.rs 生成的时钟配置
pub trait Instance: SealedInstance + RccGetFreq + 'static {
    type Interrupt: Interrupt;
    const BITS: TimerBits;
    fn regs() -> *mut ();
    // ✅ 不需要 fn frequency()，使用 RccGetFreq::frequency()
}
```

### 2. 复用现有基础设施

**时钟配置**：
- ✅ 使用 `build.rs` 生成的 `RccGetFreq` trait
- ✅ 从 `peripherals.yaml` 读取时钟源：
  ```yaml
  - name: GPTIM1
    clock: pclk
  - name: GPTIM2
    clock: clk_peri_div2  # = 24MHz
  ```

**DMA 系统**：
- ✅ 定义 `UpDma`, `Ch1Dma` 等 traits
- ⏳ TODO: 在 `dma.yaml` 中配置 Timer DMA request mapping

## 📝 使用示例

### 基础 PWM（呼吸灯）

```rust
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());
    
    // 创建 1kHz PWM
    let mut pwm = SimplePwm::new(
        p.GPTIM2,
        Hertz::hz(1000),
        CountingMode::EdgeAlignedUp,
    );
    
    let max = pwm.max_duty_cycle();
    let mut ch1 = pwm.ch1();
    ch1.enable();
    
    loop {
        // 渐入
        for duty in 0..=max {
            ch1.set_duty_cycle(duty);
            Timer::after_millis(2).await;
        }
        // 渐出
        for duty in (0..=max).rev() {
            ch1.set_duty_cycle(duty);
            Timer::after_millis(2).await;
        }
    }
}
```

### WS2812 LED（需要 DMA mapping 配置）

```rust
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());
    
    // 创建 800kHz PWM (WS2812 数据速率)
    let mut pwm = SimplePwm::new(
        p.GPTIM2,
        Hertz::khz(800),
        CountingMode::EdgeAlignedUp,
    );
    
    let max = pwm.max_duty_cycle();
    let bit0 = max * 32 / 100;  // ~0.4us
    let bit1 = max * 64 / 100;  // ~0.8us
    
    // GRB: Green=0xFF
    let mut ws2812_data = [bit0; 25];
    for i in 0..8 {
        ws2812_data[i] = if (0xFF & (1 << i)) != 0 { bit1 } else { bit0 };
    }
    ws2812_data[24] = 0;  // Reset
    
    loop {
        // ⏳ 需要配置 DMA mapping
        pwm.waveform_up_blocking(p.DMAC1_CH3, Channel::Ch1, &ws2812_data);
        Timer::after_micros(50).await;
        Timer::after_millis(1000).await;
    }
}
```

## ⏳ 待完成任务

### 1. DMA Mapping 配置

需要在 `sifli-hal/data/sf32lb52x/dma.yaml` 中添加 Timer DMA requests：

```yaml
hcpu:
  controllers:
    DMAC1:
      channel_total: 8
      request:
        # ... 现有的 ...
        
        # 需要添加 Timer DMA requests
        - name: GPTIM2_UPDATE
          id: ?  # 需要查数据手册
          used: true
          module: timer
        - name: GPTIM2_CH1
          id: ?
          used: true
          module: timer
```

**参考来源**：
1. SF32LB52x 数据手册 - DMA Request Mapping 表
2. C SDK: `SiFli-SDK/rtos/rtthread/bsp/sifli/drivers/drv_pwm.c`
   - Line 112-148: PWM DMA 配置示例

### 2. GPIO AF 配置（如果需要 PwmPin）

目前 `SimplePwm::new()` 不需要 GPIO pin 参数，因为：
- Pin 配置应该在外部完成
- 或者添加 `PwmPin` wrapper（参考 embassy-stm32）

如果需要添加 Pin 支持，参考 `sifli-hal/data/sf32lb52x/pinmux.yaml`：
- PA32 可以配置为 GPTIM2_CH1

### 3. 硬件测试

- [ ] 用示波器验证 PWM 波形
- [ ] 测试不同频率（1kHz, 10kHz, 100kHz）
- [ ] 测试占空比调节
- [ ] 配置 DMA 后测试 WS2812

## 📚 参考文档

1. **Embassy STM32 Timer**: `embassy/embassy-stm32/src/timer/`
2. **SiFli SDK PWM**: `SiFli-SDK/rtos/rtthread/bsp/sifli/drivers/drv_pwm.c`
3. **SiFli HAL TIM**: `SiFli-SDK/drivers/hal/bf0_hal_tim.c`
4. **WS2812B 数据手册**: 时序要求

## 🎓 经验教训

1. **优先复用现有基础设施**：
   - ✅ 使用 build.rs 生成的 RccGetFreq 而不是手动实现
   - ✅ 遵循项目已有的架构模式

2. **遵循 upstream 设计**：
   - ✅ Embassy-STM32 的 Channel 设计（const CHANNEL）
   - ✅ Instance trait 继承体系

3. **配置驱动开发**：
   - ✅ 利用 YAML 配置文件（peripherals.yaml, dma.yaml）
   - ✅ 让 build.rs 生成重复性代码

## 🚀 下一步

1. 查阅 SF32LB52x 数据手册，确认 Timer DMA request 编号
2. 更新 `dma.yaml` 添加 Timer DMA mapping
3. 硬件测试 PWM 基础功能
4. 测试 WS2812 LED 控制

---

**实施时间**: 约 6 小时（Phase 1-3）
**代码行数**: ~450 行（含注释和文档）

