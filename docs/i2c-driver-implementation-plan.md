# SiFli I2C 驱动实现计划

## 概述

基于 Embassy-STM32 的 I2C 驱动实现 SiFli SF32LB52X 的 I2C HAL 驱动。第一阶段专注于 **Blocking (阻塞)** 模式实现。

## 硬件特性

### I2C 控制器规格
- **基于 STM32 I2C v2 IP**（类似 STM32F0/F7）
- **可用实例**：I2C1, I2C2, I2C3, I2C4（HPSYS）
- **支持模式**：
  - Standard Mode (100 kHz)
  - Fast Mode (400 kHz)
  - Fast Mode Plus (1 MHz) - 需确认硬件支持
- **寻址模式**：7-bit 和 10-bit
- **传输模式**：Master、Slave、Memory（EEPROM 读写）
- **DMA 支持**：是（后续阶段）

### 时钟源
- **时钟源**：`clk_peri` (48MHz) 或 `PCLK1` (120MHz)
- **需要配置 TIMINGR 寄存器**：根据时钟频率和目标速率计算

## 实现阶段

### 阶段 1：Blocking 驱动（当前）

#### 1.1 核心结构体

```rust
// sifli-hal/src/i2c.rs

pub struct I2c<'d, T: Instance, M: Mode> {
    phantom: PhantomData<&'d mut T>,
    _mode: PhantomData<M>,
}

pub struct Config {
    /// I2C 速率（100_000, 400_000, 1_000_000）
    pub frequency: Hertz,
    /// 从地址1（Slave 模式）
    pub addr1: u16,
    /// 寻址模式
    pub addr_mode: AddressMode,
}

pub enum AddressMode {
    SevenBit,
    TenBit,
}

// Mode markers
pub struct Blocking;
pub struct Async;

pub trait Mode: Sealed {}
impl Mode for Blocking {}
impl Mode for Async {}
```

#### 1.2 构造函数

```rust
impl<'d, T: Instance> I2c<'d, T, Blocking> {
    pub fn new_blocking(
        peri: impl Peripheral<P = T> + 'd,
        scl: impl Peripheral<P = impl SclPin<T>> + 'd,
        sda: impl Peripheral<P = impl SdaPin<T>> + 'd,
        config: Config,
    ) -> Self {
        // 1. Enable I2C clock (RCC)
        T::enable_and_reset();
        
        // 2. Configure GPIO pins (AF mode)
        scl.into_ref().set_as_af(T::scl_af(), AfType::OutputOpenDrain);
        sda.into_ref().set_as_af(T::sda_af(), AfType::OutputOpenDrain);
        
        // 3. Calculate TIMINGR value
        let timingr = compute_timingr(T::frequency(), config.frequency);
        
        // 4. Configure I2C peripheral
        T::regs().cr1().modify(|w| w.set_pe(false)); // Disable first
        T::regs().timingr().write_value(timingr);
        T::regs().cr1().modify(|w| {
            w.set_pe(true);
            w.set_gcen(false); // No general call
            w.set_nostretch(false); // Clock stretching enabled
        });
        
        Self {
            phantom: PhantomData,
            _mode: PhantomData,
        }
    }
}
```

#### 1.3 Blocking 传输实现

