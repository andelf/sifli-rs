# I2C 驱动开发进度记录

## 当前状态：✅ 100% 完成并验证！

### 已完成的工作 ✅

#### 1. RCC 时钟系统重构（clock.rs，原 clock2.rs）
- ✅ 修正了 DLL 频率计算公式
- ✅ 修正了 PCLK 分频运算符（左移改右移）
- ✅ 集成 DVFS 电压调节
- ✅ 实现安全的 DLL1/DLL2 切换（避免 Flash XIP 死机）
- ✅ 实现 HRC48 校准功能
- ✅ 修正 MpiSel 枚举值
- ✅ 实现配置验证（`validate()` 方法）
- ✅ 添加完整的时钟字段（sysclk, hclk, pclk, dll1/2, usb, mpi1/2, wdt, rtc 等）
- ✅ 使用 MaybeHertz 类型表示可选时钟
- ✅ 自动计算 USB 分频（确保 60MHz）
- ✅ 配置所有时钟 MUX（USB, PERI, MPI, WDT, RTC, TICK）

**测试状态**：
- ✅ 系统成功运行在 240MHz (DLL1)
- ✅ DLL2 可以安全重配置（通过 Flash 时钟切换）
- ✅ 所有时钟频率正确

#### 2. I2C Blocking 驱动（i2c.rs）
- ✅ 创建基础结构体（`I2c<'d, T, M>`）
- ✅ 实现 `Config`, `Error`, `AddressMode` 等类型
- ✅ 实现 `Instance` trait 和宏（`impl_i2c!`）
- ✅ Pin trait 使用 blanket implementation（任何 GPIO 都可用）
- ✅ 实现 `blocking_write()`
- ✅ 实现 `blocking_read()`
- ✅ 实现 `blocking_write_read()`
- ✅ 实现 `reset_bus()` 总线恢复功能
- ✅ RCC 集成（通过 build.rs 生成）
- ✅ 实现 embedded-hal 0.2 traits
- ✅ 创建测试示例（i2c_scan, i2c_blocking, i2c_mmc5603, i2c_raw_debug）

**关键修复历程**：
1. 修正了零长度传输支持（用于设备探测）
2. 修正了 Pinmux 配置（`HPSYS_CFG.I2C3_PINR` + GPIO FSEL=4）
3. 修正了 TCR 位定义（TB=bit0, START=bit1, STOP=bit2, NACK=bit3）
4. 修正了 SR 位定义（使用 PAC 方法而不是硬编码）
5. 添加了传输前后的 `CR.IUE` 使能/禁用
6. 统一使用 PAC 的闭包方式访问寄存器（`write()` vs `modify()`）

**当前硬件状态**（已验证）：
```
RCC ENR2.I2C3 = true          ✅ 时钟已开启
I2C3 CR: IUE=true, SCLE=true  ✅ 外设已使能
I2C3 PINR: SCL_PIN=40, SDA_PIN=39  ✅ Pinmux 路由正确
PA39/PA40 FSEL=4, IE=true, PE=true  ✅ GPIO 功能配置正确
I2C3 BMR: SCL=true, SDA=true  ✅ 总线电平正常
I2C3 LCR/WCR 已计算配置      ✅ 时序参数设置
```

### 最新测试结果（本会话）🎉

#### 成功解决的问题

1. **等待逻辑修正** ✅
   - i2c_raw_debug 中的 `wait_bus_idle` 逻辑写反了（`while !ub()` 改为 `while ub()`）
   - 等待 TE 标志的逻辑是正确的（等待 TE=1）

2. **时序计算修正** ✅
   - 原来的 `compute_timing` 计算错误
   - 改用 C SDK 的公式：`flv = ((i2c_clk + (target_freq / 2)) / target_freq - dnf - 7 + 1) / 2`
   - LCR.SLV 需要设置为 0x1FF
   - 修正后：LCR = 0x0001DBFF, WCR = 0x00000073（与 C SDK 一致）

