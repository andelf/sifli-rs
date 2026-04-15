# Local Development Notes

## Build & Flash

Target: `thumbv8m.main-none-eabihf` (SF32LB52x, Cortex-M33)

**必须在 `examples/sf32lb52x/` 目录下执行构建命令。**

Build and flash example (release mode required for flash size):
```bash
cd examples/sf32lb52x
cargo run --release --bin lcdc_eg_co5300_uart_debug
```

## UART Debug

Connect via UART (1Mbps), the USB-serial adapter has reset-on-connect:
```bash
picocom -b 1000000 /dev/cu.usbserial-10 --lower-rts --omap lfcrlf --imap lfcrlf
```

Boot output starts with `SFBL` (SiFli Bootloader), then application output follows.

### 在 Claude Code 中读取 UART 输出

picocom 在非交互模式下不可用，使用 pyserial 读取串口输出（自带 reset 触发）：
```bash
python3 -c "
import serial, time, sys
ser = serial.Serial('/dev/cu.usbserial-10', 1000000, timeout=1, dsrdtr=False, rtscts=False)
ser.rts = False
time.sleep(0.5)
ser.reset_input_buffer()
ser.rts = True; time.sleep(0.1); ser.rts = False  # trigger reset
start = time.time()
while time.time() - start < 15:
    data = ser.read(ser.in_waiting or 1)
    if data:
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()
ser.close()
"
```
调整 `start < 15` 中的秒数来控制采集时长。

## Hardware: LCDC CO5300 AMOLED (1.85", 390x450)

- PA0: LCD Reset
- PA1: Backlight (active HIGH)
- PA2: QSPI TE
- PA3: QSPI CS
- PA4: QSPI CLK
- PA5: QSPI D0
- PA6: QSPI D1
- PA7: QSPI D2
- PA8: QSPI D3
- PA26: Power enable 1 (set HIGH before LCD init)
- PA38: Power enable 2 (set HIGH before LCD init)
- PA18/PA19: UART1 RX/TX (debug, `Uart::new_blocking(USART1, PA18, PA19, ...)`)

## Memory Layout

- FLASH: 0x12020000, 16M - 128K
- RAM: 0x20000000, 512K
- PSRAM: 0x60000000, 8M (initialized by bootloader)

Framebuffer (390*450*2 = 351KB) must be placed in PSRAM via `#[link_section = ".psram_bss"]`, too large for SRAM.

## Display Notes

- CO5300 panel uses RGB pixel order (`PanelSpec::BGR = false`)
- Framebuffer 使用 LittleEndian (ARM native byte order)
- IGNORE_ID_CHECK should be `true` for this panel
- INIT_PAGE_PARAM = 0x20

## Git 工作流

- 功能分支最终 squash merge 到 main，开发过程中追加新 commit 而非 amend。
- 不要主动 amend 已有 commit，除非用户明确要求。
- **禁止 `git push`**：当前环境不允许直接 push 到 GitHub，所有 push 操作由用户手动执行。

## D-Cache 与 DMA

SF32LB52x 在 `sifli_hal::init()` 中启用了 D-Cache (`SCB.enable_dcache`)。
当 LCDC DMA 从 PSRAM 读取 framebuffer 时，必须先刷新 D-Cache，否则 DMA 读到的是缓存中的旧数据，导致屏幕底部出现上一帧残留。

**修复**: 在 `send_pixel_data()` 启动 DMA 前调用 `SCB.clean_dcache_by_address()`。
此规则适用于所有 DMA 场景：CPU 写入 → DMA 读取前必须 clean cache；DMA 写入 → CPU 读取前必须 invalidate cache。
