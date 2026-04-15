# FT6146 Touch Controller Development Notes

## Hardware

- IC: FT6146 (FocalTech FT6x36 family, reports as FT6236U)
- Interface: I2C, address 0x38
- Panel: 390x450 (matches CO5300 AMOLED)
- Board: SF32LB52-LCHSPI-ULP (LCKFB HSPI ULP)

### Pin Assignment

| Pin | Function | Notes |
|-----|----------|-------|
| PA33 | I2C1 SDA | |
| PA37 | I2C1 SCL | |
| PA9 | RSTN | Active LOW reset |
| PA41 | INT | Active LOW, trigger mode |

### Power

Touch panel shares power rails with LCD. Must enable before use:

```rust
let _pa26_pwr = Output::new(p.PA26, gpio::Level::High); // 3V3
let _pa38_pwr = Output::new(p.PA38, gpio::Level::High); // VSYS
Timer::after_millis(10).await;
```

Without power enable, the chip ACKs on I2C but all registers read 0x00.

### Reset Sequence (per SDK ft6146.c)

```rust
let mut rst = Output::new(p.PA9, gpio::Level::Low);
Timer::after_millis(5).await;
rst.set_high();
Timer::after_millis(80).await;
```

## Chip Identification

| Register | Address | Value | Notes |
|----------|---------|-------|-------|
| CHIP_ID (CIPHER) | 0xA3 | 0x64 | FT6236U series |
| ID_L | 0x9F | 0x56 ('V') | Chip ID low byte |
| FOCALTECH_ID | 0xA8 | 0x11 | FocalTech panel ID |
| FIRMWARE_VER | 0xA6 | 0x05 | Firmware version |
| RELEASE_CODE | 0xAF | 0x04 | Release code (note: addr 0xAF, not 0xA0) |
| LIB_VER | 0xA1:A2 | 0x600D | Library version |

## Register Map (Verified on Device)

### Touch Data Registers (Read-only)

| Addr | Name | Default | Description |
|------|------|---------|-------------|
| 0x00 | DEV_MODE | 0x00 | Device mode: [2:0] 0=Working, 0x40=Factory |
| 0x01 | GEST_ID | 0x00 | Gesture ID (0x10=Up, 0x14=Right, 0x18=Down, 0x1C=Left, 0x48=ZoomIn, 0x49=ZoomOut) |
| 0x02 | TD_STATUS | 0x00 | [3:0] Number of touch points (0-2) |
| 0x03 | P1_XH | 0xFF | [7:6] Event flag, [3:0] X position[11:8] |
| 0x04 | P1_XL | 0xFF | [7:0] X position[7:0] |
| 0x05 | P1_YH | 0xFF | [7:4] Touch ID, [3:0] Y position[11:8] |
| 0x06 | P1_YL | 0xFF | [7:0] Y position[7:0] |
| 0x07 | P1_WEIGHT | 0xFF | [7:0] Touch weight (always 0 on this FT6146) |
| 0x08 | P1_MISC | 0xFF | [7:4] Touch area |
| 0x09-0x0E | P2_* | 0xFF | Second touch point (same layout, offset +6) |

Event flags: 0b00=PressDown, 0b01=LiftUp, 0b10=Contact, 0b11=Reserved

### Configuration Registers (Read/Write)

| Addr | Name | Datasheet Default | Actual | Writable | Description |
|------|------|-------------------|--------|----------|-------------|
| 0x80 | TH_GROUP | — | 0x0A | R/W | Touch detection threshold. Lower = more sensitive |
| 0x85 | TH_DIFF | — | 0xC8 | R/W | Filter function coefficient |
| 0x86 | CTRL | 0x01 | 0x01 | R/W | 0=Keep active always, 1=Auto switch to monitor mode |
| 0x87 | TIMEENTERMONITOR | 0x0A | 0x0A | R/W | Time to enter monitor mode (seconds) when no touch |
| 0x88 | PERIODACTIVE | — | 0x07 | R/W | Report rate in active mode (ms between reports) |
| 0x89 | PERIODMONITOR | 0x28 | 0x32 | R/W | Report rate in monitor mode (ms) |

### Gesture Configuration Registers (Read/Write, Verified Writable)

| Addr | Name | Datasheet Default | Actual (FW default) | Description |
|------|------|-------------------|---------------------|-------------|
| 0x91 | RADIAN_VALUE | 0x0A | 0x01 | Min angle for rotating gesture |
| 0x92 | OFFSET_LEFT_RIGHT | 0x19 | 0x00 | Max offset for left/right gesture |
| 0x93 | OFFSET_UP_DOWN | 0x19 | 0x00 | Max offset for up/down gesture |
| 0x94 | DISTANCE_LEFT_RIGHT | 0x19 | 0x00 | Min distance for left/right gesture |
| 0x95 | DISTANCE_UP_DOWN | 0x19 | 0x00 | Min distance for up/down gesture |
| 0x96 | DISTANCE_ZOOM | 0x32 | 0x00 | Max distance for zoom gesture |

All gesture registers (0x91-0x96) are confirmed writable. The firmware defaults them to 0, which effectively disables gesture recognition. Writing datasheet default values re-enables gesture detection.

### System Registers

