# SiFli Rust HAL 文档索引

本目录包含 SiFli 芯片 Rust HAL 开发的完整文档集。

## 📚 文档列表

### 1. SiFli SDK 时钟和 PMU 初始化流程分析

**文件**: `sifli-sdk-clock-pmu-init-flow.md`

**适用对象**: 所有想要深入理解 SiFli SDK 初始化机制的开发者

**内容**:
- ✅ 支持所有芯片型号（SF32LB52X/55X/56X/58X）的对比分析
- ✅ 详细的条件编译说明（18+ 宏定义）
- ✅ 完整的初始化时序图（冷启动 + 待机唤醒）
- ✅ 两级启动模式检测机制详解
- ✅ 关键全局变量和寄存器说明
- ✅ Rust HAL 实现建议

**适合场景**:
- 需要理解 C SDK 的整体架构
- 对比不同芯片型号的差异
- 学习电源管理和时钟系统的原理

---

### 2. SF32LB52X Rust HAL 迁移指南

**文件**: `sf32lb52x-rust-migration-guide.md`

**适用对象**: 专注于 SF32LB52X 系列的 Rust 开发者

**内容**:
- ✅ SF32LB52X 专属内容（无其他型号干扰）
- ✅ 详细的内存映射（HCPU 和 LCPU）
- ✅ **cortex-m-rt 集成说明**（自动与手动功能对比）
- ✅ 完整的启动模式检测代码（300+ 行可运行代码）
- ✅ 三种时钟配置方案（192/96/48 MHz）
- ✅ PAC 外设需求清单和结构定义
- ✅ 7 阶段开发路线图（含工作量估算）
- ✅ 生产级代码示例

**适合场景**:
- 开始 SF32LB52X Rust HAL 开发
- 需要完整的实现代码参考
- 制定开发计划和里程碑
- 理解与 C SDK 的对应关系

---

### 3. cortex-m-rt 集成说明

**文件**: `cortex-m-rt-integration.md`

**适用对象**: 需要理解 cortex-m-rt 功能边界的开发者

**内容**:
- ✅ cortex-m-rt 提供的功能清单
- ✅ 需要手动实现的功能清单
- ✅ 完整的项目配置示例（Cargo.toml, config.toml, memory.x）
- ✅ 推荐的代码结构和初始化顺序
- ✅ C SDK vs Rust 功能对比表
- ✅ 常见问题解答

**适合场景**:
- 不确定哪些代码需要自己写
- 理解 cortex-m-rt 的工作原理
- 配置项目构建环境
- 避免重复实现已有功能

---

## 🎯 文档使用指南

### 第一次阅读路径

**对于新手开发者**:

```
1. cortex-m-rt-integration.md
   └─> 先理解 Rust 生态系统提供了什么
   
2. sf32lb52x-rust-migration-guide.md
   └─> 查看完整的实现路线图和代码示例
   
3. sifli-sdk-clock-pmu-init-flow.md
   └─> 深入理解 C SDK 的实现细节（如需要）
```

**对于有经验的开发者**:

```
1. sf32lb52x-rust-migration-guide.md
   └─> 直接看路线图和代码示例
   
2. cortex-m-rt-integration.md
   └─> 快速确认 cortex-m-rt 的功能边界
   
3. sifli-sdk-clock-pmu-init-flow.md
   └─> 作为参考手册使用
```

### 开发阶段使用建议

#### 阶段 1：项目启动（第 1-2 周）

**主要参考**: `cortex-m-rt-integration.md` + `sf32lb52x-rust-migration-guide.md` (第一阶段)

**关键任务**:
- 配置项目结构（Cargo.toml, memory.x）
- 创建最小启动代码
- 验证 cortex-m-rt 工作正常

**检查点**:
```rust
#[cortex_m_rt::entry]
fn main() -> ! {
    defmt::info!("Hello from SF32LB52X!");
    loop {}
}
```

#### 阶段 2：启动模式检测（第 3 周）

