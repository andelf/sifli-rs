# cortex-m-rt 集成说明

> 本文档说明 SF32LB52X Rust HAL 迁移中哪些功能已由 `cortex-m-rt` 提供，哪些需要手动实现。

## cortex-m-rt 提供的功能

### 1. 中断向量表管理 ✅

**cortex-m-rt 自动处理**：
- 向量表的创建和布局
- 向量表地址的设置（通过链接脚本）
- 默认的异常处理器

**配置方式**：

```toml
# Cargo.toml
[dependencies]
cortex-m-rt = "0.7"

# 或者通过 PAC 启用
sifli-pac = { version = "0.2", features = ["rt"] }
```

```rust
// 不需要手动设置 VTOR
// cortex-m-rt 会通过链接脚本自动处理

#[cortex_m_rt::entry]
fn main() -> ! {
    // 进入 main 时，向量表已经正确设置
    loop {}
}
```

**链接脚本配置** (`memory.x`):

```ld
MEMORY
{
  /* SF32LB52X HCPU 内存布局 */
  FLASH : ORIGIN = 0x10000000, LENGTH = 2M
  RAM   : ORIGIN = 0x20000000, LENGTH = 2560K
}

/* 向量表会自动放置在 FLASH 起始位置 */
```

### 2. 启动代码（Reset_Handler）✅

**cortex-m-rt 自动提供**：
- `.data` 段初始化（从 Flash 复制到 RAM）
- `.bss` 段清零
- 调用 `pre_init()` 钩子（如果定义）
- 跳转到 `main()`

**执行流程**：

```
Reset
  │
  ├─> cortex-m-rt::Reset_Handler
  │    ├─> 初始化 .data 段
  │    ├─> 清零 .bss 段
  │    ├─> 调用 pre_init() [可选]
  │    └─> 跳转到 main()
  │
  └─> #[entry] fn main()
       └─> 用户代码
```

### 3. 异常处理器 ✅

**cortex-m-rt 提供默认实现**：

```rust
// 默认异常处理器（弱符号，可覆盖）
#[exception]
fn HardFault(ef: &ExceptionFrame) -> ! {
    // 默认实现：无限循环
    loop {}
}

// 可以自定义覆盖
#[cortex_m_rt::exception]
fn HardFault(ef: &cortex_m_rt::ExceptionFrame) -> ! {
    defmt::error!("HardFault: {:?}", ef);
    loop {}
}
```

### 4. pre_init 钩子 ✅

**用于早期初始化**（在 .data/.bss 初始化之前）：

```rust
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    // 在这里可以做非常早期的硬件配置
    // 注意：此时 .data 和 .bss 尚未初始化
    // 不能使用任何全局变量或静态变量
    
    // 例如：配置外部 RAM（如果代码需要放在外部 RAM）
}
```

### 5. 内存区域定义 ✅

**通过 `memory.x` 配置**：

```ld
MEMORY
{
  /* Flash */
  FLASH : ORIGIN = 0x10000000, LENGTH = 2M
  
  /* SRAM */
  RAM   : ORIGIN = 0x20000000, LENGTH = 2560K
  
  /* 如果需要多个 RAM 区域 */
  ITCM  : ORIGIN = 0x00010000, LENGTH = 128K
  DTCM  : ORIGIN = 0x20000000, LENGTH = 256K
}

/* 指定使用的 RAM 区域 */
REGION_ALIAS("REGION_TEXT", FLASH);
REGION_ALIAS("REGION_RODATA", FLASH);
REGION_ALIAS("REGION_DATA", RAM);
REGION_ALIAS("REGION_BSS", RAM);
REGION_ALIAS("REGION_HEAP", RAM);
REGION_ALIAS("REGION_STACK", RAM);
```

---

## 需要手动实现的功能

### 1. FPU 使能 ⚠️

**方法 A：编译时配置（推荐）**

```toml
# .cargo/config.toml
[build]
target = "thumbv8m.main-none-eabihf"  # 'hf' 表示硬件浮点

rustflags = [
  "-C", "link-arg=-Tlink.x",
]
```

**方法 B：运行时配置**

```rust
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    use cortex_m::peripheral::SCB;
    
    let scb = &*SCB::PTR;
    // 使能 CP10 和 CP11（FPU）
    scb.cpacr.modify(|r| r | (0b11 << 20) | (0b11 << 22));
}
```

