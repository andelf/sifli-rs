# SF32LB52X Rust HAL 迁移指南

> 本文档专门针对 SF32LB52X 系列芯片的 Rust HAL 迁移，提供详细的实现路线图和代码示例。

## 目录

- [芯片概述](#芯片概述)
- [内存映射](#内存映射)
- [cortex-m-rt 集成](#cortex-m-rt-集成)
- [系统初始化流程](#系统初始化流程)
- [启动模式检测](#启动模式检测)
- [时钟系统](#时钟系统)
- [PAC 需求清单](#pac-需求清单)
- [Rust 实现路线图](#rust-实现路线图)
- [代码示例](#代码示例)
- [测试策略](#测试策略)

---

## 芯片概述

### SF32LB52X 系列特点

**核心配置**：
- CPU：Cortex-M33，最高 192 MHz
- FPU：单精度浮点单元
- MPU：8 个可配置区域
- Cache：16KB I-Cache + 16KB D-Cache

**存储配置**：
- Flash：最大 2MB（支持 XIP）
- SRAM：最大 2.5MB
  - HPSYS RAM：2.5MB (0x20000000 - 0x2027FFFF)
  - RETM/ITCM：128KB (0x00010000 - 0x0002FFFF)
  - LPSYS RAM：~1MB (0x203FC000 - 0x204FFFFF)
- PSRAM：支持外部 PSRAM (0x60000000 - 0x61FFFFFF)

**双核架构**：
- HCPU (High-Performance CPU)：主处理器，运行应用程序
- LCPU (Low-Power CPU)：低功耗协处理器，处理蓝牙和低功耗任务

**电源管理**：
- 支持待机模式（Standby）
- 支持休眠模式（Hibernate）- 需要外部 32.768KHz 晶振
- 支持关机模式（Shutdown）- 使用内部 RC10K
- 快速唤醒恢复

**特殊说明**：
- SF32LB52X 没有 BOR（Brown-Out Reset）功能（与 56X/58X 不同）
- 不支持 NNACC（神经网络加速器）
- 没有独立的 GPU 和 ACPU

---

## 内存映射

### HCPU 内存映射

```
地址范围                  | 大小      | 用途                 | 缓存
-------------------------|----------|---------------------|-------
0x00000000 - 0x0000FFFF | 64KB     | HPSYS ROM           | 是
0x00010000 - 0x0002FFFF | 128KB    | RETM/ITCM RAM       | 否
0x10000000 - 0x1FFFFFFF | 256MB    | Flash1 & Flash2     | 是
0x20000000 - 0x2027FFFF | 2.5MB    | HPSYS RAM           | 否
0x203FC000 - 0x204FFFFF | ~1MB     | LPSYS RAM           | 否
0x20800000 - 0x208FFFFF | 1MB      | BLE ROM             | 是
0x20BFC000 - 0x20CBFFFF | ~768KB   | LPSYS ITCM+CBUS     | 否
0x40000000 - 0x5FFFFFFF | 512MB    | 外设                | N/A
0x60000000 - 0x61FFFFFF | 32MB     | PSRAM               | 是
0x62000000 - 0x6FFFFFFF | 224MB    | NAND                | 否
0xE0000000 - 0xE00FFFFF | 1MB      | 私有外设总线(PPB)    | N/A
```

### LCPU 内存映射

```
地址范围                  | 大小      | 用途                 | 缓存
-------------------------|----------|---------------------|-------
0x00000000 - 0x004BFFFF | ~3MB     | LPSYS ROM+ITCM+CBUS | 是
0x203FC000 - 0x204FFFFF | ~1MB     | LPSYS DTCM & RAM    | 否
0x2A000000 - 0x2A27FFFF | 2.5MB    | HPSYS RAM           | 否
0x40000000 - 0x5FFFFFFF | 512MB    | 外设                | N/A
0x60000000 - 0x9FFFFFFF | 1GB      | MPI1 & MPI2         | 否
```

### 关键外设基地址

```rust
pub const HPSYS_AON_BASE:  u32 = 0x40000000;
pub const HPSYS_RCC_BASE:  u32 = 0x40000100;
pub const HPSYS_CFG_BASE:  u32 = 0x40000200;
pub const PMUC_BASE:       u32 = 0x40001000;
pub const RTC_BASE:        u32 = 0x40002000;
pub const LPSYS_AON_BASE:  u32 = 0x50000000;
pub const LPSYS_RCC_BASE:  u32 = 0x50000100;
pub const GPIO1_BASE:      u32 = 0x48010000;  // HPSYS GPIO
pub const GPIO2_BASE:      u32 = 0x58010000;  // LPSYS GPIO
pub const UART1_BASE:      u32 = 0x48013000;
pub const SPI1_BASE:       u32 = 0x48014000;
pub const I2C1_BASE:       u32 = 0x48015000;
```

---

## cortex-m-rt 集成

> **重要**：Rust 嵌入式生态系统已经通过 `cortex-m-rt` crate 提供了大量启动代码功能，我们无需从零实现。

### cortex-m-rt 已提供的功能 ✅

以下功能**无需手动实现**，由 `cortex-m-rt` 自动处理：

#### 1. 中断向量表管理

```rust
// ❌ 不需要手动设置向量表
// C SDK 中：SCB->VTOR = (uint32_t)&__Vectors;

// ✅ cortex-m-rt 通过链接脚本自动处理
[dependencies]
cortex-m-rt = "0.7"
```

#### 2. Reset_Handler 启动代码

```rust
// ❌ 不需要手动实现 Reset_Handler

// ✅ cortex-m-rt 自动提供：
// - 初始化 .data 段（从 Flash 复制到 RAM）
// - 清零 .bss 段
// - 调用 pre_init() 钩子
// - 跳转到 main()
```

#### 3. 主函数入口

```rust
// ✅ 使用 #[entry] 宏标记入口函数
#[cortex_m_rt::entry]
fn main() -> ! {
    // .data 和 .bss 已初始化
    // 可以安全使用全局变量
    loop {}
}
```

#### 4. 内存布局配置

```ld
/* memory.x - 由用户提供 */
MEMORY
{
  FLASH : ORIGIN = 0x10000000, LENGTH = 2M
  RAM   : ORIGIN = 0x20000000, LENGTH = 2560K
}

/* cortex-m-rt 自动处理：
   - 将向量表放在 FLASH 起始位置
   - 管理 .text, .rodata, .data, .bss 段
   - 配置栈和堆
*/
```

### 需要手动实现的功能 ❌

以下功能**必须手动实现**（SF32LB52X 芯片特定）：

| 功能 | 是否必需 | 实现位置 | 说明 |
|------|---------|---------|------|
| MPU 配置 | ✅ 必需 | `main()` 或 `pre_init()` | 配置内存保护 |
| Cache 使能 | ✅ 必需 | `main()` 开始时 | I-Cache + D-Cache |
| CP0-CP2 使能 | ✅ 必需 | `pre_init()` | SF32LB52X 特定协处理器 |
| FPU 配置 | ⚠️ 可选 | `pre_init()` 或编译配置 | 使用 'hf' 目标自动处理 |
| 启动模式检测 | ✅ 必需 | `main()` 开始时 | 两级检测 |
| 时钟配置 | ✅ 必需 | `main()` 中 | RCC 初始化 |
| LCPU 启动 | ⚠️ 可选 | `main()` 中 | 如果需要蓝牙功能 |

### 推荐的初始化结构

```rust
#![no_std]
#![no_main]

use cortex_m_rt::entry;
use sifli_hal as hal;

// 【阶段 1】早期初始化（在 .data/.bss 初始化之前）
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    use cortex_m::peripheral::SCB;
    let scb = &*SCB::PTR;
    
    // 使能 SF32LB52X 特定协处理器
    scb.cpacr.modify(|r| {
        r | (0b11 << 0) | (0b11 << 2) | (0b11 << 4)  // CP0-CP2
    });
    
    // 注意：此时不能访问任何全局变量！
}

// 【阶段 2】主初始化（.data/.bss 已就绪）
#[entry]
fn main() -> ! {
    unsafe {
        // 2.1 MPU 配置（必须在 Cache 之前）
        hal::mpu::configure();
        
        // 2.2 使能 Cache
        hal::cache::enable_icache();
        hal::cache::enable_dcache();
        
        // 2.3 启动模式检测
        let (power_mode, wakeup_src) = hal::rcc::init_power_on_mode_full();
        defmt::info!("Boot mode: {:?}", power_mode);
        
        // 2.4 时钟配置
        let config = hal::rcc::ClockConfig::high_performance();
        let clocks = hal::rcc::apply_clock_config(&config).unwrap();
        defmt::info!("Clocks: {:?}", clocks);
        
        // 2.5 外设初始化
        app_init();
    }
    
    loop {
        // 主循环
    }
}

// 【异常处理】可选：覆盖默认实现
#[cortex_m_rt::exception]
fn HardFault(ef: &cortex_m_rt::ExceptionFrame) -> ! {
    defmt::error!("HardFault: {:?}", ef);
    loop {}
}
```

### 项目配置文件

#### Cargo.toml

```toml
[dependencies]
cortex-m = "0.7"
cortex-m-rt = "0.7"
sifli-pac = { version = "0.2", features = ["sf32lb52x", "rt"] }
sifli-hal = { version = "0.1", features = ["sf32lb52x"] }

[build-dependencies]
# 如果需要自定义链接脚本处理
```

#### .cargo/config.toml

```toml
[build]
target = "thumbv8m.main-none-eabihf"  # Cortex-M33 + FPU

[target.thumbv8m.main-none-eabihf]
rustflags = [
  "-C", "link-arg=-Tlink.x",  # cortex-m-rt 的链接脚本
]
```

#### memory.x

```ld
MEMORY
{
  FLASH : ORIGIN = 0x10000000, LENGTH = 2M
  RAM   : ORIGIN = 0x20000000, LENGTH = 2560K
}
```

### C SDK vs Rust 对比

| 初始化步骤 | C SDK | Rust (cortex-m-rt) |
|-----------|-------|-------------------|
| 向量表设置 | `SCB->VTOR = ...` | 自动（链接脚本） |
| .data 复制 | 启动汇编代码 | 自动（Reset_Handler） |
| .bss 清零 | 启动汇编代码 | 自动（Reset_Handler） |
| 跳转 main | 启动汇编代码 | 自动（#[entry]） |
| FPU 使能 | `SCB->CPACR \|= ...` | 自动（'hf' 目标） |
| MPU 配置 | `mpu_config()` | `hal::mpu::configure()` |
| Cache 使能 | `cache_enable()` | `hal::cache::enable_*()` |
| 时钟配置 | `SystemClock_Config()` | `hal::rcc::apply_config()` |

---

## 系统初始化流程

### C SDK 初始化流程（参考）

```
启动 (Reset_Handler)
    │
    ├─> SystemInit()                           [system_bf0_ap.c]
    │    ├─> 1. 设置中断向量表 (SCB->VTOR)
    │    ├─> 2. 使能协处理器 (CP0/CP1/CP2/FPU)
    │    ├─> 3. hw_preinit0()                  [用户钩子，默认空]
    │    ├─> 4. mpu_config()                   [配置 MPU 和缓存]
    │    ├─> 5. boot_images()                  [启动 LCPU（如果需要）]
    │    ├─> 6. cache_enable()                 [使能 I-Cache 和 D-Cache]
    │    ├─> 7. SystemPowerOnModeInit()        [弱符号，默认空]
    │    └─> 8. SystemCoreClock = SYSTEM_CLOCK
    │
    ├─> __libc_init_array()                    [C++ 全局对象构造]
    │
    └─> main()
         │
         └─> rtthread_startup()                [RT-Thread 启动]
              │
              ├─> rt_application_init_power_on_mode()  [实际的启动模式检测]
              │    └─> [两级检测：AON + PMUC]
              │
              ├─> rt_hw_board_init()
              │    ├─> HAL_Init()              [HAL 层初始化]
              │    │    ├─> HAL_PreInit()      [用户钩子]
              │    │    ├─> HAL_RCC_CalibrateRC48()   [校准 RC48]
              │    │    ├─> HAL_PostMspInit()  [用户钩子]
              │    │    ├─> HAL_RCC_Init()     [RCC 初始化]
              │    │    └─> HAL_PMU_Init()     [PMU 初始化]
              │    │
              │    └─> SystemClock_Config()    [用户时钟配置]
              │
              ├─> rt_system_timer_init()
              ├─> rt_system_scheduler_init()
              └─> rt_system_scheduler_start()
```

### Rust HAL 初始化流程（使用 cortex-m-rt）

```
启动 (Reset)
    │
    ├─> cortex-m-rt::Reset_Handler             [自动生成]
    │    ├─> 初始化 .data 段                   [自动]
    │    ├─> 清零 .bss 段                      [自动]
    │    ├─> 设置 VTOR                         [自动]
    │    ├─> 调用 pre_init()                   [可选钩子]
    │    │    └─> 使能 CP0/CP1/CP2             [用户实现]
    │    └─> 跳转到 main()
    │
    └─> #[entry] fn main()                     [用户实现]
         │
         ├─> MPU 配置                          [hal::mpu::configure()]
         ├─> Cache 使能                        [hal::cache::enable_*()]
         ├─> 启动模式检测                       [hal::rcc::init_power_on_mode_full()]
         ├─> 时钟配置                          [hal::rcc::apply_clock_config()]
         ├─> 外设初始化                        [GPIO, UART, etc.]
         └─> 主循环
```

### 关键差异对比

| 阶段 | C SDK | Rust HAL (cortex-m-rt) |
|------|-------|----------------------|
| 向量表 | `SystemInit()` 中手动设置 | cortex-m-rt 自动设置 |
| 内存初始化 | 汇编启动代码 | cortex-m-rt 自动 |
| 协处理器使能 | `SystemInit()` | `pre_init()` 钩子 |
| MPU/Cache | `SystemInit()` | `main()` 开始时 |
| 启动模式检测 | `SystemPowerOnModeInit()` + `rt_application_init_power_on_mode()` | `main()` 中调用一次完整检测 |
| 时钟配置 | `HAL_Init()` + `SystemClock_Config()` | `main()` 中一次性配置 |
| RTOS 启动 | RT-Thread | 可选（RTIC、Embassy 等） |

### SF32LB52X 特殊之处

1. **无 BOR 使能**：
   - 56X/58X 会在 `SystemInit()` 中调用 `HAL_PMU_ENABLE_BOR()`
   - 52X 不需要此步骤

2. **SystemPowerOnModeInit 是弱符号**：
   - 在 `system_bf0_ap.c` 中默认为空实现
   - 实际实现在 `middleware/system/bf0_pm.c` 中（需要 RT-Thread）

3. **HAL_RCC_Init 特殊配置**：
   ```c
   #if defined(SF32LB52X)
       // 配置深度 WFI 时钟
       HAL_RCC_HCPU_DeepWFIClockSelect(true, RCC_SYSCLK_HRC48);
       HAL_RCC_HCPU_SetDeepWFIDiv(12, 0, 0);
       
       // 选择 RC48 作为外设时钟源（已校准）
       HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_HP_PERI, RCC_CLK_PERI_HRC48);
   #endif
   ```

---

## 启动模式检测

### 两级检测机制详解

#### 第一级：AON 寄存器检测

**位置**：`SystemPowerOnModeInit()` （在 `middleware/system/bf0_pm.c`）

**寄存器**：`HPSYS_AON.PMR` (0x40000000)

```c
void SystemPowerOnModeInit(void) {
    uint32_t mode;
    
    // 读取 HPSYS_AON.PMR.MODE [1:0]
    mode = HAL_HPAON_GET_POWER_MODE();  
    // 等价于: (hwp_hpsys_aon->PMR & HPSYS_AON_PMR_MODE_Msk) >> HPSYS_AON_PMR_MODE_Pos
    
    g_pwron_mode = PM_COLD_BOOT;  // 默认
    if (AON_PMR_STANDBY == mode) {  // mode == 3
        g_pwron_mode = PM_STANDBY_BOOT;
        
        // 待机恢复的快速路径
        HAL_HPAON_ENABLE_PAD();
        pm_pin_restore();              // 恢复 GPIO/PINMUX
        ram_ro_reload();               // 重新加载只读数据
        HAL_Delay_us(0);               // 重置延时计数器
        HAL_HPAON_WakeCore(CORE_ID_LCPU);  // 唤醒 LCPU
        HAL_Init();                    // HAL 初始化
        rt_hw_interrupt_disable();
        SystemClock_Config();          // 恢复时钟
        rt_hw_systick_init();
        rt_hw_cfg_pendsv_pri();
        restore_context();             // 恢复上下文并跳转（不返回）
    }
}
```

**PMR.MODE 可能的值**：
```c
#define AON_PMR_ACTIVE       0  // 活动模式
#define AON_PMR_LIGHT_SLEEP  1  // 轻度睡眠
#define AON_PMR_DEEP_SLEEP   2  // 深度睡眠
#define AON_PMR_STANDBY      3  // 待机模式
```

**限制**：只能检测出 `STANDBY_BOOT`，其他模式暂时标记为 `COLD_BOOT`。

#### 第二级：PMUC 寄存器检测

**位置**：`rt_application_init_power_on_mode()` （在 `middleware/system/bf0_pm.c`）

**寄存器**：`PMUC.CR` (0x40001000)

```c
void rt_application_init_power_on_mode(void) {
    PMU_BootModeTypeDef pmu_boot_mode;
    uint32_t pmu_wakeup_src;
    
    // 只有第一级检测为 COLD_BOOT 才需要进一步检测
    if (PM_COLD_BOOT == g_pwron_mode) {
        if (HAL_OK == HAL_PMU_CheckBootMode(&pmu_boot_mode, &pmu_wakeup_src)) {
            if (PMU_SHUTDOWN_BOOT == pmu_boot_mode) {
                g_pwron_mode = PM_SHUTDOWN_BOOT;
            } else if (PMU_HIBERNATE_BOOT == pmu_boot_mode) {
                g_pwron_mode = PM_HIBERNATE_BOOT;
            } else if (PMU_REBOOT_BOOT == pmu_boot_mode) {
                g_pwron_mode = PM_REBOOT_BOOT;
            }
            g_wakeup_src = pmu_wakeup_src;
        }
    }
}
```

**HAL_PMU_CheckBootMode 实现**：

```c
HAL_StatusTypeDef HAL_PMU_CheckBootMode(PMU_BootModeTypeDef *boot_mode, uint32_t *wakeup_src) {
    if (hwp_pmuc->CR & PMUC_CR_HIBER_EN) {
        // 从休眠/关机模式启动
        if (hwp_pmuc->CR & PMUC_CR_SEL_LPCLK) {
            *boot_mode = PMU_HIBERNATE_BOOT;  // 使用 LXT32（32.768KHz 晶振）
        } else {
            *boot_mode = PMU_SHUTDOWN_BOOT;   // 使用 LRC10（10KHz RC）
        }
        hwp_pmuc->CR &= ~PMUC_CR_HIBER_EN;    // 清除标志
    } else {
        *boot_mode = PMU_COLD_BOOT;
        if (hwp_pmuc->CR & PMUC_CR_REBOOT) {
            *boot_mode = PMU_REBOOT_BOOT;
            hwp_pmuc->CR &= ~PMUC_CR_REBOOT;  // 清除标志
        }
    }
    
    // 读取并清除唤醒源
    *wakeup_src = hwp_pmuc->WSR;
    if (*wakeup_src & PMUC_WSR_RTC) {
        hwp_rtc->ISR &= ~RTC_ISR_ALRMF;       // 清除 RTC 闹钟标志
    }
    hwp_pmuc->WCR = *wakeup_src;              // 清除唤醒源
    
    return HAL_OK;
}
```

### 启动模式总结

| 模式 | 检测阶段 | 寄存器 | 判断条件 |
|-----|---------|--------|----------|
| `StandbyBoot` | 第一级 | `HPSYS_AON.PMR.MODE` | == 3 |
| `ColdBoot` | 第二级 | `PMUC.CR` | `HIBER_EN==0` && `REBOOT==0` |
| `HibernateBoot` | 第二级 | `PMUC.CR` | `HIBER_EN==1` && `SEL_LPCLK==1` |
| `ShutdownBoot` | 第二级 | `PMUC.CR` | `HIBER_EN==1` && `SEL_LPCLK==0` |
| `RebootBoot` | 第二级 | `PMUC.CR` | `REBOOT==1` |

---

## 时钟系统

### SF32LB52X 时钟架构

```
时钟源                      时钟树                          外设
┌─────────────┐           ┌──────────┐                  ┌─────────┐
│ HXT48       │──────────>│ SYSCLK   │──────HDIV────────>│ HCLK    │
│ (48MHz 晶振) │           │ MUX      │                  │(AHB总线) │
└─────────────┘           │          │       ├──PDIV1───>│ PCLK1   │
                          │          │       │          │(APB1)    │
┌─────────────┐           │          │       │          └─────────┘
│ HRC48       │──────────>│          │       └──PDIV2───>┌─────────┐
│ (48MHz RC)  │           │          │                  │ PCLK2   │
└─────────────┘           │          │                  │(APB2)    │
                          │          │                  └─────────┘
┌─────────────┐           │          │
│ DLL1        │──────────>│          │
│ (可配置倍频) │           │          │
└─────────────┘           │          │
                          │          │
┌─────────────┐           │          │                  ┌─────────┐
│ DBL96       │──────────>│          │                  │ PERI_CLK│
│ (96MHz)     │           └──────────┘                  │(外设)    │
└─────────────┘                                        └─────────┘
                          ┌──────────┐
┌─────────────┐           │ PERI_CLK │
│ DLL2        │──────────>│ MUX      │
│ (可配置倍频) │           │          │
└─────────────┘           └──────────┘
```

### 时钟源详细说明

#### 高速时钟源

**HRC48 (High-speed RC 48MHz)**：
- 内部 RC 振荡器
- 默认频率：48 MHz（需要校准）
- 精度：经校准后可达 ±1%
- 启动时间：<10 µs
- 功耗：约 200 µA

**HXT48 (High-speed XTAL 48MHz)**：
- 外部 48 MHz 晶振
- 精度：取决于晶振（通常 ±20ppm）
- 启动时间：~1 ms
- 功耗：约 400 µA
- 需要外部晶振和负载电容

**DLL1/DLL2 (Delay Locked Loop)**：
- 输入：HRC48 或 HXT48
- 倍频范围：1x ~ 16x
- 可选 2 分频输入和输出
- 最高输出：192 MHz（48MHz × 4）
- 启动时间：~50 µs
- 用途：系统时钟倍频

**DBL96 (96MHz Doubler)**：
- 固定 96 MHz
- 从 HRC48 或 HXT48 倍频而来

#### 低速时钟源

**LRC10 (Low-speed RC 10KHz)**：
- 内部 10 KHz RC 振荡器
- 精度：±20%
- 超低功耗：<1 µA
- 用于深度睡眠和关机模式

**LXT32 (Low-speed XTAL 32.768KHz)**：
- 外部 32.768 KHz 晶振
- 高精度：±20ppm（典型）
- 功耗：约 1 µA
- 用于 RTC 和精确唤醒
- 需要外部晶振

**LRC32 (Low-speed RC 32KHz)**：
- 内部 32 KHz RC 振荡器
- 精度：±10%
- 功耗：约 0.5 µA

### 典型时钟配置

#### 配置 1：高性能（192 MHz）

```c
void SystemClock_Config_HighPerf(void) {
    // 1. 使能外部 48MHz 晶振
    HAL_HPAON_EnableXT48();
    while (!HAL_HPAON_XTReady()) {}
    
    // 2. 配置 DLL1：48MHz × 4 = 192MHz
    HAL_PMU_EnableDLL(1);
    HAL_RCC_ConfigDLL1(false, false, DLL_STG_MUL4);  // no div2, 4x
    
    // 3. 选择 DLL1 作为系统时钟
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_SYS, RCC_SYSCLK_DLL1);
    
    // 4. 配置分频器
    // HCLK = 192MHz / 1 = 192MHz
    // PCLK1 = 192MHz / 1 = 192MHz  
    // PCLK2 = 192MHz / 16 = 12MHz
    HAL_RCC_HCPU_SetDiv(1, 1, 16);
    
    // 5. 外设时钟使用 HXT48
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_HP_PERI, RCC_CLK_PERI_HXT48);
    
    // 6. 低功耗时钟使用 LXT32（高精度）
    HAL_PMU_EnableXTAL32();
    HAL_PMU_LpCLockSelect(PMU_LPCLK_XT32);
    
    // 7. 启动全局定时器
    HAL_HPAON_StartGTimer();
    
    // 更新系统时钟变量
    SystemCoreClock = 192000000;
}
```

**结果**：
- SYSCLK：192 MHz
- HCLK：192 MHz
- PCLK1：192 MHz
- PCLK2：12 MHz

#### 配置 2：平衡功耗（96 MHz）

```c
void SystemClock_Config_Balanced(void) {
    // 1. 校准 HRC48
    HAL_RCC_CalibrateRC48();
    
    // 2. 配置 DLL1：48MHz × 2 = 96MHz
    HAL_PMU_EnableDLL(1);
    HAL_RCC_ConfigDLL1(false, false, DLL_STG_MUL2);
    
    // 3. 选择 DLL1 作为系统时钟
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_SYS, RCC_SYSCLK_DLL1);
    
    // 4. 配置分频器
    HAL_RCC_HCPU_SetDiv(1, 2, 8);  // HCLK=96M, PCLK1=48M, PCLK2=12M
    
    // 5. 外设时钟使用 HRC48
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_HP_PERI, RCC_CLK_PERI_HRC48);
    
    // 6. 低功耗时钟使用 LRC32（省功耗）
    HAL_PMU_EnableRC32K(1);
    HAL_PMU_LpCLockSelect(PMU_LPCLK_RC32);
    
    SystemCoreClock = 96000000;
}
```

#### 配置 3：低功耗（48 MHz）

```c
void SystemClock_Config_LowPower(void) {
    // 1. 校准 HRC48
    HAL_RCC_CalibrateRC48();
    
    // 2. 直接使用 HRC48（无倍频）
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_SYS, RCC_SYSCLK_HRC48);
    
    // 3. 配置分频器
    HAL_RCC_HCPU_SetDiv(1, 1, 4);  // HCLK=48M, PCLK1=48M, PCLK2=12M
    
    // 4. 外设时钟使用 HRC48
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_HP_PERI, RCC_CLK_PERI_HRC48);
    
    // 5. 低功耗时钟使用 LRC10（最低功耗）
    HAL_PMU_LpCLockSelect(PMU_LPCLK_RC10);
    
    SystemCoreClock = 48000000;
}
```

### SF32LB52X 特殊时钟配置

#### 深度 WFI 时钟配置

SF32LB52X 在进入深度睡眠（WFI）时可以自动切换到低速时钟以降低功耗：

```c
// 在 HAL_RCC_Init() 中自动配置
#if defined(SF32LB52X)
    // 使能深度 WFI 自动时钟切换
    HAL_RCC_HCPU_DeepWFIClockSelect(
        true,                // enable
        RCC_SYSCLK_HRC48     // 切换到 HRC48
    );
    
    // 配置深度 WFI 分频器
    HAL_RCC_HCPU_SetDeepWFIDiv(
        12,  // HDIV = 12，HRC48/12 = 4MHz
        0,   // PDIV1
        0    // PDIV2
    );
#endif
```

这样在执行 `WFI` 指令时，系统会自动从高速时钟切换到 4MHz，降低功耗。

---

## PAC 需求清单

为了实现完整的 SF32LB52X HAL，需要以下 PAC（Peripheral Access Crate）外设定义：

### 必需的核心外设

#### 1. HPSYS_AON (Always-On 控制器)

**寄存器**：
```rust
pub struct HPSYS_AON {
    pub pmr: PMR,        // Power Mode Register
    pub cr1: CR1,        // Control Register 1 (PIN 配置)
    pub cr2: CR2,        // Control Register 2
    pub cr3: CR3,        // Control Register 3
    pub acr: ACR,        // Analog Control Register (晶振控制)
    pub lscr: LSCR,      // Light Sleep Control
    pub dscr: DSCR,      // Deep Sleep Control
    pub sbcr: SBCR,      // Standby Control
    pub wer: WER,        // Wakeup Enable Register
    pub wsr: WSR,        // Wakeup Status Register
    pub wcr: WCR,        // Wakeup Clear Register
    pub issr: ISSR,      // Isolation Status Register
    pub anacr: ANACR,    // Analog Control Register
    pub gtimr: GTIMR,    // Global Timer Register
}
```

**关键位域**：
```rust
// PMR.MODE [1:0]
pub enum PowerMode {
    Active = 0,
    LightSleep = 1,
    DeepSleep = 2,
    Standby = 3,
}

// ACR 寄存器
pub struct ACR {
    pub hxt48_req: bool,    // HXT48 请求
    pub hxt48_rdy: bool,    // HXT48 就绪
    pub hrc48_en: bool,     // HRC48 使能
    // ... 其他位
}
```

#### 2. HPSYS_RCC (复位和时钟控制)

**寄存器**：
```rust
pub struct HPSYS_RCC {
    pub csr: CSR,        // Clock Source Register
    pub cfgr: CFGR,      // Configuration Register
    pub dll1cr: DLL1CR,  // DLL1 Control Register
    pub dll2cr: DLL2CR,  // DLL2 Control Register
    pub cgr: [CGR; 4],   // Clock Gate Registers
    pub rstr: [RSTR; 4], // Reset Registers
    pub dcr: DCR,        // Divider Control Register
    // ... 其他寄存器
}
```

**关键位域**：
```rust
// CSR.SEL_SYS [2:0]
pub enum SysClkSel {
    Hrc48 = 0,
    Hxt48 = 1,
    Dbl96 = 2,
    Dll1 = 3,
    Wdt = 4,
}

// CSR.SEL_PERI [1:0]
pub enum PeriClkSel {
    Hrc48 = 0,
    Hxt48 = 1,
    Dll2 = 2,
}

// DLL1CR
pub struct DLL1CR {
    pub stg: u8,         // Stage [3:0]: 倍频系数
    pub in_div2: bool,   // 输入 2 分频
    pub div2: bool,      // 输出 2 分频
    pub en: bool,        // 使能
    pub rdy: bool,       // 就绪（只读）
}
```

#### 3. PMUC (电源管理单元控制器)

**寄存器**：
```rust
pub struct PMUC {
    pub cr: CR,          // Control Register
    pub wer: WER,        // Wakeup Enable Register
    pub wsr: WSR,        // Wakeup Status Register
    pub wcr: WCR,        // Wakeup Clear Register
    pub lxt_cr: LXT_CR,  // LXT Control Register
    pub hrc_cr: HRC_CR,  // HRC Control Register
    pub lrc_cr: LRC_CR,  // LRC Control Register
    // ... 其他寄存器
}
```

**关键位域**：
```rust
// CR 寄存器
pub struct CR {
    pub hiber_en: bool,      // Hibernate 使能标志
    pub sel_lpclk: bool,     // 低功耗时钟选择（0=LRC10, 1=LXT32）
    pub reboot: bool,        // Reboot 标志
    pub dll1_en: bool,       // DLL1 使能
    pub dll2_en: bool,       // DLL2 使能
    // ... 其他位
}

// WSR 唤醒源
pub struct WSR {
    pub rtc: bool,           // RTC 唤醒
    pub pin0: bool,          // PIN0 唤醒
    pub pin1: bool,          // PIN1 唤醒
    // ... 其他唤醒源
}
```

#### 4. RTC (实时时钟)

**寄存器**：
```rust
pub struct RTC {
    pub tr: TR,          // Time Register
    pub dr: DR,          // Date Register
    pub cr: CR,          // Control Register
    pub isr: ISR,        // Interrupt/Status Register
    pub alrmr: ALRMR,    // Alarm Register
    pub wpr: WPR,        // Write Protection Register
    // ... 其他寄存器
}
```

### 需要的外设（按优先级）

#### 优先级 1：基础通信

1. **GPIO1/GPIO2**：GPIO 控制
2. **UART1-4**：串口通信
3. **SPI1-4**：SPI 通信
4. **I2C1-4**：I2C 通信

#### 优先级 2：定时器和 PWM

5. **TIM1-4**：通用定时器
6. **ATIM1-2**：高级定时器
7. **LPTIM1-2**：低功耗定时器

#### 优先级 3：模数转换

8. **GPADC**：通用 ADC
9. **DAC**：数模转换器

#### 优先级 4：存储和DMA

10. **DMAC1/2**：DMA 控制器
11. **QSPI1-4**：Quad SPI（Flash 接口）
12. **SD/SDIO**：SD 卡接口

#### 优先级 5：特殊外设

13. **LCD_IF**：LCD 接口
14. **I2S**：音频接口
15. **USB**：USB 接口
16. **CAN**：CAN 总线

### PAC 生成建议

使用 `svd2rust` 从 SVD 文件生成：

```bash
# 1. 生成基础 PAC
svd2rust -i sf32lb52x.svd

# 2. 格式化代码
form -i lib.rs -o src/

# 3. 构建
cargo build --release
```

**SVD 文件需求**：
- 基于 `drivers/cmsis/sf32lb52x/*.h` 头文件
- 包含所有寄存器定义和位域
- 正确的内存映射地址
- 中断向量表

---

## Rust 实现路线图

### 第一阶段：基础框架（2-3 周）

**目标**：建立项目结构和最小可运行系统

1. **PAC 生成**：
   - [ ] 创建 SF32LB52X SVD 文件
   - [ ] 生成 PAC crate (`sf32lb52x-pac`)
   - [ ] 验证寄存器访问

2. **HAL 基础结构**：
   - [ ] 创建 HAL crate (`sf32lb52x-hal`)
   - [ ] 定义 PAC re-export
   - [ ] 实现 `Peripherals` 单例

3. **系统初始化**：
   - [ ] `SystemInit` 等效实现
   - [ ] MPU 配置
   - [ ] Cache 控制
   - [ ] 中断向量表

**输出**：能够启动并进入 `main()` 的最小系统

### 第二阶段：时钟和电源管理（2-3 周）

**目标**：实现完整的时钟配置和启动模式检测

1. **时钟系统**：
   - [ ] RCC 模块实现
   - [ ] 时钟源选择（HRC48, HXT48, DLL）
   - [ ] 分频器配置
   - [ ] RC48 校准算法

2. **启动模式检测**：
   - [ ] 两级检测实现
   - [ ] AON 寄存器读取
   - [ ] PMUC 寄存器检测
   - [ ] 唤醒源处理

3. **电源管理**：
   - [ ] PMU 初始化
   - [ ] 低功耗时钟选择
   - [ ] 待机模式支持（基础）

**输出**：可配置时钟系统，支持启动模式检测

### 第三阶段：GPIO 和串口（1-2 周）

**目标**：实现基本的输入输出功能

1. **GPIO**：
   - [ ] GPIO HAL 实现
   - [ ] embedded-hal traits
   - [ ] 中断支持

2. **UART**：
   - [ ] UART 驱动
   - [ ] embedded-hal serial traits
   - [ ] 串口日志输出

**输出**：LED 闪烁示例，串口打印

### 第四阶段：定时器和 PWM（1-2 周）

**目标**：实现定时功能和 PWM 输出

1. **定时器**：
   - [ ] 基础定时器 HAL
   - [ ] embedded-hal timer traits
   - [ ] 延时函数

2. **PWM**：
   - [ ] PWM 输出
   - [ ] embedded-hal pwm traits

**输出**：定时器中断示例，PWM 示例

### 第五阶段：通信外设（2-3 周）

**目标**：实现 SPI 和 I2C 通信

1. **SPI**：
   - [ ] SPI 主机模式
   - [ ] SPI 从机模式
   - [ ] DMA 支持

2. **I2C**：
   - [ ] I2C 主机模式
   - [ ] I2C 从机模式
   - [ ] 多主支持

**输出**：SPI Flash 示例，I2C 传感器示例

### 第六阶段：高级功能（3-4 周）

**目标**：实现高级外设和功能

1. **DMA**：
   - [ ] DMA 通道配置
   - [ ] DMA 流支持
   - [ ] 与外设集成

2. **ADC/DAC**：
   - [ ] ADC 单次转换
   - [ ] ADC 连续转换
   - [ ] DAC 输出

3. **待机恢复**：
   - [ ] 上下文保存
   - [ ] 快速恢复路径
   - [ ] RAM 保持

**输出**：完整的电源管理示例

### 第七阶段：测试和文档（持续）

**目标**：确保代码质量和可用性

1. **测试**：
   - [ ] 单元测试
   - [ ] 硬件在环测试
   - [ ] 示例程序

2. **文档**：
   - [ ] API 文档
   - [ ] 用户指南
   - [ ] 迁移指南

---

## 代码示例

### 示例 1：启动模式检测（完整实现）

```rust
// sifli-hal/src/rcc/power_mode.rs

use core::sync::atomic::{AtomicU8, Ordering};
use crate::pac::{HPSYS_AON, PMUC, RTC};

/// 启动模式枚举
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerOnMode {
    /// 冷启动 - 正常上电复位
    ColdBoot = 0,
    /// 待机唤醒 - 从待机模式唤醒
    StandbyBoot = 1,
    /// 休眠唤醒 - 使用 LXT32，RTC 精确
    HibernateBoot = 2,
    /// 关机唤醒 - 使用 LRC10，RTC 不精确
    ShutdownBoot = 3,
    /// 系统重启
    RebootBoot = 4,
}

/// 全局启动模式存储
static POWER_ON_MODE: AtomicU8 = AtomicU8::new(PowerOnMode::ColdBoot as u8);

/// 唤醒源标志
#[derive(Debug, Clone, Copy)]
pub struct WakeupSource {
    pub rtc: bool,
    pub pin0: bool,
    pub pin1: bool,
    pub pin2: bool,
    pub pin3: bool,
    pub pin4: bool,
    pub pin5: bool,
    pub pin6: bool,
    pub pin7: bool,
}

impl WakeupSource {
    pub fn from_wsr(wsr: u32) -> Self {
        Self {
            rtc: (wsr & (1 << 0)) != 0,
            pin0: (wsr & (1 << 1)) != 0,
            pin1: (wsr & (1 << 2)) != 0,
            pin2: (wsr & (1 << 3)) != 0,
            pin3: (wsr & (1 << 4)) != 0,
            pin4: (wsr & (1 << 5)) != 0,
            pin5: (wsr & (1 << 6)) != 0,
            pin6: (wsr & (1 << 7)) != 0,
            pin7: (wsr & (1 << 8)) != 0,
        }
    }
}

/// 初始化启动模式（第一阶段：AON 检测）
///
/// 安全性：此函数应在系统初始化早期调用，且只调用一次
pub unsafe fn init_power_on_mode_stage1() -> PowerOnMode {
    // 读取 HPSYS_AON.PMR.MODE
    let pmr = HPSYS_AON.pmr().read();
    let aon_mode = pmr.mode();
    
    let mode = if aon_mode == 3 {  // AON_PMR_STANDBY
        PowerOnMode::StandbyBoot
    } else {
        // 暂时标记为 ColdBoot，需要第二阶段检测
        PowerOnMode::ColdBoot
    };
    
    POWER_ON_MODE.store(mode as u8, Ordering::Release);
    
    debug!("Stage1: Power-on mode = {:?} (AON.PMR.MODE = {})", mode, aon_mode);
    
    mode
}

/// PMU 启动模式检测（第二阶段：PMUC 检测）
///
/// 返回：(启动模式, 唤醒源)
pub unsafe fn check_pmu_boot_mode() -> Option<(PowerOnMode, WakeupSource)> {
    let cr = PMUC.cr().read();
    let wsr = PMUC.wsr().read().bits();
    
    let mode = if cr.hiber_en() {
        // 从休眠/关机模式启动
        if cr.sel_lpclk() {
            PowerOnMode::HibernateBoot  // 使用 LXT32
        } else {
            PowerOnMode::ShutdownBoot   // 使用 LRC10
        }
    } else if cr.reboot() {
        PowerOnMode::RebootBoot
    } else {
        PowerOnMode::ColdBoot
    };
    
    // 清除 PMUC 标志
    if cr.hiber_en() {
        PMUC.cr().modify(|_, w| w.hiber_en().clear_bit());
    }
    if cr.reboot() {
        PMUC.cr().modify(|_, w| w.reboot().clear_bit());
    }
    
    // 清除 RTC 闹钟标志
    let wakeup_src = WakeupSource::from_wsr(wsr);
    if wakeup_src.rtc {
        RTC.isr().modify(|_, w| w.alrmf().clear_bit());
    }
    
    // 清除唤醒源
    PMUC.wcr().write(|w| unsafe { w.bits(wsr) });
    
    debug!("Stage2: PMU boot mode = {:?}, wakeup = {:?}", mode, wakeup_src);
    
    Some((mode, wakeup_src))
}

/// 完整的启动模式初始化（两阶段）
pub unsafe fn init_power_on_mode_full() -> (PowerOnMode, Option<WakeupSource>) {
    // 阶段 1：AON 检测
    let stage1_mode = init_power_on_mode_stage1();
    
    // 如果是待机唤醒，不需要第二阶段
    if stage1_mode == PowerOnMode::StandbyBoot {
        return (stage1_mode, None);
    }
    
    // 阶段 2：PMUC 精确检测
    if let Some((mode, wakeup)) = check_pmu_boot_mode() {
        POWER_ON_MODE.store(mode as u8, Ordering::Release);
        (mode, Some(wakeup))
    } else {
        (PowerOnMode::ColdBoot, None)
    }
}

/// 获取当前启动模式
pub fn get_power_on_mode() -> PowerOnMode {
    let mode = POWER_ON_MODE.load(Ordering::Acquire);
    match mode {
        0 => PowerOnMode::ColdBoot,
        1 => PowerOnMode::StandbyBoot,
        2 => PowerOnMode::HibernateBoot,
        3 => PowerOnMode::ShutdownBoot,
        4 => PowerOnMode::RebootBoot,
        _ => PowerOnMode::ColdBoot,
    }
}

/// 检查是否为待机唤醒
#[inline]
pub fn is_standby_boot() -> bool {
    get_power_on_mode() == PowerOnMode::StandbyBoot
}

/// 检查是否为冷启动
#[inline]
pub fn is_cold_boot() -> bool {
    get_power_on_mode() == PowerOnMode::ColdBoot
}
```

### 示例 2：时钟配置（高性能模式）

```rust
// sifli-hal/src/rcc/config.rs

use crate::pac::{HPSYS_AON, HPSYS_RCC, PMUC};
use crate::time::Hertz;

/// DLL 倍频系数
#[repr(u8)]
pub enum DllStage {
    Mul1 = 0,
    Mul2 = 1,
    Mul3 = 2,
    Mul4 = 3,
    Mul5 = 4,
    Mul6 = 5,
    Mul7 = 6,
    Mul8 = 7,
    Mul9 = 8,
    Mul10 = 9,
    Mul11 = 10,
    Mul12 = 11,
    Mul13 = 12,
    Mul14 = 13,
    Mul15 = 14,
    Mul16 = 15,
}

/// DLL 配置
pub struct DllConfig {
    pub in_div2: bool,      // 输入 2 分频
    pub stage: DllStage,    // 倍频系数
    pub div2: bool,         // 输出 2 分频
}

impl DllConfig {
    /// 计算 DLL 输出频率
    pub fn calc_freq(&self, input_freq: Hertz) -> Hertz {
        let mut freq = input_freq.0;
        
        if self.in_div2 {
            freq /= 2;
        }
        
        freq *= (self.stage as u32 + 1);
        
        if self.div2 {
            freq /= 2;
        }
        
        Hertz(freq)
    }
}

/// 系统时钟源
pub enum SysClkSource {
    Hrc48,
    Hxt48,
    Dbl96,
    Dll1,
}

/// 外设时钟源
pub enum PeriClkSource {
    Hrc48,
    Hxt48,
    Dll2,
}

/// 低功耗时钟源
pub enum LpClkSource {
    Lrc10,   // 10 KHz RC
    Lxt32,   // 32.768 KHz 晶振
    Lrc32,   // 32 KHz RC
}

/// 时钟配置
pub struct ClockConfig {
    pub sysclk_src: SysClkSource,
    pub peri_src: PeriClkSource,
    pub lp_src: LpClkSource,
    pub dll1: Option<DllConfig>,
    pub dll2: Option<DllConfig>,
    pub hclk_div: u8,    // HCLK 分频器 (1-256)
    pub pclk1_div: u8,   // PCLK1 分频器 (1, 2, 4, 8, 16, 32, 64, 128)
    pub pclk2_div: u8,   // PCLK2 分频器 (1, 2, 4, 8, 16, 32, 64, 128)
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            sysclk_src: SysClkSource::Hrc48,
            peri_src: PeriClkSource::Hrc48,
            lp_src: LpClkSource::Lrc10,
            dll1: None,
            dll2: None,
            hclk_div: 1,
            pclk1_div: 1,
            pclk2_div: 4,
        }
    }
}

impl ClockConfig {
    /// 高性能配置：192 MHz
    pub fn high_performance() -> Self {
        Self {
            sysclk_src: SysClkSource::Dll1,
            peri_src: PeriClkSource::Hxt48,
            lp_src: LpClkSource::Lxt32,
            dll1: Some(DllConfig {
                in_div2: false,
                stage: DllStage::Mul4,  // 48MHz × 4 = 192MHz
                div2: false,
            }),
            dll2: None,
            hclk_div: 1,
            pclk1_div: 1,
            pclk2_div: 16,
        }
    }
    
    /// 平衡配置：96 MHz
    pub fn balanced() -> Self {
        Self {
            sysclk_src: SysClkSource::Dll1,
            peri_src: PeriClkSource::Hrc48,
            lp_src: LpClkSource::Lrc32,
            dll1: Some(DllConfig {
                in_div2: false,
                stage: DllStage::Mul2,  // 48MHz × 2 = 96MHz
                div2: false,
            }),
            dll2: None,
            hclk_div: 1,
            pclk1_div: 2,
            pclk2_div: 8,
        }
    }
    
    /// 低功耗配置：48 MHz
    pub fn low_power() -> Self {
        Self {
            sysclk_src: SysClkSource::Hrc48,
            peri_src: PeriClkSource::Hrc48,
            lp_src: LpClkSource::Lrc10,
            dll1: None,
            dll2: None,
            hclk_div: 1,
            pclk1_div: 1,
            pclk2_div: 4,
        }
    }
}

/// 应用时钟配置
pub unsafe fn apply_clock_config(config: &ClockConfig) -> Result<Clocks, ClockError> {
    // 1. 使能并等待 HXT48（如果需要）
    if matches!(config.sysclk_src, SysClkSource::Hxt48 | SysClkSource::Dll1) ||
       matches!(config.peri_src, PeriClkSource::Hxt48) {
        enable_hxt48()?;
    }
    
    // 2. 配置 DLL1（如果需要）
    if let Some(dll1_cfg) = &config.dll1 {
        configure_dll1(dll1_cfg)?;
    }
    
    // 3. 配置 DLL2（如果需要）
    if let Some(dll2_cfg) = &config.dll2 {
        configure_dll2(dll2_cfg)?;
    }
    
    // 4. 选择系统时钟源
    select_sysclk(&config.sysclk_src)?;
    
    // 5. 配置分频器
    configure_dividers(config.hclk_div, config.pclk1_div, config.pclk2_div)?;
    
    // 6. 选择外设时钟源
    select_periclk(&config.peri_src)?;
    
    // 7. 配置低功耗时钟
    configure_lpclk(&config.lp_src)?;
    
    // 8. 计算并返回实际时钟频率
    calculate_clocks(config)
}

/// 时钟频率结构
#[derive(Debug, Clone, Copy)]
pub struct Clocks {
    pub sysclk: Hertz,
    pub hclk: Hertz,
    pub pclk1: Hertz,
    pub pclk2: Hertz,
    pub peri_clk: Hertz,
}

unsafe fn enable_hxt48() -> Result<(), ClockError> {
    // 请求 HXT48
    HPSYS_AON.acr().modify(|_, w| w.hxt48_req().set_bit());
    
    // 等待就绪（超时 10ms）
    let timeout = 10_000;  // 假设 1us 延时单位
    for _ in 0..timeout {
        if HPSYS_AON.acr().read().hxt48_rdy().bit_is_set() {
            return Ok(());
        }
        cortex_m::asm::delay(48);  // 约 1us @ 48MHz
    }
    
    Err(ClockError::HxtTimeout)
}

unsafe fn configure_dll1(cfg: &DllConfig) -> Result<(), ClockError> {
    // 使能 DLL1
    PMUC.cr().modify(|_, w| w.dll1_en().set_bit());
    
    // 配置 DLL1
    HPSYS_RCC.dll1cr().write(|w| {
        w.stg().bits(cfg.stage as u8)
         .in_div2().bit(cfg.in_div2)
         .div2().bit(cfg.div2)
         .en().set_bit()
    });
    
    // 等待锁定（超时 100us）
    let timeout = 100;
    for _ in 0..timeout {
        if HPSYS_RCC.dll1cr().read().rdy().bit_is_set() {
            return Ok(());
        }
        cortex_m::asm::delay(48);
    }
    
    Err(ClockError::DllTimeout)
}

unsafe fn select_sysclk(src: &SysClkSource) -> Result<(), ClockError> {
    HPSYS_RCC.csr().modify(|_, w| {
        w.sel_sys().bits(match src {
            SysClkSource::Hrc48 => 0,
            SysClkSource::Hxt48 => 1,
            SysClkSource::Dbl96 => 2,
            SysClkSource::Dll1 => 3,
        })
    });
    
    Ok(())
}

unsafe fn configure_dividers(hclk_div: u8, pclk1_div: u8, pclk2_div: u8) -> Result<(), ClockError> {
    // 验证分频值
    if hclk_div == 0 || hclk_div > 256 {
        return Err(ClockError::InvalidDivider);
    }
    
    let pdiv1 = match pclk1_div {
        1 => 0, 2 => 1, 4 => 2, 8 => 3,
        16 => 4, 32 => 5, 64 => 6, 128 => 7,
        _ => return Err(ClockError::InvalidDivider),
    };
    
    let pdiv2 = match pclk2_div {
        1 => 0, 2 => 1, 4 => 2, 8 => 3,
        16 => 4, 32 => 5, 64 => 6, 128 => 7,
        _ => return Err(ClockError::InvalidDivider),
    };
    
    HPSYS_RCC.dcr().modify(|_, w| unsafe {
        w.hdiv().bits(hclk_div)
         .pdiv1().bits(pdiv1)
         .pdiv2().bits(pdiv2)
    });
    
    Ok(())
}

#[derive(Debug)]
pub enum ClockError {
    HxtTimeout,
    DllTimeout,
    InvalidDivider,
}
```

### 示例 3：完整应用程序（使用 cortex-m-rt）

```rust
// examples/basic_init.rs

#![no_std]
#![no_main]

use cortex_m_rt::entry;
use panic_probe as _;
use defmt_rtt as _;
use sifli_hal as hal;

// 【早期初始化】在 .data/.bss 初始化之前
#[cortex_m_rt::pre_init]
unsafe fn pre_init() {
    use cortex_m::peripheral::SCB;
    let scb = &*SCB::PTR;
    
    // 使能 SF32LB52X 特定协处理器 (CP0/CP1/CP2)
    scb.cpacr.modify(|r| {
        r | (0b11 << 0)   // CP0
          | (0b11 << 2)   // CP1
          | (0b11 << 4)   // CP2
    });
    
    // 注意：FPU (CP10/CP11) 已由 cortex-m-rt 自动使能（thumbv8m.main-none-eabihf 目标）
    // 注意：此时不能访问全局变量！
}

// 【主函数】
#[entry]
fn main() -> ! {
    defmt::info!("SF32LB52X Rust HAL Example");
    
    unsafe {
        // 1. MPU 配置（必须在 Cache 之前）
        configure_mpu();
        defmt::info!("MPU configured");
        
        // 2. 使能 Cache
        enable_caches();
        defmt::info!("Caches enabled");
        
        // 3. 启动模式检测
        let (power_mode, wakeup_src) = hal::rcc::init_power_on_mode_full();
        defmt::info!("Power mode: {:?}", power_mode);
        if let Some(src) = wakeup_src {
            defmt::info!("Wakeup source: {:?}", src);
        }
        
        // 4. 时钟配置
        let clock_config = hal::rcc::ClockConfig::high_performance();
        let clocks = hal::rcc::apply_clock_config(&clock_config)
            .expect("Clock configuration failed");
        defmt::info!("Clocks configured: {:?}", clocks);
        
        // 5. 外设初始化
        app_init();
    }
    
    defmt::info!("Entering main loop");
    
    // 6. 主循环
    loop {
        // 应用逻辑
        cortex_m::asm::wfi();  // 等待中断
    }
}

// MPU 配置（基于 SF32LB52X HCPU）
unsafe fn configure_mpu() {
    use cortex_m::peripheral::MPU;
    
    let mpu = &*MPU::PTR;
    
    // 禁用 MPU
    mpu.ctrl.write(0);
    
    // 配置内存属性索引
    const ATTR_FLASH: u32 = 0;    // 代码，可缓存
    const ATTR_SRAM: u32 = 1;     // SRAM，不缓存
    const ATTR_DEVICE: u32 = 2;   // 外设，不缓存
    const ATTR_PSRAM: u32 = 3;    // PSRAM，可缓存
    
    // 区域 0：HPSYS ROM (64KB)
    mpu.rbar.write(0x00000000 | (1 << 4) | 0);  // 基地址，VALID，区域 0
    mpu.rlar.write(0x0000FFFF | (ATTR_FLASH << 1) | 1);  // 限制，属性，ENABLE
    
    // 区域 1：Flash (2MB)
    mpu.rbar.write(0x10000000 | (1 << 4) | 1);
    mpu.rlar.write(0x101FFFFF | (ATTR_FLASH << 1) | 1);
    
    // 区域 2：HPSYS RAM (2.5MB)
    mpu.rbar.write(0x20000000 | (1 << 4) | 2);
    mpu.rlar.write(0x2027FFFF | (ATTR_SRAM << 1) | 1);
    
    // 区域 3：外设 (512MB)
    mpu.rbar.write(0x40000000 | (1 << 4) | 3);
    mpu.rlar.write(0x5FFFFFFF | (ATTR_DEVICE << 1) | 1);
    
    // 区域 4：PSRAM (32MB，如果有)
    mpu.rbar.write(0x60000000 | (1 << 4) | 4);
    mpu.rlar.write(0x61FFFFFF | (ATTR_PSRAM << 1) | 1);
    
    // 使能 MPU (ENABLE | HFNMIENA)
    mpu.ctrl.write(0b101);
}

// Cache 使能
unsafe fn enable_caches() {
    use cortex_m::peripheral::SCB;
    let scb = &*SCB::PTR;
    
    // 使能 I-Cache
    scb.iciallu.write(0);
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
    scb.ccr.modify(|r| r | (1 << 17));
    
    // 使能 D-Cache
    scb.csselr.write(0);
    scb.dcisw.write(0);
    cortex_m::asm::dsb();
    scb.ccr.modify(|r| r | (1 << 16));
}

// 应用初始化
unsafe fn app_init() {
    // GPIO、UART 等外设初始化
    defmt::info!("Application initialized");
}

// 【异常处理】
#[cortex_m_rt::exception]
fn HardFault(ef: &cortex_m_rt::ExceptionFrame) -> ! {
    defmt::error!("HardFault at {:#010x}", ef.pc());
    loop {}
}
```

---

## 测试策略

### 单元测试

使用 `defmt-test` 进行硬件在环测试：

```rust
// tests/power_mode_detection.rs

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;
use sf32lb52x_hal as hal;

#[defmt_test::tests]
mod tests {
    use super::*;
    
    #[test]
    fn test_cold_boot_detection() {
        unsafe {
            let mode = hal::rcc::get_power_on_mode();
            defmt::assert_eq!(mode, hal::rcc::PowerOnMode::ColdBoot);
        }
    }
    
    #[test]
    fn test_aon_register_access() {
        use hal::pac::HPSYS_AON;
        
        unsafe {
            let pmr = HPSYS_AON.pmr().read();
            let mode = pmr.mode();
            
            // 冷启动时 mode 应该不等于 3 (STANDBY)
            defmt::assert_ne!(mode, 3);
        }
    }
}
```

### 集成测试示例

```rust
// examples/clock_config.rs

#![no_std]
#![no_main]

use cortex_m_rt::entry;
use panic_halt as _;
use sf32lb52x_hal::{self as hal, prelude::*};

#[entry]
fn main() -> ! {
    // 系统初始化
    unsafe { hal::system_init(); }
    
    // 测试不同时钟配置
    test_high_performance();
    test_balanced();
    test_low_power();
    
    loop {}
}

fn test_high_performance() {
    defmt::info!("Testing high performance clock...");
    
    let config = hal::rcc::ClockConfig::high_performance();
    unsafe {
        let clocks = hal::rcc::apply_clock_config(&config).unwrap();
        defmt::info!("SYSCLK: {} Hz", clocks.sysclk.0);
        defmt::assert_eq!(clocks.sysclk.0, 192_000_000);
    }
}
```

---

## 附录

### A. 寄存器地址速查表

| 外设 | 基地址 | 偏移 | 寄存器 | 说明 |
|-----|--------|------|--------|------|
| HPSYS_AON | 0x40000000 | 0x00 | PMR | 电源模式寄存器 |
| | | 0x10 | ACR | 模拟控制寄存器 |
| HPSYS_RCC | 0x40000100 | 0x00 | CSR | 时钟源选择 |
| | | 0x08 | DLL1CR | DLL1 控制 |
| | | 0x20 | DCR | 分频器控制 |
| PMUC | 0x40001000 | 0x00 | CR | 控制寄存器 |
| | | 0x08 | WSR | 唤醒状态 |
| RTC | 0x40002000 | 0x00 | TR | 时间寄存器 |

### B. 启动模式判断流程图

```
                    ┌──────────────┐
                    │   上电复位    │
                    └──────┬───────┘
                           │
                           ▼
                    ┌──────────────┐
                    │  读 AON.PMR  │
                    └──────┬───────┘
                           │
                    ┌──────▼───────┐
                    │ MODE == 3?   │
                    └──────┬───────┘
                           │
              ┌────────────┴────────────┐
              │ YES                  NO │
              ▼                         ▼
     ┌────────────────┐        ┌───────────────┐
     │  STANDBY_BOOT  │        │ 读 PMUC.CR    │
     │  (快速恢复)     │        └───────┬───────┘
     └────────────────┘                │
                                ┌──────▼───────┐
                                │ HIBER_EN==1? │
                                └──────┬───────┘
                                       │
                          ┌────────────┴────────────┐
                          │ YES                  NO │
                          ▼                         ▼
                   ┌─────────────┐         ┌───────────────┐
                   │ SEL_LPCLK?  │         │  REBOOT==1?   │
                   └──────┬──────┘         └───────┬───────┘
                          │                        │
                ┌─────────┴─────────┐     ┌────────┴────────┐
                │ 1           0     │     │ YES          NO │
                ▼                   ▼     ▼                 ▼
        ┌───────────────┐  ┌──────────────┐  ┌──────────┐  ┌──────────┐
        │HIBERNATE_BOOT │  │SHUTDOWN_BOOT │  │REBOOT_   │  │COLD_BOOT │
        │(LXT32精确)     │  │(LRC10不精确) │  │BOOT      │  │          │
        └───────────────┘  └──────────────┘  └──────────┘  └──────────┘
```

### C. 常见问题

#### Q1: 为什么需要两级检测？

**A**: AON 寄存器只能区分待机模式和其他模式。要区分冷启动、休眠、关机、重启等模式，必须读取 PMUC 寄存器。

#### Q2: SF32LB52X 和 SF32LB56X 的主要区别？

**A**: 
- 52X 无 BOR，56X 有
- 52X 无 NNACC，56X 有
- 52X 深度 WFI 有特殊配置
- 内存大小可能不同

#### Q3: 如何选择时钟配置？

**A**:
- 高性能应用：192 MHz（DLL × 4）
- 一般应用：96 MHz（DLL × 2）
- 低功耗应用：48 MHz（直接 HRC48）

#### Q4: Rust HAL 与 C SDK 的主要差异？

**A**:
- 类型安全：Rust 使用枚举和类型系统
- 所有权：防止资源冲突
- 零成本抽象：性能与 C 相当
- embedded-hal：统一的外设接口

---

---

## 相关资源

### cortex-m-rt 文档

- **官方文档**: https://docs.rs/cortex-m-rt/
- **GitHub**: https://github.com/rust-embedded/cortex-m
- **Embedded Rust Book**: https://docs.rust-embedded.org/book/

### 关键说明

> ⚠️ **重要提示**：本文档中的代码示例已经考虑了 `cortex-m-rt` 提供的功能。示例代码：
> - ✅ 使用 `#[cortex_m_rt::entry]` 而不是自定义 Reset_Handler
> - ✅ 使用 `#[cortex_m_rt::pre_init]` 进行早期初始化
> - ✅ **不再**手动设置 VTOR（cortex-m-rt 自动处理）
> - ✅ **不再**手动初始化 .data/.bss（cortex-m-rt 自动处理）
> - ✅ FPU 通过编译目标 `thumbv8m.main-none-eabihf` 自动使能
>
> 详细说明请参考：`docs/cortex-m-rt-integration.md`

---

**文档版本**: 1.1  
**最后更新**: 2025-01-15  
**适用芯片**: SF32LB52X 系列  
**SDK 版本**: SiFli-SDK latest  
**cortex-m-rt**: 0.7.x