**主要参考**: `sf32lb52x-rust-migration-guide.md` (启动模式检测)

**关键任务**:
- 实现两级检测
- 添加 PMUC 外设 PAC
- 测试冷启动检测

**检查点**:
```rust
let (mode, wakeup) = unsafe { hal::rcc::init_power_on_mode_full() };
defmt::info!("Boot mode: {:?}", mode);
```

#### 阶段 3：时钟配置（第 4-5 周）

**主要参考**: `sf32lb52x-rust-migration-guide.md` (时钟系统) + `sifli-sdk-clock-pmu-init-flow.md`

**关键任务**:
- 实现 RCC 驱动
- 实现三种预设配置
- 测试不同时钟频率

**检查点**:
```rust
let config = hal::rcc::ClockConfig::high_performance();
let clocks = unsafe { hal::rcc::apply_clock_config(&config) }.unwrap();
assert_eq!(clocks.sysclk.0, 192_000_000);
```

#### 阶段 4：外设开发（第 6+ 周）

**主要参考**: `sf32lb52x-rust-migration-guide.md` (PAC 需求清单)

**关键任务**:
- 按优先级实现外设
- 实现 embedded-hal traits
- 编写示例程序

---

## 📊 文档对比表

| 特性 | sifli-sdk-clock-pmu-init-flow.md | sf32lb52x-rust-migration-guide.md | cortex-m-rt-integration.md |
|------|-------------------------------|--------------------------------|--------------------------|
| **目标芯片** | 所有型号 | 仅 SF32LB52X | 通用 Cortex-M |
| **语言** | C SDK 分析 | Rust 实现 | Rust 生态 |
| **详细程度** | 理论深入 | 实战详细 | 工具聚焦 |
| **代码示例** | C 代码片段 | 完整 Rust 代码 | 配置文件为主 |
| **适用阶段** | 学习研究 | 开发实施 | 项目配置 |
| **更新频率** | 稳定 | 随开发更新 | 随工具更新 |

---

## 🔧 快速查询

### 我想知道...

- **"cortex-m-rt 提供了哪些功能？"**
  → 查看 `cortex-m-rt-integration.md`

- **"如何检测启动模式？"**
  → 查看 `sf32lb52x-rust-migration-guide.md` 的"启动模式检测"章节

- **"为什么有 5 种启动模式但只用了 2 种？"**
  → 查看 `sifli-sdk-clock-pmu-init-flow.md` 的"启动模式检测机制"

- **"如何配置时钟到 192 MHz？"**
  → 查看 `sf32lb52x-rust-migration-guide.md` 的"示例 2：时钟配置"

- **"C SDK 和 Rust HAL 的初始化流程有什么区别？"**
  → 查看 `sf32lb52x-rust-migration-guide.md` 的"C SDK vs Rust 对比"

- **"需要实现哪些 PAC 外设？"**
  → 查看 `sf32lb52x-rust-migration-guide.md` 的"PAC 需求清单"

- **"开发需要多长时间？"**
  → 查看 `sf32lb52x-rust-migration-guide.md` 的"Rust 实现路线图"（约 12-18 周）

- **"如何配置项目文件？"**
  → 查看 `cortex-m-rt-integration.md` 的"项目配置文件"

---

## 📝 文档维护

### 更新记录

- **2025-01-15**: 创建三份核心文档
  - 添加 cortex-m-rt 集成说明
  - 更新代码示例以使用 cortex-m-rt
  - 添加文档索引

### 待补充内容

- [ ] MPU 配置的详细说明和不同内存布局方案
- [ ] Cache 一致性和 DMA 操作的注意事项
- [ ] 待机恢复的完整实现（上下文保存/恢复）
- [ ] 多核（HCPU + LCPU）通信机制
- [ ] LCPU 蓝牙协议栈集成
- [ ] 具体外设（GPIO, UART, SPI 等）的实现指南

---

**索引版本**: 1.0  
**最后更新**: 2025-01-15





