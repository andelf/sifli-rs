# SiFli SDK 时钟和 PMU 初始化流程详细分析

> 本文档分析 SiFli-SDK 中时钟和电源管理单元(PMU)的初始化流程，特别关注不同芯片型号的条件编译差异。

## 目录

- [概述](#概述)
- [芯片型号与条件编译](#芯片型号与条件编译)
- [启动模式检测机制](#启动模式检测机制)
- [SystemInit 流程](#systeminit-流程)
- [SystemPowerOnModeInit 详解](#systempoweronmodeinit-详解)
- [HAL_Init 流程](#hal_init-流程)
- [时钟配置流程](#时钟配置流程)
- [完整初始化时序图](#完整初始化时序图)

---

## 概述

SiFli SDK 的初始化流程主要涉及以下关键步骤：

1. **`SystemInit()`** - CMSIS 标准系统初始化函数
2. **`SystemPowerOnModeInit()`** - 检测启动模式（冷启动/待机唤醒等）
3. **`HAL_Init()`** - HAL 层初始化
4. **`SystemClock_Config()`** - 用户时钟配置

初始化流程在不同芯片型号和不同启动模式下有显著差异。

---

## 芯片型号与条件编译

### 支持的芯片型号

| 芯片型号 | 宏定义 | 核心类型 | 特点 |
|---------|--------|---------|------|
| SF32LB52X | `SF32LB52X` | Cortex-M33 | 基础型号 |
| SF32LB55X | `SF32LB55X` | Cortex-M33 | 带 NNACC |
| SF32LB56X | `SF32LB56X` | Cortex-M33 | 增强型 |
| SF32LB58X | `SF32LB58X` | Cortex-M33 + M55 | 双核，带 GPU 和 ACPU |

### 核心类型条件编译

```c
// HCPU - 主处理器（高性能 CPU）
#ifdef SOC_BF0_HCPU
  // HCPU 特定代码
#endif

// LCPU - 低功耗处理器
#ifdef SOC_BF0_LCPU
  // LCPU 特定代码
#endif

// ACPU - SF32LB58X 的辅助 CPU (Cortex-M55)
#ifdef SOC_BF0_ACPU
  // ACPU 特定代码
#endif
```

---

## 启动模式检测机制

### 启动模式类型

SDK 定义了 5 种启动模式（`pm_power_on_mode_t`）：

```c
typedef enum {
    PM_COLD_BOOT = 0,      // 冷启动 - 正常上电复位
    PM_STANDBY_BOOT,       // 待机唤醒 - 从待机模式唤醒
    PM_HIBERNATE_BOOT,     // 休眠唤醒 - 使用 LXT32，RTC 精确
    PM_SHUTDOWN_BOOT,      // 关机唤醒 - 使用 LRC10，RTC 不精确
    PM_REBOOT_BOOT         // 系统重启
} pm_power_on_mode_t;
```

### 两级检测机制

启动模式检测分为**两个阶段**：

#### 阶段 1：AON 寄存器检测（粗略）

在 `SystemPowerOnModeInit()` 中执行：

```c
uint32_t mode = HAL_HPAON_GET_POWER_MODE();  // 读取 HPSYS_AON.PMR.MODE

if (AON_PMR_STANDBY == mode) {
    g_pwron_mode = PM_STANDBY_BOOT;  // 确定是待机唤醒
} else {
    g_pwron_mode = PM_COLD_BOOT;     // 暂时标记为冷启动（需进一步判断）
}
```

**AON PMR 寄存器值**：
- `AON_PMR_ACTIVE (0)` - 活动模式
- `AON_PMR_LIGHT_SLEEP (1)` - 轻度睡眠
- `AON_PMR_DEEP_SLEEP (2)` - 深度睡眠
- `AON_PMR_STANDBY (3)` - 待机模式

#### 阶段 2：PMUC 寄存器检测（精确）

在 `rt_application_init_power_on_mode()` 中执行：

```c
// 只有在第一阶段判断为 COLD_BOOT 时才需要进一步检测
if (PM_COLD_BOOT == g_pwron_mode) {
    PMU_BootModeTypeDef pmu_boot_mode;
    uint32_t pmu_wakeup_src;
    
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
```

**`HAL_PMU_CheckBootMode()` 实现**：

```c
HAL_StatusTypeDef HAL_PMU_CheckBootMode(PMU_BootModeTypeDef *boot_mode, uint32_t *wakeup_src) {
    if (hwp_pmuc->CR & PMUC_CR_HIBER_EN) {
        // 从休眠/关机模式启动
        if (hwp_pmuc->CR & PMUC_CR_SEL_LPCLK) {
            *boot_mode = PMU_HIBERNATE_BOOT;  // 使用 LXT32，时间精确
        } else {
            *boot_mode = PMU_SHUTDOWN_BOOT;   // 使用 LRC10，时间不精确
        }
        hwp_pmuc->CR &= ~PMUC_CR_HIBER_EN;  // 清除标志
    } else {
        *boot_mode = PMU_COLD_BOOT;
        if (hwp_pmuc->CR & PMUC_CR_REBOOT) {
            *boot_mode = PMU_REBOOT_BOOT;
            hwp_pmuc->CR &= ~PMUC_CR_REBOOT;  // 清除标志
        }
    }
    
    *wakeup_src = hwp_pmuc->WSR;  // 读取唤醒源
    // 清除唤醒源标志
    if (*wakeup_src & PMUC_WSR_RTC) {
        hwp_rtc->ISR &= ~RTC_ISR_ALRMF;
    }
    hwp_pmuc->WCR = *wakeup_src;
    
    return HAL_OK;
}
```

---

## SystemInit 流程

`SystemInit()` 是 CMSIS 标准系统初始化函数，在启动代码中最早被调用（在 `main()` 之前）。

### 通用流程（所有芯片共有）

```c
void SystemInit(void) {
    // 1. 硬件基础设置
    #ifdef SOC_BF0_HCPU
        HAL_PMU_ENABLE_BOR();           // SF32LB56X/58X: 使能掉电复位
    #endif
    
    // 2. 设置中断向量表
    #if defined (__VTOR_PRESENT) && (__VTOR_PRESENT == 1U)
        SCB->VTOR = (uint32_t)&__Vectors;
    #endif
    
    // 3. 使能协处理器
    SCB->CPACR |= (3U << (0U * 2U)) | (3U << (1U * 2U)) | (3U << (2U * 2U));
    
    #if defined (__FPU_USED) && (__FPU_USED == 1U)
        SCB->CPACR |= ((3U << 10U * 2U) | (3U << 11U * 2U));  // 使能 FPU
    #endif
    
    // 4. 板级预初始化（弱函数，可被用户覆盖）
    hw_preinit0();
    
    // 5. MPU 配置
    mpu_config();
    
    // 6. 启动镜像（仅 HCPU）
    #ifdef SOC_BF0_HCPU
        if (__HAL_SYSCFG_GET_BOOT_MODE() < 1) {
            boot_images();  // 可能启动 LCPU 或其他镜像
        }
    #endif
    
    // 7. 使能缓存
    cache_enable();  // 或 SCB_EnableICache() + SCB_EnableDCache()
    
    // 8. 启动模式检测（关键步骤）
    SystemPowerOnModeInit();
    
    // 9. 芯片特定初始化
    #if defined(SOC_BF0_HCPU) && !defined(SOC_BF0_ACPU)
        HAL_PMU_EnableXTAL32();  // 使能 32KHz 晶振（SF32LB58X 除外）
    #endif
    
    // 10. LCPU 特定：ROM 代码加载
    #ifdef SOC_BF0_LCPU
        #ifdef ROM_ENABLED
            rom_scatterload();
        #endif
    #endif
    
    // 11. 设置系统时钟变量
    SystemCoreClock = SYSTEM_CLOCK;
}
```

### 芯片型号差异

#### SF32LB52X

```c
void SystemInit(void) {
    // 无 BOR 使能
    // ... 通用流程 ...
    
    SystemPowerOnModeInit();
    
    // 无 XTAL32 使能（在 HAL_Init 中处理）
    
    cache_enable();  // 调用封装函数
}
```

#### SF32LB55X

```c
void SystemInit(void) {
    // 先配置 MPU（顺序不同）
    mpu_config();
    
    SCB_EnableICache();
    SCB_EnableDCache();
    
    // ... 其他通用流程 ...
    
    SystemPowerOnModeInit();
    
    #ifdef SOC_BF0_HCPU
        if (AON_PMR_STANDBY != HAL_HPAON_GET_POWER_MODE()) {
            HAL_PMU_EnableXTAL32();  // 非待机模式才使能
        }
    #endif
}
```

#### SF32LB56X

```c
void SystemInit(void) {
    HAL_PMU_ENABLE_BOR();  // 使能 BOR
    
    // ... 通用流程 ...
    
    SystemPowerOnModeInit();
    
    // 无 XTAL32 使能（不同处理）
    
    cache_enable();
}
```

#### SF32LB58X

```c
void SystemInit(void) {
    #if defined(SOC_BF0_HCPU) && !defined(SOC_BF0_ACPU)
        HAL_PMU_ENABLE_BOR();  // 仅 HCPU 使能，ACPU 不使能
    #endif
    
    // ... 通用流程 ...
    
    SystemPowerOnModeInit();
    
    #if defined(SOC_BF0_HCPU) && !defined(SOC_BF0_ACPU)
        HAL_PMU_EnableXTAL32();  // HCPU 使能 XTAL32
    #endif
    
    SCB_EnableICache();
    SCB_EnableDCache();
}
```

---

## SystemPowerOnModeInit 详解

### HCPU 实现（SF32LB52X/56X/58X）

```c
void SystemPowerOnModeInit(void) {
    uint32_t mode;
    PMU_BootModeTypeDef pmu_boot_mode;
    uint32_t pmu_wakeup_src;
    
    // 第一阶段：读取 HPSYS_AON PMR 寄存器
    mode = HAL_HPAON_GET_POWER_MODE();
    
    g_pwron_mode = PM_COLD_BOOT;
    if (AON_PMR_STANDBY == mode) {
        g_pwron_mode = PM_STANDBY_BOOT;
    }
    
    // 使能 PAD
    HAL_HPAON_ENABLE_PAD();
    
    // 如果是待机唤醒，执行快速恢复流程
    if (AON_PMR_STANDBY == mode) {
        #ifndef BSP_PM_PIN_BACKUP_DISABLED
            pm_pin_restore();  // 恢复 GPIO/PINMUX 配置
        #endif
        
        ram_ro_reload();  // 重新加载只读数据到 RAM
        HAL_Delay_us(0);  // 重置延时计数器
        HAL_HPAON_WakeCore(CORE_ID_LCPU);  // 唤醒 LCPU
        
        HAL_Init();  // HAL 初始化
        
        rt_hw_interrupt_disable();  // 禁用中断
        
        SystemClock_Config();  // 恢复时钟配置
        rt_hw_systick_init();  // 重新初始化 SysTick
        
        rt_hw_cfg_pendsv_pri();  // 配置 PendSV 优先级
        
        restore_context();  // 恢复上下文（不会返回）
        // 注意：restore_context() 会直接跳转到待机前的执行点
    }
}
```

### HCPU 实现（SF32LB55X - 简化版）

```c
void SystemPowerOnModeInit(void) {
    g_pwron_mode = PM_COLD_BOOT;
    // SF32LB55X 不支持待机模式，始终是冷启动
}
```

### LCPU 实现

```c
L1_RET_CODE_SECT(SystemPowerOnInitLCPU, __ROM_USED void SystemPowerOnInitLCPU(void)) {
    uint32_t mode = HAL_LPAON_GET_POWER_MODE();  // 读取 LPSYS_AON PMR
    
    g_pwron_mode = PM_COLD_BOOT;
    if (AON_PMR_STANDBY == mode) {
        g_pwron_mode = PM_STANDBY_BOOT;
    }
    
    if (AON_PMR_STANDBY == mode) {
        #ifdef BSP_USING_WDT
            rt_wdt_restore();  // 恢复看门狗
        #endif
        
        #ifndef SF32LB55X
            HAL_LPAON_ENABLE_VLP();  // 恢复 VLP
        #endif
        
        #ifndef BSP_PM_PIN_BACKUP_DISABLED
            pm_pin_restore();
            HAL_LPAON_ENABLE_PAD();
        #endif
        
        #ifndef SF32LB52X
            // 处理 LXT 相关配置
            if (!HAL_LXT_ENABLED()) {
                // 禁用 RC 校准
                #ifdef SF32LB55X
                    hwp_ble_mac->RCCAL_CTRL &= ~BLE_MAC_RCCAL_CTRL_RCCAL_AUTO;
                #else
                    hwp_bt_mac->RCCAL_CTRL &= ~BT_MAC_RCCAL_CTRL_RCCAL_AUTO;
                #endif
            }
        #endif
        
        #if defined(BSP_USING_NOR_FLASH) || defined(BSP_USING_SPI_FLASH)
            rt_hw_flash_deinit();  // 反初始化 Flash（硬件复位但软件状态未清）
        #endif
        
        HAL_Init();
        
        rt_hw_interrupt_disable();
        g_from_sdby = 1;  // 标记从待机恢复
        
        SystemClock_Config();
        rt_hw_systick_init();
        rt_hw_cfg_pendsv_pri();
        
        restore_context();  // 恢复上下文
    }
}

void SystemPowerOnModeInit(void) {
    SystemPowerOnInitLCPU();
}
```

---

## HAL_Init 流程

`HAL_Init()` 在 `SystemPowerOnModeInit()` 之后被调用（正常启动）或在待机恢复流程中被调用。

### 完整流程

```c
HAL_StatusTypeDef HAL_Init(void) {
    HAL_StatusTypeDef status = HAL_OK;
    
    // 1. Flash 预取和缓存配置（通常默认启用）
    #if (INSTRUCTION_CACHE_ENABLE == 0)
        __HAL_FLASH_INSTRUCTION_CACHE_DISABLE();
    #endif
    
    #if (DATA_CACHE_ENABLE == 0)
        __HAL_FLASH_DATA_CACHE_DISABLE();
    #endif
    
    #if (PREFETCH_ENABLE != 0)
        __HAL_FLASH_PREFETCH_BUFFER_ENABLE();
    #endif
    
    // 2. 复位特定模块
    #if defined(HAL_V2D_GPU_MODULE_ENABLED)
        HAL_RCC_ResetModule(RCC_MOD_GPU);
    #endif
    
    // 3. 板级预初始化（弱函数）
    HAL_PreInit();
    
    // 4. RC48 校准（非待机模式）
    #ifdef SOC_BF0_HCPU
        if (PM_STANDBY_BOOT != SystemPowerOnModeGet()) {
            // 除待机模式外，所有启动模式都需要重新校准 RC48
            status = HAL_RCC_CalibrateRC48();
            HAL_ASSERT(HAL_OK == status);
        }
    #endif
    
    // 5. 板级后初始化（弱函数，用户可覆盖）
    HAL_PostMspInit();
    
    // 6. RCC 初始化
    HAL_RCC_Init();
    
    // 7. PMU 初始化（非待机模式）
    #ifdef SOC_BF0_HCPU
        if (PM_STANDBY_BOOT != SystemPowerOnModeGet()) {
            HAL_PMU_Init();
        }
    #endif
    
    return status;
}
```

### 关键函数说明

#### HAL_PreInit()

```c
__weak void HAL_PreInit(void) {
    // 弱函数，用户可在板级文件中覆盖
    // 用于板级特定的早期初始化
}
```

#### HAL_PostMspInit()

```c
__weak void HAL_PostMspInit(void) {
    // 弱函数，用户可在板级文件中覆盖
    // 通常用于：
    // - 时钟源选择
    // - 特定外设时钟配置
    // - 板级硬件初始化
}
```

典型的用户实现：

```c
void HAL_PostMspInit(void) {
    HAL_StatusTypeDef status;
    
    if (PM_COLD_BOOT == SystemPowerOnModeGet()) {
        status = HAL_RCC_CalibrateRC48();
        RT_ASSERT(HAL_OK == status);
    }
    
    // 选择外设时钟源
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_HP_PERI, RCC_CLK_PERI_HRC48);
    
    // 其他板级配置...
}
```

#### HAL_RCC_Init()

```c
void HAL_RCC_Init(void) {
    #ifdef SOC_BF0_HCPU
        // 禁用不使用的模块
        HAL_RCC_DisableModule(RCC_MOD_EPIC);
        HAL_RCC_DisableModule(RCC_MOD_EZIP);
        
        #ifdef SF32LB58X
            HAL_RCC_DisableModule(RCC_MOD_ACPU);
            HAL_RCC_DisableModule(RCC_MOD_GPU);
        #endif
        
        #ifdef SF32LB55X
            HAL_RCC_DisableModule(RCC_MOD_NNACC);
        #endif
        
        #if defined(SF32LB52X)
            // 配置深度睡眠时钟
            HAL_RCC_HCPU_DeepWFIClockSelect(true, RCC_SYSCLK_HRC48);
            HAL_RCC_HCPU_SetDeepWFIDiv(12, 0, 0);
            
            // 选择 RC48 作为外设时钟源
            HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_HP_PERI, RCC_CLK_PERI_HRC48);
        #endif
    #endif
    
    // 调用用户钩子函数
    HAL_RCC_MspInit();
}
```

---

## 时钟配置流程

用户时钟配置在 RTOS 启动后通过 `SystemClock_Config()` 完成。

### 典型时钟配置

```c
void SystemClock_Config(void) {
    // 1. 使能外部晶振（如果使用）
    HAL_HPAON_EnableXT48();
    
    // 2. 配置 DLL（倍频器）
    HAL_PMU_EnableDLL(1);  // 使能 DLL1
    
    // 3. 选择系统时钟源
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_SYS, RCC_SYSCLK_DLL1);
    
    // 4. 配置分频器
    HAL_RCC_HCPU_SetDiv(
        1,   // HDIV - HCLK 分频
        1,   // PDIV1 - PCLK1 分频
        16   // PDIV2 - PCLK2 分频
    );
    
    // 5. 选择外设时钟源
    HAL_RCC_HCPU_ClockSelect(RCC_CLK_MOD_HP_PERI, RCC_CLK_PERI_HXT48);
    
    // 6. 配置低功耗时钟
    HAL_PMU_LpCLockSelect(PMU_LPCLK_XT32);
    
    // 7. 启动通用定时器
    HAL_HPAON_StartGTimer();
}
```

### 时钟源选择

**系统时钟源（`RCC_CLK_MOD_SYS`）**：
- `RCC_SYSCLK_HRC48` - 内部 48MHz RC 振荡器（需校准）
- `RCC_SYSCLK_HXT48` - 外部 48MHz 晶振
- `RCC_SYSCLK_DBL96` - 96MHz 倍频时钟
- `RCC_SYSCLK_DLL1` - DLL1 输出（可配置）
- `RCC_SYSCLK_WDT` - 看门狗时钟（低速）

**外设时钟源（`RCC_CLK_MOD_HP_PERI`）**：
- `RCC_CLK_PERI_HRC48` - 内部 48MHz
- `RCC_CLK_PERI_HXT48` - 外部 48MHz
- `RCC_CLK_PERI_DLL2` - DLL2 输出

**低功耗时钟源**：
- `PMU_LPCLK_RC10` - 10KHz RC 振荡器
- `PMU_LPCLK_XT32` - 32.768KHz 晶振（精确）
- `PMU_LPCLK_RC32` - 32KHz RC 振荡器

### 时钟频率计算

假设配置：
- 系统时钟源：DLL1（48MHz × 4 = 192MHz）
- HDIV = 1（不分频）
- PDIV1 = 1（不分频）
- PDIV2 = 16（16 分频）

则：
- `SYSCLK` = 192 MHz
- `HCLK` = 192 MHz / 1 = **192 MHz**
- `PCLK1` = 192 MHz / 1 = **192 MHz**
- `PCLK2` = 192 MHz / 16 = **12 MHz**

---

## 完整初始化时序图

### 冷启动流程（Cold Boot）

```
启动代码 (Reset_Handler)
    │
    ├─> SystemInit()
    │    ├─> HAL_PMU_ENABLE_BOR()              [SF32LB56X/58X]
    │    ├─> 设置向量表 (SCB->VTOR)
    │    ├─> 使能协处理器 (CPACR)
    │    ├─> hw_preinit0()                     [用户钩子]
    │    ├─> mpu_config()
    │    ├─> boot_images()                     [HCPU, 可能启动 LCPU]
    │    ├─> cache_enable()
    │    ├─> SystemPowerOnModeInit()
    │    │    ├─> 读取 HPSYS_AON.PMR.MODE
    │    │    ├─> 判断：!= STANDBY
    │    │    └─> g_pwron_mode = PM_COLD_BOOT  [初步判断]
    │    ├─> HAL_PMU_EnableXTAL32()            [SF32LB58X HCPU]
    │    └─> SystemCoreClock = SYSTEM_CLOCK
    │
    ├─> __libc_init_array()                    [C++ 全局对象构造]
    │
    └─> main()
         │
         ├─> rtthread_startup()
         │    │
         │    ├─> rt_application_init_power_on_mode()
         │    │    ├─> 判断：g_pwron_mode == PM_COLD_BOOT
         │    │    ├─> HAL_PMU_CheckBootMode()
         │    │    │    ├─> 检查 PMUC->CR (HIBER_EN, REBOOT)
         │    │    │    └─> 返回精确的启动模式
         │    │    └─> 更新 g_pwron_mode               [精确判断]
         │    │         (可能变为 HIBERNATE/SHUTDOWN/REBOOT)
         │    │
         │    ├─> rt_hw_interrupt_disable()
         │    │
         │    ├─> rt_hw_board_init()
         │    │    ├─> HAL_Init()
         │    │    │    ├─> HAL_PreInit()              [用户钩子]
         │    │    │    ├─> HAL_RCC_CalibrateRC48()    [非待机模式]
         │    │    │    ├─> HAL_PostMspInit()          [用户钩子]
         │    │    │    ├─> HAL_RCC_Init()
         │    │    │    │    ├─> 禁用不使用的模块
         │    │    │    │    ├─> 配置深度睡眠时钟
         │    │    │    │    └─> HAL_RCC_MspInit()     [用户钩子]
         │    │    │    └─> HAL_PMU_Init()             [非待机模式]
         │    │    │
         │    │    ├─> SystemClock_Config()            [用户时钟配置]
         │    │    │    ├─> HAL_HPAON_EnableXT48()     [使能外部晶振]
         │    │    │    ├─> HAL_PMU_EnableDLL()        [使能 DLL]
         │    │    │    ├─> HAL_RCC_HCPU_ClockSelect() [选择时钟源]
         │    │    │    ├─> HAL_RCC_HCPU_SetDiv()      [配置分频]
         │    │    │    ├─> HAL_PMU_LpCLockSelect()    [低功耗时钟]
         │    │    │    └─> HAL_HPAON_StartGTimer()
         │    │    │
         │    │    ├─> rt_components_board_init()      [板级外设初始化]
         │    │    └─> rt_console_set_device()
         │    │
         │    ├─> rt_show_version()
         │    ├─> rt_system_timer_init()
         │    ├─> rt_system_scheduler_init()
         │    ├─> rt_application_init()                [创建应用线程]
         │    ├─> rt_system_timer_thread_init()
         │    └─> rt_thread_idle_init()
         │
         └─> rt_system_scheduler_start()               [启动调度器]
              │
              └─> [系统运行]
```

### 待机唤醒流程（Standby Boot）

```
硬件唤醒 (RTC/PIN/外部中断)
    │
    ├─> Reset_Handler                          [从待机恢复]
    │
    ├─> SystemInit()
    │    ├─> ... [同冷启动的前半部分] ...
    │    │
    │    └─> SystemPowerOnModeInit()
    │         ├─> 读取 HPSYS_AON.PMR.MODE
    │         ├─> 判断：== AON_PMR_STANDBY
    │         ├─> g_pwron_mode = PM_STANDBY_BOOT
    │         ├─> HAL_HPAON_ENABLE_PAD()
    │         ├─> pm_pin_restore()              [恢复 GPIO/PINMUX]
    │         ├─> ram_ro_reload()               [重新加载只读数据]
    │         ├─> HAL_Delay_us(0)               [重置延时计数器]
    │         ├─> HAL_HPAON_WakeCore(LCPU)      [唤醒 LCPU]
    │         ├─> HAL_Init()
    │         │    ├─> HAL_PreInit()
    │         │    ├─> 跳过 HAL_RCC_CalibrateRC48()  [待机模式]
    │         │    ├─> HAL_PostMspInit()
    │         │    ├─> HAL_RCC_Init()
    │         │    └─> 跳过 HAL_PMU_Init()      [待机模式]
    │         ├─> rt_hw_interrupt_disable()
    │         ├─> SystemClock_Config()          [恢复时钟配置]
    │         ├─> rt_hw_systick_init()
    │         ├─> rt_hw_cfg_pendsv_pri()
    │         └─> restore_context()             [恢复上下文，不会返回]
    │              ├─> restore_core_reg()       [恢复 CPU 寄存器]
    │              └─> 跳转到待机前的 PC        [继续执行]
    │
    └─> [从待机点继续执行]
         (不会进入 main())
```

### LCPU 待机唤醒流程

```
HCPU 唤醒 LCPU (HAL_HPAON_WakeCore)
    │
    ├─> Reset_Handler
    │
    ├─> SystemInit()
    │    ├─> ... [基础设置] ...
    │    │
    │    └─> SystemPowerOnModeInit()
    │         └─> SystemPowerOnInitLCPU()
    │              ├─> 读取 LPSYS_AON.PMR.MODE
    │              ├─> 判断：== AON_PMR_STANDBY
    │              ├─> g_pwron_mode = PM_STANDBY_BOOT
    │              ├─> rt_wdt_restore()
    │              ├─> HAL_LPAON_ENABLE_VLP()
    │              ├─> pm_pin_restore()
    │              ├─> HAL_LPAON_ENABLE_PAD()
    │              ├─> 处理 LXT 相关配置
    │              ├─> rt_hw_flash_deinit()     [Flash 驱动重置]
    │              ├─> HAL_Init()
    │              ├─> rt_hw_interrupt_disable()
    │              ├─> g_from_sdby = 1
    │              ├─> SystemClock_Config()
    │              ├─> rt_hw_systick_init()
    │              ├─> rt_hw_cfg_pendsv_pri()
    │              └─> restore_context()        [恢复并跳转]
    │
    └─> [从待机点继续执行]
```

---

## 条件编译汇总表

| 宏定义 | 说明 | 影响范围 |
|--------|------|---------|
| `SF32LB52X` | 芯片型号 | 所有芯片特定代码 |
| `SF32LB55X` | 芯片型号 | 不支持待机，简化初始化 |
| `SF32LB56X` | 芯片型号 | 使能 BOR |
| `SF32LB58X` | 芯片型号 | 双核，ACPU/GPU 相关 |
| `SOC_BF0_HCPU` | 高性能 CPU | 主处理器相关功能 |
| `SOC_BF0_LCPU` | 低功耗 CPU | 低功耗处理器功能 |
| `SOC_BF0_ACPU` | 辅助 CPU | M55 核心（仅 58X） |
| `RT_USING_PM` | RT-Thread 电源管理 | PM 相关功能 |
| `BSP_PM_PIN_BACKUP_DISABLED` | 禁用 PIN 备份 | 待机恢复流程 |
| `BSP_USING_WDT` | 使用看门狗 | WDT 恢复 |
| `BSP_USING_NOR_FLASH` | 使用 NOR Flash | Flash 驱动处理 |
| `BSP_USING_SPI_FLASH` | 使用 SPI Flash | Flash 驱动处理 |
| `ROM_ENABLED` | ROM 代码使能 | LCPU ROM 加载 |
| `PSRAM_CACHE_WB` | PSRAM 写回缓存 | MPU/缓存配置 |
| `__FPU_USED` | FPU 使用 | FPU 使能 |
| `__VTOR_PRESENT` | 向量表偏移 | 中断向量设置 |
| `UNALIGNED_SUPPORT_DISABLE` | 禁用非对齐访问 | CCR 配置 |
| `TARMAC` | 仿真环境 | 跳过某些断言 |
| `BL_INIT_TEST` | 引导加载器测试 | 测试代码 |
| `CFG_BOOTLOADER` | 引导加载器配置 | 启动流程调整 |

---

## 关键全局变量

```c
// 启动模式（保存在非易失性区域）
__ROM_USED pm_power_on_mode_t g_pwron_mode;

// 唤醒源
__ROM_USED uint32_t g_wakeup_src;

// 电源模式
uint32_t g_power_mode;

// 从待机恢复标志
uint32_t g_from_sdby;

// 系统核心时钟频率
uint32_t SystemCoreClock;
```

---

## 重要寄存器

### HPSYS_AON (HCPU)

- **PMR** (Power Mode Register)
  - `PMR.MODE` [1:0]: 电源模式
    - 0: ACTIVE
    - 1: LIGHT_SLEEP
    - 2: DEEP_SLEEP
    - 3: STANDBY

### LPSYS_AON (LCPU)

- **PMR** (Power Mode Register)
  - `PMR.MODE` [1:0]: 电源模式（同 HPSYS）
  - `PMR.CPUWAIT` [2]: CPU 等待标志
  - `PMR.FORCE_SLEEP` [31]: 强制睡眠

### PMUC (Power Management Unit Controller)

- **CR** (Control Register)
  - `CR.HIBER_EN`: 休眠使能标志
  - `CR.SEL_LPCLK`: 低功耗时钟选择
  - `CR.REBOOT`: 重启标志
  
- **WSR** (Wakeup Source Register)
  - `WSR.RTC`: RTC 唤醒
  - `WSR.PIN`: PIN 唤醒
  - `WSR.CHG`: 充电器唤醒（如果支持）
  
- **WER** (Wakeup Enable Register)
  - 唤醒源使能控制

---

## 实现建议（Rust HAL）

基于以上分析，Rust HAL 实现时应注意：

### 1. 启动模式检测完整实现

```rust
pub unsafe fn system_power_on_mode_init() {
    // 阶段 1：检查 AON 寄存器
    let pmr = HPSYS_AON.pmr().read();
    let aon_mode = pmr.mode();
    
    let mut power_on_mode = if aon_mode == 3 {  // AON_PMR_STANDBY
        PowerOnMode::StandbyBoot
    } else {
        PowerOnMode::ColdBoot
    };
    
    // 阶段 2：如果是 ColdBoot，进一步检查 PMUC
    if power_on_mode == PowerOnMode::ColdBoot {
        power_on_mode = check_pmu_boot_mode();
    }
    
    POWER_ON_MODE.store(power_on_mode as u8, Ordering::Relaxed);
}

unsafe fn check_pmu_boot_mode() -> PowerOnMode {
    let cr = PMUC.cr().read();
    
    if cr.hiber_en() {
        if cr.sel_lpclk() {
            PowerOnMode::HibernateBoot
        } else {
            PowerOnMode::ShutdownBoot
        }
    } else if cr.reboot() {
        PowerOnMode::RebootBoot
    } else {
        PowerOnMode::ColdBoot
    }
}
```

### 2. 条件编译处理

```rust
#[cfg(feature = "sf32lb52x")]
pub mod sf32lb52x_specific {
    // SF32LB52X 特定实现
}

#[cfg(feature = "sf32lb55x")]
pub mod sf32lb55x_specific {
    // SF32LB55X 不支持待机模式
    pub unsafe fn system_power_on_mode_init() {
        POWER_ON_MODE.store(PowerOnMode::ColdBoot as u8, Ordering::Relaxed);
    }
}

#[cfg(feature = "hcpu")]
pub mod hcpu {
    // HCPU 特定功能
}

#[cfg(feature = "lcpu")]
pub mod lcpu {
    // LCPU 特定功能
}
```

### 3. 待机恢复流程支持

```rust
pub unsafe fn standby_restore_flow() {
    // 恢复 GPIO/PINMUX
    #[cfg(not(feature = "bsp_pm_pin_backup_disabled"))]
    pm_pin_restore();
    
    // 重新加载只读数据
    ram_ro_reload();
    
    // 唤醒 LCPU
    #[cfg(feature = "hcpu")]
    HPSYS_AON.wakeup_lcpu();
    
    // HAL 初始化（跳过某些步骤）
    hal_init_for_standby();
    
    // 恢复时钟配置
    system_clock_config();
    
    // 恢复上下文
    restore_context();  // 不会返回
}
```

### 4. 芯片检测与运行时配置

```rust
pub fn detect_chip_variant() -> ChipVariant {
    // 根据寄存器特征检测芯片型号
    // 可以读取芯片 ID 寄存器
    todo!()
}

pub struct RuntimeConfig {
    chip_variant: ChipVariant,
    has_bor: bool,
    has_acpu: bool,
    supports_standby: bool,
}
```

---

## 总结

SiFli SDK 的时钟和 PMU 初始化流程复杂但条理清晰：

1. **分层设计**：SystemInit → SystemPowerOnModeInit → HAL_Init → 用户配置
2. **两级检测**：AON 寄存器粗判 + PMUC 寄存器精判
3. **模式感知**：待机恢复与冷启动路径完全不同
4. **芯片差异**：通过条件编译处理不同型号的差异
5. **钩子函数**：提供多个弱函数供用户定制

Rust HAL 实现时应保持这种分层架构，并充分利用 Rust 的类型系统和特征来处理不同芯片型号和配置的差异。

---

**文档版本**: 1.0  
**最后更新**: 2025-01-15  
**适用 SDK 版本**: SiFli-SDK latest