**推荐做法**：
- 使用 `thumbv8m.main-none-eabihf` 目标
- 编译器会自动生成 FPU 指令
- cortex-m-rt 会在启动时使能 FPU（如果目标包含 'hf'）

### 2. MPU 配置 ❌

**完全需要手动实现**：

```rust
use cortex_m::peripheral::MPU;

unsafe fn configure_mpu() {
    let mpu = &*MPU::PTR;
    
    // 禁用 MPU
    mpu.ctrl.write(0);
    
    // 配置区域 0：Flash (XN=0, 可执行)
    mpu.rbar.write(0x10000000 | 1 << 4 | 0);  // VALID=1, REGION=0
    mpu.rlar.write(0x101FFFFF | 1);           // LIMIT, ENABLE=1
    
    // 配置区域 1：SRAM (XN=1, 不可执行)
    mpu.rbar.write(0x20000000 | 1 << 4 | 1);
    mpu.rlar.write(0x2027FFFF | 1);
    
    // ... 更多区域 ...
    
    // 使能 MPU
    mpu.ctrl.write(0b101);  // ENABLE | HFNMIENA
}

#[cortex_m_rt::entry]
fn main() -> ! {
    unsafe {
        configure_mpu();
    }
    
    loop {}
}
```

**建议**：创建一个 `mpu` 模块来封装 MPU 配置。

### 3. Cache 使能 ❌

**需要手动配置 I-Cache 和 D-Cache**：

```rust
use cortex_m::peripheral::SCB;

unsafe fn enable_icache() {
    let scb = &*SCB::PTR;
    
    // 无效化 I-Cache
    scb.iciallu.write(0);
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
    
    // 使能 I-Cache
    scb.ccr.modify(|r| r | (1 << 17));  // IC bit
}

unsafe fn enable_dcache() {
    let scb = &*SCB::PTR;
    
    // 无效化 D-Cache
    scb.dcisw.write(0);
    cortex_m::asm::dsb();
    
    // 使能 D-Cache
    scb.ccr.modify(|r| r | (1 << 16));  // DC bit
}
```

**注意**：
- Cache 操作需要内存屏障指令（DSB, ISB）
- D-Cache 使用时需要注意 DMA 操作的一致性

### 4. 协处理器使能（CP0/CP1/CP2）❌

**SF32LB52X 特定**：

```rust
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    use cortex_m::peripheral::SCB;
    
    let scb = &*SCB::PTR;
    scb.cpacr.modify(|r| {
        r | (0b11 << 0)   // CP0
          | (0b11 << 2)   // CP1
          | (0b11 << 4)   // CP2
    });
}
```

### 5. 芯片特定初始化 ❌

**启动模式检测、时钟配置等**：

```rust
#[cortex_m_rt::entry]
fn main() -> ! {
    // 这些都需要手动实现
    let (power_mode, wakeup_src) = unsafe {
        sifli_hal::rcc::init_power_on_mode_full()
    };
    
    let clock_config = sifli_hal::rcc::ClockConfig::high_performance();
    let clocks = unsafe {
        sifli_hal::rcc::apply_clock_config(&clock_config)
    }.unwrap();
    
    loop {}
}
```

---

## 推荐的初始化顺序

### 完整示例