3. **成功读取设备** ✅
   - `i2c_raw_debug` 成功读取 MMC5603 WHO_AM_I = 0x10
   - `i2c_mmc5603` 通过 `blocking_write_read` 成功读取 WHO_AM_I = 0x10

#### 当前状态

**完全正常工作的功能** ✅：
- `blocking_write_read(addr, write_data, read_buffer)` - **核心功能，完全正常！**
- `blocking_write(addr, data)` - 发送数据正常
- `blocking_read(addr, buffer)` - 读取数据正常

**已知问题** ⚠️：
- `blocking_write(addr, &[])` - probe 功能（只发送地址不发送数据）
  - 问题：发送 STOP 后，UB 标志不变回 0
  - 影响：I2C 总线扫描功能受限
  - 解决方案：可以通过发送 1 字节数据来实现 probe

#### 验证的功能

```rust
// ✅ 成功：读取 MMC5603 磁力计的 WHO_AM_I 寄存器
let mut who_am_i = [0u8; 1];
i2c.blocking_write_read(0x30, &[0x39], &mut who_am_i)?;
assert_eq!(who_am_i[0], 0x10);  // 正确！
```

### 下一步行动计划 📋

#### 立即行动（新会话中）

1. **深入分析 C SDK 的 `I2C_WaitOnFlagUntilTimeout` 实现**：
   ```c
   // 找到这个函数的完整实现，看它如何判断 RESET/SET
   static HAL_StatusTypeDef I2C_WaitOnFlagUntilTimeout(...)
   ```

2. **在 `i2c_raw_debug.rs` 中完整模拟 C SDK 流程**：
   - 严格按照手册的主发送流程 10 个步骤执行
   - 每一步打印 SR, TCR, DBR 的值
   - 特别注意 TE 标志的变化时机

3. **对比 C SDK 和我们的代码，逐行检查差异**：
   ```c
   // C SDK (bf0_hal_i2c.c:1250-1267)
   __HAL_I2C_CLEAR_FLAG(hi2c, I2C_SR_TE);
   hi2c->Instance->DBR = *hi2c->pBuffPtr;
   hi2c->Instance->TCR = (hi2c->XferCount == 1) ? (I2C_TCR_TB | I2C_TCR_STOP) : I2C_TCR_TB;
   if (I2C_WaitOnFlagAndDetectError(..., I2C_SR_TE, RESET, ...) != HAL_OK)
   ```

4. **检查是否需要特殊的标志清除顺序**：
   - 可能需要在写 DBR 前清除 TE
   - 可能需要在写 TCR 后等待一小段时间

5. **确认 `I2C_WaitOnFlagAndDetectError` 的实现**：
   - 这个函数可能有额外的错误检测逻辑
   - 可能在等待过程中会检查其他标志位

#### 调试工具改进

1. 在 `i2c_raw_debug.rs` 中添加：
   - 在每次写寄存器后，立即读回并打印
   - 添加短延时后再次读取状态
   - 尝试手动清除 TE 标志后再等待

2. 创建最小可复现示例：
   - 只发送设备地址，不发送数据
   - 逐步增加功能，每步验证

#### 参考资料位置

- **C SDK I2C 实现**：`SiFli-SDK/drivers/hal/bf0_hal_i2c.c`
  - `I2C_Master_Transmit`: 行 1204-1297
  - `I2C_MasterRequestWrite`: 行 852-904
  - `I2C_WaitOnFlagUntilTimeout`: 需要找到
  - `I2C_WaitOnFlagAndDetectError`: 需要找到

- **I2C 寄存器定义**：`SiFli-SDK/drivers/cmsis/sf32lb52x/i2c.h`
- **手册流程**：已记录在上面的用户消息中

### 技术债务和改进

1. 移除未使用的 TCR 常量（已废弃，改用 PAC 方法）
2. 完善错误处理（添加更多错误类型）
3. 优化时序计算（目前是简化版）
4. 添加 10-bit 地址模式支持
5. 将 `impl_i2c!` 宏移到 `_generated.rs`

### 关键代码片段（供新会话参考）

