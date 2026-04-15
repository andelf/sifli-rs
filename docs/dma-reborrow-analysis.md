# DMA Reborrow 分析与实现

## 🔍 **当前问题**

### waveform_up_blocking 只能调用一次

```rust
// ❌ 当前实现
pub fn waveform_up_blocking(
    &mut self,
    dma: impl Peripheral<P = impl super::UpDma<T>>,  // ← impl 会移动
    channel: Channel,
    duty: &[u16],
) {
    into_ref!(dma);  // ← dma 被消耗，无法再次使用
    // ...
}

// ❌ 使用场景
loop {
    pwm.waveform_up_blocking(p.DMAC1_CH1, ...);  // OK
    pwm.waveform_up_blocking(p.DMAC1_CH1, ...);  // Error: moved
}
```

---

## ✅ **解决方案对比**

### 方案 1: 使用 PeripheralRef + reborrow（embassy 方式）

```rust
// ChannelAndRequest 的实现（参考）
pub struct ChannelAndRequest<'d> {
    pub channel: PeripheralRef<'d, AnyChannel>,
    pub request: Request,
}

impl ChannelAndRequest {
    pub unsafe fn write<'a>(
        &'a mut self,
        buf: &'a [W],
        peri_addr: *mut W,
        options: TransferOptions,
    ) -> Transfer<'a> {
        Transfer::new_write(
            self.channel.reborrow(),  // ← reborrow! 可以重复使用
            self.request,
            buf,
            peri_addr,
            options
        )
    }
}
```

**应用到 SimplePwm**：
```rust
// 方案 1a: 内部保存 DMA channel
pub struct SimplePwm<'d, T: GptimInstance> {
    inner: Timer<'d, T>,
    dma_ch: Option<ChannelAndRequest<'d>>,  // ← 保存 DMA
}

impl SimplePwm {
    pub fn new_with_dma(
        tim: ...,
        dma: impl Peripheral<P = impl UpDma<T>> + 'd,
        ...
    ) -> Self {
        into_ref!(dma);
        let dma_req = dma.request();
        
        Self {
            inner: Timer::new(tim),
            dma_ch: Some(ChannelAndRequest {
                channel: dma.map_into(),
                request: dma_req,
            }),
        }
    }
    
    pub fn waveform_up_blocking(&mut self, channel: Channel, duty: &[u16]) {
        let dma = self.dma_ch.as_mut().unwrap();
        unsafe {
            Transfer::new_write(
                dma.channel.reborrow(),  // ← 可以重复使用！
                dma.request,
                duty,
                ccr_addr,
                options
            ).blocking_wait();
        }
    }
}
```

### 方案 2: 每次传入可变引用

```rust
pub fn waveform_up_blocking(
    &mut self,
    dma: &mut PeripheralRef<'_, impl super::UpDma<T>>,  // ← 可变引用
    channel: Channel,
    duty: &[u16],
) {
    let dma_req = dma.request();
    unsafe {
        Transfer::new_write(
            dma.reborrow(),  // ← reborrow
            dma_req,
            duty,
            ccr_addr,
            options
        ).blocking_wait();
    }
}

// 使用
let mut dma = p.DMAC1_CH1.into_ref();
loop {
    pwm.waveform_up_blocking(&mut dma, ...);  // OK
    pwm.waveform_up_blocking(&mut dma, ...);  // OK
}
```

### 方案 3: 简化版 - 直接传 PeripheralRef（最简单）

```rust
pub fn waveform_up_blocking<'a, D>(
    &mut self,
    mut dma: PeripheralRef<'a, D>,
    channel: Channel,
    duty: &[u16],
) where
    D: super::UpDma<T> + 'a
{
    let dma_req = dma.request();
    unsafe {
        Transfer::new_write(
            dma.reborrow(),
            dma_req,
            duty,
            ccr_addr,
            options
        ).blocking_wait();
    }
}

// 使用
let dma_ch = p.DMAC1_CH1.into_ref();
loop {
    pwm.waveform_up_blocking(dma_ch.reborrow(), ...);  // OK
}
```

---

## 🎯 **推荐实现：方案 1（最符合 embassy 风格）**

### 优点
- ✅ DMA channel 由 SimplePwm 管理
- ✅ API 最简洁：`pwm.waveform_up_blocking(channel, duty)`
- ✅ 符合 embassy 设计模式

### 缺点
- ⚠️ 需要修改 SimplePwm 结构
- ⚠️ 有 `new()` 和 `new_with_dma()` 两个构造函数

---

## 📊 **是否可以实现？**

### ✅ **可以！理由：**

1. **PeripheralRef 有 reborrow()**
   - 从 `ChannelAndRequest::write` 可以看到
   - `self.channel.reborrow()` 可以重复调用

2. **Transfer::new_write 接受 impl Peripheral**
   - `impl Peripheral<P = impl Channel>`
   - `PeripheralRef<'a, AnyChannel>` 实现了 `Peripheral`
   - reborrow 返回的也是 `PeripheralRef`

3. **已有参考实现**
   - `ChannelAndRequest` 已经验证可行
   - USART DMA 也是类似设计

---

## 🚀 **实现步骤**

### Step 1: 修改 SimplePwm 结构（内部持有 DMA）

```rust
pub struct SimplePwm<'d, T: GptimInstance> {
    inner: Timer<'d, T>,
    update_dma: Option<ChannelAndRequest<'d>>,  // ← 新增
}
```

### Step 2: 添加 new_with_dma 构造函数

```rust
pub fn new_with_dma(
    tim: impl Peripheral<P = T> + 'd,
    ch1: Option<PwmPin<'d, T, Ch1>>,
    ...,
    dma: impl Peripheral<P = impl super::UpDma<T>> + 'd,  // ← DMA
    freq: Hertz,
    counting_mode: CountingMode,
) -> Self
```

### Step 3: 修改 waveform_up_blocking（使用内部 DMA）

```rust
pub fn waveform_up_blocking(&mut self, channel: Channel, duty: &[u16]) {
    let dma = self.update_dma.as_mut()
        .expect("waveform_up requires DMA, use new_with_dma()");
    
    unsafe {
        Transfer::new_write(
            dma.channel.reborrow(),  // ← reborrow，可重复！
            dma.request,
            duty,
            ccr_addr,
            options
        ).blocking_wait();
    }
}
```

### Step 4: WS2812 使用

```rust
// 创建时指定 DMA
let mut pwm = SimplePwm::new_with_dma(
    p.GPTIM2,
    Some(PwmPin::new(p.PA32)),
    None, None, None,
    p.DMAC1_CH1,  // ← DMA channel
    Hertz::khz(800),
    CountingMode::EdgeAlignedUp,
);

// 重复使用！
loop {
    pwm.waveform_up_blocking(Channel::Ch1, &ws2812_data);  // ✅ 可以重复
    Timer::after_millis(100).await;
}
```

---

## 📝 **结论**

✅ **waveform_up 完全可以实现！**

只需要：
1. 添加 `ChannelAndRequest` 字段到 SimplePwm
2. 使用 `channel.reborrow()` 重复调用
3. API 变更：DMA 在构造时传入

**这样就能用 DMA 完美驱动 WS2812，时序精确，CPU 占用低！**

需要我立即实现吗？🚀