```rust
impl<'d, T: Instance> I2c<'d, T, Blocking> {
    /// Master transmit (write)
    pub fn blocking_write(&mut self, addr: u8, bytes: &[u8]) -> Result<(), Error> {
        self.blocking_write_timeout(addr, bytes, TIMEOUT_DEFAULT)
    }
    
    pub fn blocking_write_timeout(
        &mut self, 
        addr: u8, 
        bytes: &[u8], 
        timeout: Duration
    ) -> Result<(), Error> {
        // 1. Wait for bus ready
        self.wait_not_busy(timeout)?;
        
        // 2. Generate START + Send address
        self.start_transfer(addr, bytes.len(), TransferDirection::Write, false)?;
        
        // 3. Send data bytes
        for byte in bytes {
            self.wait_txis(timeout)?;
            T::regs().txdr().write(|w| w.set_txdata(*byte));
        }
        
        // 4. Wait for transfer complete
        self.wait_tc(timeout)?;
        
        // 5. Generate STOP
        self.generate_stop();
        
        Ok(())
    }
    
    /// Master receive (read)
    pub fn blocking_read(&mut self, addr: u8, buffer: &mut [u8]) -> Result<(), Error> {
        self.blocking_read_timeout(addr, buffer, TIMEOUT_DEFAULT)
    }
    
    pub fn blocking_read_timeout(
        &mut self, 
        addr: u8, 
        buffer: &mut [u8], 
        timeout: Duration
    ) -> Result<(), Error> {
        // 1. Wait for bus ready
        self.wait_not_busy(timeout)?;
        
        // 2. Generate START + Send address
        self.start_transfer(addr, buffer.len(), TransferDirection::Read, false)?;
        
        // 3. Read data bytes
        for byte in buffer.iter_mut() {
            self.wait_rxne(timeout)?;
            *byte = T::regs().rxdr().read().rxdata();
        }
        
        // 4. Wait for transfer complete
        self.wait_tc(timeout)?;
        
        // 5. Generate STOP
        self.generate_stop();
        
        Ok(())
    }
    
    /// Write-Read (combined transaction)
    pub fn blocking_write_read(
        &mut self, 
        addr: u8, 
        bytes: &[u8], 
        buffer: &mut [u8]
    ) -> Result<(), Error> {
        // 1. Write phase (with RESTART instead of STOP)
        self.wait_not_busy(TIMEOUT_DEFAULT)?;
        self.start_transfer(addr, bytes.len(), TransferDirection::Write, true)?;
        
        for byte in bytes {
            self.wait_txis(TIMEOUT_DEFAULT)?;
            T::regs().txdr().write(|w| w.set_txdata(*byte));
        }
        
        self.wait_tcr(TIMEOUT_DEFAULT)?;
        
        // 2. Read phase (with STOP)
        self.start_transfer(addr, buffer.len(), TransferDirection::Read, false)?;
        
        for byte in buffer.iter_mut() {
            self.wait_rxne(TIMEOUT_DEFAULT)?;
            *byte = T::regs().rxdr().read().rxdata();
        }
        
        self.wait_tc(TIMEOUT_DEFAULT)?;
        self.generate_stop();
        
        Ok(())
    }
}
```

#### 1.4 辅助函数

```rust
impl<'d, T: Instance, M: Mode> I2c<'d, T, M> {
    fn wait_not_busy(&self, timeout: Duration) -> Result<(), Error> {
        let start = Instant::now();
        while T::regs().isr().read().busy() {
            if start.elapsed() > timeout {
                return Err(Error::Timeout);
            }
        }
        Ok(())
    }
    
    fn wait_txis(&self, timeout: Duration) -> Result<(), Error> {
        self.wait_flag(|isr| isr.txis(), timeout)
    }
    
    fn wait_rxne(&self, timeout: Duration) -> Result<(), Error> {
        self.wait_flag(|isr| isr.rxne(), timeout)
    }
    
    fn wait_tc(&self, timeout: Duration) -> Result<(), Error> {
        self.wait_flag(|isr| isr.tc(), timeout)
    }
    
    fn wait_tcr(&self, timeout: Duration) -> Result<(), Error> {
        self.wait_flag(|isr| isr.tcr(), timeout)
    }
    
    fn wait_flag<F>(&self, check: F, timeout: Duration) -> Result<(), Error>
    where
        F: Fn(Isr) -> bool,
    {
        let start = Instant::now();
        loop {
            let isr = T::regs().isr().read();
            
            // Check errors
            if isr.berr() { return Err(Error::Bus); }
            if isr.arlo() { return Err(Error::Arbitration); }
            if isr.nackf() { return Err(Error::Nack); }
            if isr.ovr() { return Err(Error::Overrun); }
            
            // Check desired flag
            if check(isr) {
                return Ok(());
            }
            
            // Check timeout
            if start.elapsed() > timeout {
                return Err(Error::Timeout);
            }
        }
    }
    
    fn start_transfer(
        &self,
        addr: u8,
        len: usize,
        dir: TransferDirection,
        reload: bool,
    ) -> Result<(), Error> {
        assert!(len <= 255);
        
        T::regs().cr2().modify(|w| {
            w.set_sadd((addr as u32) << 1);
            w.set_nbytes(len as u8);
            w.set_rd_wrn(dir == TransferDirection::Read);
            w.set_autoend(!reload);
            w.set_reload(reload);
            w.set_start(true);
        });
        
        Ok(())
    }
    
    fn generate_stop(&self) {
        T::regs().cr2().modify(|w| w.set_stop(true));
    }
}

enum TransferDirection {
    Write,
    Read,
}
```

#### 1.5 TIMINGR 计算