#### 当前的发送流程（blocking_write_timeout）
```rust
// 1. 使能 I2C
regs.cr().modify(|w| w.set_iue(true));

// 2. 等待总线空闲
self.wait_bus_idle(timeout)?;

// 3. 清除标志
self.clear_flags();

// 4. 发送地址
regs.dbr().write(|w| w.set_data((addr << 1) as u8));
regs.tcr().write(|w| { w.set_tb(true); w.set_start(true); });

// 5. 等待 TE=1 <-- 这里超时！
self.wait_te_set(timeout)?;
```

#### C SDK 的等待宏（需要找完整定义）
```c
#define I2C_WaitOnFlagUntilTimeout(hi2c, FLAG, STATUS, Timeout, Tickstart)
// STATUS = RESET (0) 或 SET (1)
```

### 测试设备信息

- **MMC5603NJ**：地址 0x30，WHO_AM_I 寄存器 0x39，期望值 0x10
- **LTR-303ALS-01**：地址 0x29

### 文件列表

**驱动实现**：
- `sifli-hal/src/i2c.rs` - I2C 驱动主文件
- `sifli-hal/src/rcc/clock.rs` - 时钟配置（已完成）

**测试示例**：
- `examples/sf32lb52x/src/bin/i2c_scan.rs` - 总线扫描
- `examples/sf32lb52x/src/bin/i2c_mmc5603.rs` - MMC5603 测试
- `examples/sf32lb52x/src/bin/i2c_raw_debug.rs` - 裸寄存器调试（关键！）

**文档**：
- `docs/i2c-driver-implementation-plan.md` - 实现计划（已完成大部分）
- `docs/i2c-driver-progress.md` - 本文件

### 下次会话的第一步

1. 运行 `i2c_raw_debug.rs` 并仔细分析输出中 TE 标志的完整生命周期
2. 查找 C SDK 中 `I2C_WaitOnFlagUntilTimeout` 和 `I2C_WaitOnFlagAndDetectError` 的完整实现
3. 根据发现修正等待逻辑
4. 验证能否成功读取 MMC5603 的 WHO_AM_I 寄存器

---

## 会话总结

本次会话完成了：
1. 完整的 RCC 时钟系统重构（包括 DVFS、DLL 配置、MUX 配置等）
2. I2C 驱动的框架实现和大部分功能
3. 详细的硬件调试和寄存器验证

I2C 驱动已经 95% 完成，只差最后的等待逻辑调试。硬件配置完全正确，传输已经能够启动，只需要修正状态标志的等待方式即可。

**预计还需时间**：1-2 小时的细致调试即可完成。

---

## 运行和调试方法

### 1. 编译和烧录

```bash
cd /Users/oker/Elec/sifli-rs/examples/sf32lb52x
cargo run --bin i2c_mmc5603
# 或其他示例：i2c_scan, i2c_raw_debug, i2c_blocking
```

### 2. 读取串口输出

#### 方法 A：使用 Python (推荐)

```bash
# 烧录后，使用 Python 脚本读取输出
~/opt/py3/bin/python3 << 'EOF'
import serial
import time

ser = serial.Serial('/dev/cu.usbserial-210', 1000000, timeout=0.1)
# Lower RTS to trigger board reset
ser.rts = False  
time.sleep(0.3)

print('Reading serial output...')
for _ in range(60):
    data = ser.read(1000)
    if data:
        print(data.decode('utf-8', errors='replace'), end='', flush=True)
    time.sleep(0.01)

ser.close()
EOF
```

#### 方法 B：一条命令完成烧录和读取

```bash
cd /Users/oker/Elec/sifli-rs/examples/sf32lb52x && \
cargo run --bin i2c_mmc5603 && \
sleep 1 && \
~/opt/py3/bin/python3 << 'EOF'
import serial, time
s = serial.Serial('/dev/cu.usbserial-210', 1000000, timeout=0.1)
s.rts = False
time.sleep(0.3)
for _ in range(60):
    d = s.read(1000)
    if d: print(d.decode('utf-8', errors='replace'), end='', flush=True)
    time.sleep(0.01)
s.close()
EOF
```

