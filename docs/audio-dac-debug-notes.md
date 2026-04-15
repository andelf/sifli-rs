# SF32LB52x Audio DAC 调试笔记

## 目标

通过 AUDPRC + AUDCODEC DAC 输出 1kHz 正弦波到 Class-D PA (PA26)。

## 数据流

```
Memory (DMA_BUF) → DMA circular → AUDPRC TX_CH0 FIFO → DAC Path (mixer/EQ/SRC)
    → AUDCODEC DAC (op_mode=0, 内部总线) → DAC1 模拟输出 → Class-D PA
```

## 当前状态

**PLL/模拟部分已正常工作**：VCO 校准 (fc_vco=8)、PLL 锁定、DAC 模拟上电均正常。
**DMA 传输已启动**：UART 输出显示所有步骤成功。
**问题**：听到的是有规律的"哒哒声"（约每秒几次），不是正弦波。

## 已尝试的方案

### 1. CPU 轮询写 FIFO (v1)
- 直接在循环中写 `TX_CH0_ENTRY` 寄存器
- **结果**：哒哒声
- **原因**：TX FIFO 只有 8 个 entry（~167us @48kHz），CPU 轮询无法保证实时性，任何延迟（UART 打印、分支预测失败）都导致 FIFO underrun

### 2. AUDCODEC APB 模式 (op_mode=1)
- 绕过 AUDPRC，直接写 AUDCODEC DAC_CH0_ENTRY
- **结果**：FIFO 填满到 8 后不再消耗，无声音
- **原因**：APB 模式可能也需要 DMA，不支持 CPU 轮询

### 3. AUDPRC FIFO 状态轮询
- 读取 `tx_ch0_cfg().fifo_cnt()` 判断 FIFO 是否有空间
- **结果**：fifo_cnt 始终 < 6，写入速度异常快
- **原因**：`fifo_cnt` (bits[7:4]) 是配置字段，不是实时 FIFO 状态

### 4. 周期精确延时
- 使用 `cortex_m::asm::delay(970)` (48MHz / 48kHz ≈ 1000 cycles)
- **结果**：板子卡死（紧密循环阻止 bootloader 响应烧录工具）
- **原因**：方向正确但实现不当，且 UART 打印干扰了时序

### 5. DMA 圆形缓冲 (当前方案)
- 使用 `WritableRingBuffer<u32>` 做 Memory→Peripheral 圆形 DMA
- DMA 数据宽度：32-bit（与 C SDK `DMA_PDATAALIGN_WORD` 一致）
- 添加了 D-Cache clean
- **结果**：仍然是哒哒声

## 已修复的 Bug

| Bug | 修复 |
|-----|------|
| `bg_cfg0()` 用 `write()` 清除复位默认值 | 改为 `modify()` |
| PLL_CFG0 多个标志合并写入，settling 不足 | 拆分为独立 `modify()` 调用 |
| VCO 校准前 settling 时间不够 (50us) | 增加到 `delay_ms(1)` |
| FIFO flush 方法名错误 | `set_dac_path_flush` / `set_adc_path_flush` |
| DMA 数据宽度 u16 (16-bit) | 改为 u32 (32-bit)，匹配 C SDK |
| D-Cache 未 clean | 添加 `SCB::clean_dcache_by_address` |

## 与 C SDK 的对比分析

### 已确认一致的部分
- DMA 控制器和通道：DMAC1_CH1 ✓
- DMA 请求号：51 (`AUDPRC_TX0_DMA_REQUEST`) ✓
- DMA 数据宽度：32-bit (WORD) ✓
- DMA 方向：Memory→Peripheral ✓
- DMA 模式：Circular ✓
- DMA 外设地址：`&AUDPRC->TX_CH0_ENTRY` ✓
- CSELR 配置逻辑：6-bit 字段 × 4 通道/寄存器 ✓
- AUDCODEC 配置：sinc_gain=0x14D, dem_mode=2, data_format=1 (16-bit) ✓

### ⚠️ 发现的关键差异（尚未修复）

#### 1. TX_CH0 使能时序不对

**C SDK 的顺序** (`HAL_AUDPRC_Transmit_DMA`):
```c
// 1. TX_CH0_CFG 初始状态：DMA_MSK=1 (masked), ENABLE 可能已设
// 2. 启动 DMA
HAL_DMA_Start_IT(hdma, src, txentry, size);
// 3. DMA 启动后才打开 DMA 请求和使能通道
*dmamask &= ~AUDPRC_TX_CH0_CFG_DMA_MSK;  // 清除 DMA mask
*dmamask |= AUDPRC_TX_CH0_CFG_ENABLE;    // 使能通道
```