```rust
// src/main.rs

#![no_std]
#![no_main]

use cortex_m_rt::entry;
use panic_halt as _;
use sifli_pac as pac;
use sifli_hal as hal;

// 1. 早期硬件初始化（在 .data/.bss 初始化之前）
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    use cortex_m::peripheral::SCB;
    
    let scb = &*SCB::PTR;
    
    // 使能协处理器 (CP0/CP1/CP2)
    scb.cpacr.modify(|r| {
        r | (0b11 << 0)  | (0b11 << 2)  | (0b11 << 4)   // CP0-CP2
          | (0b11 << 20) | (0b11 << 22)  // FPU (CP10-CP11)
    });
    
    // 注意：不要在这里访问任何全局变量！
}

// 2. 主函数（.data/.bss 已初始化）
#[entry]
fn main() -> ! {
    // 2.1 配置 MPU（在使能 Cache 之前）
    unsafe {
        configure_mpu();
    }
    
    // 2.2 使能 Cache
    unsafe {
        enable_caches();
    }
    
    // 2.3 芯片特定初始化
    unsafe {
        chip_init();
    }
    
    // 2.4 应用初始化
    app_init();
    
    // 2.5 主循环
    loop {
        // 应用逻辑
    }
}

// MPU 配置
unsafe fn configure_mpu() {
    use cortex_m::peripheral::MPU;
    
    let mpu = &*MPU::PTR;
    mpu.ctrl.write(0);  // 禁用
    
    // 配置 MPU 区域...
    // （参考迁移指南的详细配置）
    
    mpu.ctrl.write(0b101);  // 使能
}

// Cache 使能
unsafe fn enable_caches() {
    use cortex_m::peripheral::SCB;
    
    let scb = &*SCB::PTR;
    
    // I-Cache
    scb.iciallu.write(0);
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
    scb.ccr.modify(|r| r | (1 << 17));
    
    // D-Cache
    scb.dcisw.write(0);
    cortex_m::asm::dsb();
    scb.ccr.modify(|r| r | (1 << 16));
}

// 芯片特定初始化
unsafe fn chip_init() {
    // 启动模式检测
    let (power_mode, wakeup_src) = hal::rcc::init_power_on_mode_full();
    defmt::info!("Power mode: {:?}", power_mode);
    
    // 时钟配置
    let clock_config = hal::rcc::ClockConfig::high_performance();
    let clocks = hal::rcc::apply_clock_config(&clock_config)
        .expect("Clock configuration failed");
    defmt::info!("Clocks: {:?}", clocks);
}

// 应用初始化
fn app_init() {
    // GPIO、UART 等外设初始化
    defmt::info!("Application initialized");
}

// 异常处理器（可选，覆盖默认实现）
#[cortex_m_rt::exception]
fn HardFault(ef: &cortex_m_rt::ExceptionFrame) -> ! {
    defmt::error!("HardFault: {:?}", ef);
    loop {}
}
```

---

## 项目配置文件

### Cargo.toml

```toml
[package]
name = "sf32lb52x-app"
version = "0.1.0"
edition = "2021"

[dependencies]
cortex-m = "0.7"
cortex-m-rt = "0.7"
sifli-pac = { version = "0.2", features = ["sf32lb52x", "rt"] }
sifli-hal = { version = "0.1", features = ["sf32lb52x"] }

defmt = "0.3"
defmt-rtt = "0.4"
panic-probe = { version = "0.3", features = ["print-defmt"] }

[profile.dev]
opt-level = 1       # 优化级别 1（调试时）
debug = true

[profile.release]
opt-level = "z"     # 优化代码大小
lto = true          # 链接时优化
codegen-units = 1   # 单个代码生成单元（更好的优化）
debug = true        # 保留调试信息
```

### .cargo/config.toml

```toml
[build]
target = "thumbv8m.main-none-eabihf"  # Cortex-M33 with FPU

[target.thumbv8m.main-none-eabihf]
rustflags = [
  # 链接脚本
  "-C", "link-arg=-Tlink.x",
  
  # defmt 优化
  "-C", "link-arg=-Tdefmt.x",
]

runner = "probe-rs run --chip SF32LB52x"

[env]
DEFMT_LOG = "info"
```

### memory.x

```ld
MEMORY
{
  /* SF32LB52X HCPU 内存布局 */
  FLASH : ORIGIN = 0x10000000, LENGTH = 2M
  RAM   : ORIGIN = 0x20000000, LENGTH = 2560K
}

/* 可选：堆栈大小配置 */
_stack_size = 32K;
_heap_size = 64K;
```

### build.rs

```rust
use std::env;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

fn main() {
    // 链接脚本路径
    let out = &PathBuf::from(env::var_os("OUT_DIR").unwrap());
    
    // 将 memory.x 复制到输出目录
    File::create(out.join("memory.x"))
        .unwrap()
        .write_all(include_bytes!("memory.x"))
        .unwrap();
    
    println!("cargo:rustc-link-search={}", out.display());
    
    // 重新构建条件
    println!("cargo:rerun-if-changed=memory.x");
    println!("cargo:rerun-if-changed=build.rs");
}
```

---

## cortex-m-rt 功能对比表