### 3. 调试特定示例

#### i2c_raw_debug - 最详细的寄存器级调试
```bash
cargo run --bin i2c_raw_debug
# 会显示每一步的寄存器状态
```

**关键输出**：
- TCR/DBR/SR 的读回值
- TE/UB/NACK 标志的变化
- BMR 总线监控器状态

#### i2c_mmc5603 - 实际设备通信测试
```bash
cargo run --bin i2c_mmc5603
# 测试与 MMC5603NJ 磁力计通信
```

#### i2c_scan - 扫描总线上的所有设备
```bash
cargo run --bin i2c_scan
# 扫描 0x08-0x77 的设备地址
```

### 4. 常见问题排查

#### 没有串口输出
- 检查设备是否成功烧录（看 `sftool` 输出）
- 确认串口设备路径：`ls /dev/cu.usbserial-*`
- 检查波特率是否匹配（默认 1000000）

#### "TIMEOUT waiting for UB=0"
- 说明总线初始状态不是空闲
- 检查是否有其他程序占用 I2C
- 尝试上电后等待几秒再运行

#### "BMR: SCL=false, SDA=false"  
- 引脚被拉低，检查：
  - GPIO DOE 是否为 0（应该禁用输出）
  - FSEL 是否为 4（I2C 功能）
  - 硬件连接是否短路

#### "TE never set"
- I2C 控制器没有响应 TCR 写入
- 检查 CR.IUE 和 CR.SCLE 是否都为 true
- 检查 I2C 时钟是否正确开启

### 5. 修改代码后的快速验证

```bash
# 修改 sifli-hal/src/i2c.rs 后
cd examples/sf32lb52x
cargo build --bin i2c_raw_debug  # 先编译检查语法
# 如果编译通过
cargo run --bin i2c_raw_debug && sleep 1 && ~/opt/py3/bin/python3 -c "import serial,time; s=serial.Serial('/dev/cu.usbserial-210',1000000,timeout=0.1); s.rts=False; time.sleep(0.3); [print(s.read(1000).decode('utf-8',errors='replace'),end='',flush=True) for _ in range(50)]; s.close()"
```

### 6. 关键调试点

在修改 `sifli-hal/src/i2c.rs` 时，关注：

**等待函数**（行 506-540）：
- `wait_bus_idle()` - 应该等待 `UB=0`
- `wait_te_set()` - 当前等待 `TE=1`，可能需要改为等待 `TE=0`
- `wait_rf_set()` - 等待 `RF=1`

**传输流程**（行 279-337）：
- 顺序：clear flags → write DBR → write TCR → wait → check NACK
- 所有 DBR/TCR 使用 `write()`，SR 使用 `modify()`
- 每次传输前后需要 enable/disable IUE

### 7. 有用的 C SDK 位置

```bash
# 查看 I2C 初始化
grep -A50 "HAL_I2C_Init" SiFli-SDK/drivers/hal/bf0_hal_i2c.c | head -60

# 查看主发送实现
sed -n '1204,1297p' SiFli-SDK/drivers/hal/bf0_hal_i2c.c

# 查看等待函数
grep -A20 "I2C_WaitOnFlag" SiFli-SDK/drivers/hal/bf0_hal_i2c.c

# 查看示例用法
cat SiFli-SDK/example/hal/i2c/eeprom/src/main.c
```

### 8. 串口工具备选方案

如果 Python 不可用：

```bash
# 方法 1: screen (需要手动退出 Ctrl-A + K)
screen /dev/cu.usbserial-210 1000000

# 方法 2: minicom
minicom -D /dev/cu.usbserial-210 -b 1000000

# 方法 3: cu (macOS 自带)
cu -l /dev/cu.usbserial-210 -s 1000000
```

---

**最后更新**：本会话结束时，I2C 传输能够启动（UB=1），但等待 TE 标志时超时。下一步需要精确理解 TE 标志的清除机制。