**我们的顺序**（有问题）：
```rust
// 1. 先设置 TX_CH0: enable=true, dma_msk=false  ← DMA 还没启动就打开了！
audprc.tx_ch0_cfg().write(|w| {
    w.set_enable(true);
    w.set_format(false);
    w.set_dma_msk(false);  // 此时 DMA 还没开始
});
// 2. 然后才启动 DMA
ring.start();
```

**影响**：在 DMA 启动前，AUDPRC 的 strobe 可能触发从空 FIFO 读取数据，产生零值或重复值。

#### 2. WritableRingBuffer 的行为可能不符合预期

`WritableRingBuffer` 内部维护一个写游标 (write cursor)。DMA_BUF 虽然预填充了正弦波数据，但 ring buffer 认为 buffer 是空的（write cursor = 0）。

DMA 启动后，DMA 硬件从 buffer 位置 0 开始读取，而 ring buffer 的 `write()` 也从位置 0 开始写入——两者可能竞争同一区域，导致 DMA 读到半写入的数据。

**更安全的做法**：不用 `WritableRingBuffer`，直接用底层 `Transfer` 配合 `circular: true` 选项。预填充 buffer 后启动，DMA 自动循环播放，不需要运行时写入。

#### 3. DMA Priority

C SDK 设置 `DMA_PRIORITY_HIGH`，我们用 `TransferOptions::default()` 可能是 LOW 或 MEDIUM。音频对实时性要求高，低优先级可能被其他 DMA 抢占（虽然当前没有其他 DMA）。

#### 4. 16-bit 数据在 32-bit 传输中的打包格式

C SDK 注释 `// DMA transmit as 32 bits`，但对于 16-bit 单声道音频，每个 32-bit word 到底怎么打包？
- 可能是：低 16-bit = 左声道，高 16-bit = 右声道（即使单声道也需要填两份？）
- 可能是：低 16-bit = 样本，高 16-bit = 0（我们当前的做法）
- 可能是：需要符号扩展（i16 → i32），而不是零扩展

#### 5. AUDPRC 全局使能时机

我们在 DMA 启动后才 `set_enable(true)`，但 C SDK 的 `HAL_AUDPRC_Init` 里可能已经在更早阶段启用了全局使能。`__HAL_AUDPRC_ENABLE` 在 `Transmit_DMA` 中被注释掉，说明它在 Init 阶段已经设置。

## 下一步方向

### 优先级高（最可能解决问题）

1. **修正 TX_CH0 使能时序**：
   - 先配置 TX_CH0_CFG 但 `dma_msk=true`（DMA 请求屏蔽）
   - 启动 DMA circular
   - 然后才清除 `dma_msk` 并 `enable=true`

2. **用简单 circular Transfer 替代 WritableRingBuffer**：
   - 预填充 buffer 后用 `Transfer::new_write()` + `circular: true`
   - 不需要运行时 `ring.write()`，DMA 自动循环播放 buffer 内容
   - 避免 WritableRingBuffer 内部游标管理带来的竞争

3. **验证数据打包格式**：
   - 尝试将 i16 符号扩展到 i32（而非零扩展）：`buf[i] = sample as i16 as i32 as u32`
   - 尝试双声道打包：`buf[i] = (sample as u16 as u32) | ((sample as u16 as u32) << 16)`

### 优先级中

4. **添加 DMA 状态诊断**：
   - 打印 CSELR 寄存器值确认 request 映射正确
   - 打印 CCR 寄存器值确认 DMA 配置
   - 打印 CNDTR 值确认 DMA 在运行（应该在递减）
   - 打印 TX_CH0_CFG 最终值确认所有位正确

5. **检查 AUDPRC 全局使能**：确认 `cfg().set_enable(true)` 的正确时机

### 优先级低

6. **尝试 AUDCODEC 直连模式 (op_mode=1)**：
   - 绕过 AUDPRC，DMA 直接写 AUDCODEC DAC_CH0_ENTRY
   - 可排除 AUDPRC 配置问题
   - 需要 AUDCODEC 侧的 DMA 请求号

7. **检查 PLL 输出频率**：用示波器或逻辑分析仪确认 DAC 时钟是否正确为 48kHz

## 参考文件

- C SDK HAL: `/Users/oker/Elec/SF32/xiaozhi-sf32/sdk/drivers/hal/bf0_hal_audprc.c`
- C SDK HAL: `/Users/oker/Elec/SF32/xiaozhi-sf32/sdk/drivers/hal/bf0_hal_audcodec.c`
- C SDK DMA config: `/Users/oker/Elec/SF32/xiaozhi-sf32/sdk/customer/boards/include/config/sf32lb52x/dma_config.h`
- Rust demo: `/Users/oker/Elec/SF32/sifli-rs/examples/sf32lb52x/src/bin/audio_dac_test.rs`
- Rust DMA HAL: `/Users/oker/Elec/SF32/sifli-rs/sifli-hal/src/dma/dma.rs`