```rust
// 参考 Embassy-STM32 的实现
fn compute_timingr(i2c_clk: Hertz, freq: Hertz) -> Timingr {
    // TODO: 实现精确的 TIMINGR 计算
    // 临时方案：使用预定义的常见配置
    match (i2c_clk.0, freq.0) {
        (48_000_000, 100_000) => {
            // Standard mode @ 48MHz
            Timingr(0x10420F13) // 示例值，需从 STM32CubeMX 获取
        }
        (48_000_000, 400_000) => {
            // Fast mode @ 48MHz
            Timingr(0x00310309) // 示例值
        }
        _ => panic!("Unsupported I2C clock/frequency combination"),
    }
}
```

#### 1.6 错误类型

```rust
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error {
    Bus,
    Arbitration,
    Nack,
    Timeout,
    Crc,
    Overrun,
    ZeroLength,
}
```

#### 1.7 Trait 实现

```rust
// RCC traits
impl<T: Instance> RccEnableReset for T {
    fn rcc_enable() {
        // 根据实例设置 HPSYS_RCC.ENR1 对应位
    }
    
    fn rcc_reset() {
        // 根据实例设置 HPSYS_RCC.RSTR1 对应位
    }
}

impl<T: Instance> RccGetFreq for T {
    fn get_freq() -> Option<Hertz> {
        // 返回 clk_peri 或 PCLK1
        Some(crate::rcc::clocks().clk_peri.to_hertz()?)
    }
}

// embedded-hal traits
impl<'d, T: Instance> embedded_hal_02::blocking::i2c::Write for I2c<'d, T, Blocking> {
    type Error = Error;
    
    fn write(&mut self, addr: u8, bytes: &[u8]) -> Result<(), Self::Error> {
        self.blocking_write(addr, bytes)
    }
}

impl<'d, T: Instance> embedded_hal_02::blocking::i2c::Read for I2c<'d, T, Blocking> {
    type Error = Error;
    
    fn read(&mut self, addr: u8, buffer: &mut [u8]) -> Result<(), Self::Error> {
        self.blocking_read(addr, buffer)
    }
}

impl<'d, T: Instance> embedded_hal_02::blocking::i2c::WriteRead for I2c<'d, T, Blocking> {
    type Error = Error;
    
    fn write_read(&mut self, addr: u8, bytes: &[u8], buffer: &mut [u8]) -> Result<(), Self::Error> {
        self.blocking_write_read(addr, bytes, buffer)
    }
}
```

#### 1.8 Instance Trait

```rust
pub(crate) trait SealedInstance {
    fn regs() -> crate::pac::i2c::I2c;
    fn scl_af() -> u8;
    fn sda_af() -> u8;
}

pub trait Instance: SealedInstance + RccEnableReset + RccGetFreq + 'static {}

// Pin traits
pub trait SclPin<T: Instance>: GpioPin {
    fn af_num() -> u8;
}

pub trait SdaPin<T: Instance>: GpioPin {
    fn af_num() -> u8;
}
```

## 实现步骤

### Step 1: 准备工作（1-2 小时）
- [x] 查看 C SDK I2C 实现
- [x] 研究 Embassy-STM32 I2C 驱动代码
- [x] 确认 SF32LB52X 的 I2C 寄存器定义（PAC）
- [x] 确认 GPIO AF 配置（I2C1/2/3/4 的引脚映射）

### Step 2: 基础结构（2-3 小时）
- [x] 创建 `sifli-hal/src/i2c.rs`
- [x] 定义 `Config`, `Error`, `Mode` 等基础类型
- [x] 实现 `Instance` trait 和宏生成（参考 USART）
- [x] 定义 Pin traits (`SclPin`, `SdaPin`)

### Step 3: Blocking 传输（4-6 小时）
- [x] 实现 `new_blocking()` 构造函数
- [x] 实现 TIMINGR 计算函数
  - 使用查表法（预定义常见配置）
  - 后续优化为动态计算
- [x] 实现 `blocking_write()`
- [x] 实现 `blocking_read()`
- [x] 实现 `blocking_write_read()`
- [x] 实现错误检测和超时处理

### Step 4: RCC 集成（1 小时）
- [x] 实现 `RccEnableReset` trait
- [x] 实现 `RccGetFreq` trait
- [x] 在 `impl_i2c!` 宏中生成实例代码

### Step 5: embedded-hal Traits（1 小时）
- [x] 实现 `embedded_hal_02::blocking::i2c::Write`
- [x] 实现 `embedded_hal_02::blocking::i2c::Read`
- [x] 实现 `embedded_hal_02::blocking::i2c::WriteRead`
- [ ] （可选）实现 `embedded_hal_1::i2c::I2c`