| Addr | Name | Default | Access | Description |
|------|------|---------|--------|-------------|
| 0xA1 | LIB_VER_H | — | R | Library version high byte |
| 0xA2 | LIB_VER_L | — | R | Library version low byte |
| 0xA3 | CIPHER | 0x06 | R | Chip ID (0x64 = FT6236U) |
| 0xA4 | G_MODE | 0x01 | R/W | 0x00=Polling, 0x01=Interrupt trigger |
| 0xA5 | PWR_MODE | 0x00 | R/W | Power mode (0=Normal) |
| 0xA6 | FIRMID | — | R | Firmware version |
| 0xA8 | FOCALTECH_ID | 0x11 | R | FocalTech panel ID |
| 0xAF | RELEASE_CODE_ID | 0x01 | R | Release code version |
| 0xBC | STATE | 0x01 | R/W | Current operating mode |

## Key Findings

1. **Power dependency**: Touch shares power with LCD (PA26 + PA38). Without power enable, I2C ACKs but all registers read 0x00.

2. **Gesture registers zeroed by firmware**: All gesture threshold registers (0x92-0x96) are 0 out of reset, which differs from the datasheet defaults (0x19/0x32). Gesture recognition is effectively disabled. They are writable — writing datasheet defaults re-enables gesture detection.

3. **Weight always 0**: P1_WEIGHT register (0x07) always returns 0 on this FT6146 variant. Pressure sensing is not supported.

4. **LiftUp event not reported via interrupt**: With current driver logic (`num_touches() == 0 → return None`), LiftUp events are missed. The SDK handles this by reading event flags even when touch_num is 0. Consider reading touch data unconditionally on interrupt.

5. **Threshold is low**: Default threshold is 0x0A (10), much lower than the FT6236 datasheet default of 0x40 (64). This makes the touch very sensitive.

6. **INT mode = trigger**: G_MODE=0x01 means INT pin goes LOW on touch and stays LOW while touching. Rising edge = no more touches.

7. **RELEASE_CODE at 0xAF**: Some references incorrectly list this at 0xA0. The correct address per datasheet is 0xAF.

## 与 LCDC 渲染集成（touch_firework 示例）

### 问题：主循环轮询漏触摸

初版在渲染主循环中用 `int_pin.is_low()` 同步轮询触摸。实测轻触不触发，需要按住一段时间才行。

原因：一帧渲染周期（fade_screen + spark 更新 + DMA write_frame）耗时 30-50ms，快速轻触时 INT 低电平脉冲可能在两次轮询之间就恢复了，被完全错过。

### 解决：embassy 双 task + Signal 通信

将触摸和渲染拆分为两个独立的 embassy task：

```rust
use embassy_sync::signal::Signal;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;

// 触摸坐标信号：touch task → render task
static TOUCH_SIGNAL: Signal<CriticalSectionRawMutex, (i16, i16)> = Signal::new();

#[embassy_executor::task]
async fn touch_task(
    mut touch: Ft6x36<I2c<'static, I2C1, Blocking>>,
    mut int_pin: Input<'static>,
) {
    loop {
        int_pin.wait_for_falling_edge().await;  // 中断驱动，不会漏
        if let Ok(evt) = touch.get_touch_event() {
            if let Some(p1) = evt.p1 {
                TOUCH_SIGNAL.signal((p1.x as i16, p1.y as i16));
            }
        }
    }
}
```

渲染主循环中非阻塞读取：

```rust
loop {
    if let Some((tx, ty)) = TOUCH_SIGNAL.try_take() {
        // 发射火箭 / 触发效果
    }
    // ... 渲染 ...
    display.write_frame(buf).await.unwrap();
    Timer::after_millis(16).await;
}
```

关键点：
- `wait_for_falling_edge()` 是中断驱动的，即使主循环在 DMA 传输中也能捕获触摸事件
- `Signal` 最多缓存一个值，`try_take()` 非阻塞，适合"最新一次触摸坐标"语义
- 如需缓存多次触摸（如快速连点），可改用 `Channel`
- I2C blocking 读取在 touch task 中执行，不阻塞渲染帧率

### 防抖

用冷却计数器限制触发频率：

```rust
let mut launch_cooldown: u32 = 0;
if let Some((tx, ty)) = TOUCH_SIGNAL.try_take() {
    if launch_cooldown == 0 {
        // 触发效果
        launch_cooldown = 8; // ~128ms @ 16ms/帧
    }
}
launch_cooldown = launch_cooldown.saturating_sub(1);
```

### bind_interrupts

触摸使用 GPIO 中断（`wait_for_falling_edge`），不需要显式 bind — GPIO 中断由 HAL 内部处理。只需 bind LCDC：

```rust
bind_interrupts!(struct Irqs {
    LCDC1 => lcdc::InterruptHandler<peripherals::LCDC1>;
});
```

### 初始化顺序

1. `sifli_hal::init()` — 含 DLL1 x10 高速时钟
2. PA26 + PA38 供电使能（LCD + Touch 共用）
3. Touch 复位（PA9 LOW 5ms → HIGH → wait 80ms）
4. I2C1 + `Ft6x36::new()` + `init()` + 手势参数配置
5. `spawner.spawn(touch_task(...))` — 启动触摸 task
6. LCDC QSPI 初始化 + DisplayDriver + 背光
7. Framebuffer PSRAM 清零

## 示例文件

| 文件 | 功能 |
|------|------|
| `touch_ft6146.rs` | 纯触摸测试，UART 打印坐标和手势 |
| `touch_firework.rs` | 触摸 + LCDC 烟花，双 task 架构 |

## SDK Reference

SDK driver: `SiFli-SDK/customer/peripherals/ft6146/ft6146.c`
BSP power/reset: `SiFli-SDK/customer/boards/sf32lb52-lchspi-ulp_base/bsp_lcd_tp.c`
Pin mux: `SiFli-SDK/customer/boards/sf32lb52-lchspi-ulp_base/bsp_pinmux.c`