| 功能 | cortex-m-rt 提供 | 需要手动实现 | 说明 |
|------|----------------|------------|------|
| 中断向量表 | ✅ | - | 自动生成和设置 |
| Reset Handler | ✅ | - | 启动代码 |
| .data 初始化 | ✅ | - | 从 Flash 复制到 RAM |
| .bss 清零 | ✅ | - | 零初始化 |
| 跳转到 main | ✅ | - | 通过 #[entry] |
| 异常处理器 | ✅（默认） | 可覆盖 | 提供弱符号实现 |
| pre_init 钩子 | ✅ | 用户实现 | 早期初始化 |
| 内存布局 | ✅ | memory.x | 通过链接脚本 |
| FPU 使能 | ✅* | - | *目标为 'hf' 时自动 |
| MPU 配置 | - | ❌ | 芯片特定 |
| Cache 使能 | - | ❌ | 芯片特定 |
| CP0-CP2 使能 | - | ❌ | SF32LB52X 特定 |
| 时钟配置 | - | ❌ | 芯片特定 |
| 启动模式检测 | - | ❌ | 芯片特定 |
| 电源管理 | - | ❌ | 芯片特定 |

---

## 常见问题

### Q1: 为什么向量表不需要手动设置？

**A**: `cortex-m-rt` 通过链接脚本自动将向量表放置在 Flash 起始位置（`0x10000000`），并在 Reset_Handler 中设置 VTOR 寄存器。

### Q2: 如何自定义向量表位置？

**A**: 修改 `memory.x` 中的 FLASH 起始地址，或者在代码中手动设置：

```rust
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    use cortex_m::peripheral::SCB;
    let scb = &*SCB::PTR;
    scb.vtor.write(0x10020000);  // 自定义地址
}
```

### Q3: FPU 使能在哪里完成？

**A**: 
- **推荐**：使用 `thumbv8m.main-none-eabihf` 目标，cortex-m-rt 会自动使能
- **手动**：在 `pre_init()` 中配置 CPACR 寄存器

### Q4: 可以不使用 cortex-m-rt 吗？

**A**: 可以，但需要自己实现：
- 启动代码（Reset_Handler）
- 内存初始化（.data, .bss）
- 向量表定义
- 链接脚本

**不推荐**，除非有特殊需求。

### Q5: 如何验证 cortex-m-rt 是否正常工作？

**A**: 简单测试：

```rust
#[cortex_m_rt::entry]
fn main() -> ! {
    // 如果能执行到这里，说明：
    // 1. 向量表已正确设置
    // 2. .data/.bss 已初始化
    // 3. pre_init 已执行（如果有）
    
    defmt::info!("cortex-m-rt is working!");
    
    loop {}
}
```

---

## 更新后的迁移指南差异

### 原文档中需要修改的部分

#### ❌ 不需要的代码（由 cortex-m-rt 提供）

```rust
// 示例 3 中的 init_cpu() 部分内容
unsafe fn init_cpu() {
    use cortex_m::peripheral::SCB;
    let scb = &*SCB::PTR;
    
    // ❌ 不需要：cortex-m-rt 已自动处理
    // scb.vtor.write(0x10000000);
    
    // ✅ 需要（SF32LB52X 特定）
    scb.cpacr.modify(|r| {
        r | (0b11 << 0) | (0b11 << 2) | (0b11 << 4)  // CP0-CP2
    });
}
```

#### ✅ 推荐的代码结构

```rust
// 使用 pre_init 进行早期初始化
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    // CP0-CP2 使能（SF32LB52X 特定）
    use cortex_m::peripheral::SCB;
    let scb = &*SCB::PTR;
    scb.cpacr.modify(|r| {
        r | (0b11 << 0) | (0b11 << 2) | (0b11 << 4)
          | (0b11 << 20) | (0b11 << 22)  // FPU
    });
}

#[cortex_m_rt::entry]
fn main() -> ! {
    // MPU、Cache、芯片初始化
    unsafe {
        configure_mpu();
        enable_caches();
        chip_init();
    }
    
    loop {}
}
```

---

**文档版本**: 1.0  
**最后更新**: 2025-01-15  
**cortex-m-rt 版本**: 0.7.x  
**适用芯片**: SF32LB52X 系列