### Step 6: 测试验证（2-3 小时）
- [x] 编写简单的 I2C 扫描示例 (`i2c_scan.rs`)
- [ ] 测试与常见 I2C 设备通信（如 EEPROM、传感器）
- [ ] 验证错误处理（NACK、超时等）
- [ ] 测试不同速率（100kHz, 400kHz）

## 参考资料

### Embassy-STM32 I2C 源码
- `embassy-stm32/src/i2c/mod.rs` - 主要逻辑
- `embassy-stm32/src/i2c/v2.rs` - I2C v2 IP 特定实现
- `embassy-stm32/src/i2c/timeout.rs` - 超时处理

### C SDK 参考
- `SiFli-SDK/drivers/hal/bf0_hal_i2c.c` - I2C HAL 实现
- `SiFli-SDK/drivers/Include/bf0_hal_i2c.h` - API 定义
- `SiFli-SDK/drivers/cmsis/sf32lb52x/i2c.h` - 寄存器定义

### 关键寄存器
- `CR1` - 控制寄存器 1（使能、中断、模式）
- `CR2` - 控制寄存器 2（地址、传输控制）
- `TIMINGR` - 时序寄存器（最关键！）
- `ISR` - 中断和状态寄存器
- `TXDR` / `RXDR` - 发送/接收数据寄存器

## TIMINGR 计算策略

### 方案 A：查表法（推荐用于第一版）

```rust
const TIMINGR_TABLE: &[(u32, u32, u32)] = &[
    // (i2c_clk_hz, target_freq_hz, timingr_value)
    (48_000_000, 100_000, 0x10420F13),  // 从 STM32CubeMX 或实测获取
    (48_000_000, 400_000, 0x00310309),
    (120_000_000, 100_000, 0x??),       // 需要实测或计算
    (120_000_000, 400_000, 0x??),
];
```

### 方案 B：动态计算（后续优化）

参考 STM32 Reference Manual 的公式：
```
PRESC, SCLDEL, SDADEL, SCLH, SCLL 五个参数
需要满足 I2C 时序要求（setup time, hold time, rise/fall time）
```

## Memory 模式支持（可选）

```rust
pub fn blocking_write_mem(
    &mut self,
    addr: u8,
    mem_addr: u16,
    mem_addr_size: MemAddressSize,
    bytes: &[u8],
) -> Result<(), Error> {
    // 用于读写 EEPROM 等带内部地址的设备
}

pub enum MemAddressSize {
    EightBit,
    SixteenBit,
}
```

## 注意事项

1. **时钟频率依赖**：确保 `clk_peri` 或 `PCLK1` 已正确配置
2. **GPIO 配置**：SCL/SDA 必须配置为开漏输出 + 上拉
3. **超时处理**：阻塞模式必须有超时保护，避免总线挂死时死锁
4. **错误恢复**：NACK、总线错误后需要正确清除标志位
5. **多主仲裁**：支持仲裁丢失检测（ARLO）

## 测试用例设计

### 示例 1：I2C 扫描
```rust
// examples/sf32lb52x/src/bin/i2c_scan.rs
for addr in 0x08..=0x77 {
    if i2c.blocking_write(addr, &[]).is_ok() {
        info!("Found device at 0x{:02X}", addr);
    }
}
```

### 示例 2：读写 EEPROM
```rust
// 写入
i2c.blocking_write(EEPROM_ADDR, &[0x00, 0x00, b'H', b'i'])?;

// 读取
let mut buf = [0u8; 2];
i2c.blocking_write_read(EEPROM_ADDR, &[0x00, 0x00], &mut buf)?;
```

## 后续扩展（阶段 2+）

### Async 驱动
- 基于中断的异步传输
- 使用 `embassy_sync::channel` 或 `AtomicWaker`
- 实现 `embedded_hal_async::i2c::I2c` trait

### DMA 支持
- 配置 DMAC 通道
- 实现 DMA 完成回调
- 优化大数据量传输性能

### SMBus 支持
- PEC (Packet Error Checking)
- Alert 响应地址
- SMBus 特定时序

## 预估工作量

- **Blocking 驱动**：10-15 小时
- **测试和调试**：5-8 小时
- **文档和示例**：2-3 小时

**总计**：约 17-26 小时（2-3 个工作日）

## 成功标准

- ✅ 能够扫描 I2C 总线上的设备
- ✅ 能够读写常见 I2C 传感器/EEPROM
- ✅ 支持 100kHz 和 400kHz 速率
- ✅ 错误处理健壮（超时、NACK、总线错误）
- ✅ 符合 embedded-hal traits
- ✅ 有完整的使用示例

---

**建议开始时间**：时钟系统稳定后立即开始
**优先级**：高（I2C 是常用外设）

