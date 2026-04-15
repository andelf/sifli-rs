# I2C 传感器开发笔记

## 硬件连接

| 功能 | 引脚 |
|------|------|
| I2C3 SCL | PA40 |
| I2C3 SDA | PA39 |
| 传感器电源 1 | PA38 (GPIO High) |
| 传感器电源 2 | PA30 (GPIO High) |

电源使能前需要开启 LDO3：
```rust
sifli_hal::pac::PMUC.peri_ldo().modify(|w| {
    w.set_en_vdd33_ldo3(true);
    w.set_vdd33_ldo3_pd(false);
});
```

上电后等待 100ms 再访问 I2C。

## 传感器地址与 ID

| 传感器 | 地址 | WHO_AM_I 寄存器 | 期望值 |
|--------|------|-----------------|--------|
| LSM6DS3TR-C (6轴 IMU) | 0x6A | 0x0F | 0x6A |
| MMC5603NJ (3轴磁力计) | 0x30 | 0x39 | 0x10 |

## 传感器坐标系

通过三次静态测量确定（板子屏幕朝上）：

| 姿态 | Accel X | Accel Y | Accel Z |
|------|---------|---------|---------|
| 水平放置 (屏幕朝上) | ~0 | ~0 | **-7626** |
| 竖直 (屏幕朝向用户) | **-8430** | ~0 | ~0 |
| 竖直后逆时针旋转90° | ~0 | **-8300** | ~0 |

**传感器坐标系（从屏幕正面看）：**
- **+X** = 板子顶部方向 (forward)
- **+Y** = 板子右侧方向 (right)
- **+Z** = 屏幕朝外 (up, 远离桌面)

重力方向 = -Z（约 -8192 LSB ≈ -1g @ ±4g 量程）。

### NED 坐标变换

Madgwick 滤波器及航空人工地平线使用 NED (North-East-Down) 惯例，Z 轴朝下。
传感器 Z 轴朝上，因此喂入滤波器前需 **反转 Z 轴**：

```rust
ax_f =  sensor_ax * 0.122 / 1000.0;       // → g
ay_f =  sensor_ay * 0.122 / 1000.0;
az_f = -(sensor_az * 0.122 / 1000.0);      // 反转 Z

gx_f =  sensor_gx * 17.50 / 1000.0 * PI / 180.0;  // → rad/s
gy_f =  sensor_gy * 17.50 / 1000.0 * PI / 180.0;
gz_f = -(sensor_gz * 17.50 / 1000.0 * PI / 180.0); // 反转 Z

mx_f =  mx_raw as f32;
my_f =  my_raw as f32;
mz_f = -(mz_raw as f32);                   // 反转 Z
```

## 传感器配置

### LSM6DS3TR-C

```
CTRL3_C (0x12) = 0x44  → BDU=1, IF_INC=1
CTRL1_XL(0x10) = 0x48  → ODR=104Hz, FS=±4g
CTRL2_G (0x11) = 0x44  → ODR=104Hz, FS=±500dps
```

数据缩放：
- Accel ±4g: `raw * 0.122 / 1000.0` → g
- Gyro ±500dps: `raw * 17.50 / 1000.0 * PI / 180.0` → rad/s
- 数据寄存器: accel 从 0x28 读 6 字节, gyro 从 0x22 读 6 字节 (little-endian i16)
- STATUS (0x1E): bit0 = accel ready, bit1 = gyro ready

### MMC5603NJ

- SET 操作: `CTRL0 (0x1B) = 0x08` (上电后执行一次)
- 触发测量: `CTRL0 = 0x01` (TM_M bit)
- 等待 ~10ms，检查 STATUS (0x18) bit6 = Meas_M_Done
- 读取 6 字节从 0x00 (big-endian u16, offset binary, 中点 32768 = 0 Gauss)
- 解析: `((buf[0] << 8) | buf[1]) as i32 - 32768`

## Madgwick 滤波器调参

### beta 参数

beta 控制加速度计/磁力计对陀螺仪积分的修正力度：

| beta | 收敛速度 | 平滑度 | 适用场景 |
|------|---------|--------|---------|
| 0.033 | 很慢 (数秒) | 非常平滑 | 高精度导航 |
| 0.1 | 慢 (~1-2秒) | 平滑 | Madgwick 论文默认值 |
| **0.5** | 快 (~0.1秒) | 略有抖动 | **实时显示推荐** |
| 1.0+ | 几乎即时 | 明显抖动 | 快速响应 > 平滑 |

"拖尾"现象（改变姿态后角度慢慢追上来）= beta 太低，滤波器过度信任陀螺仪积分。

### sample_period

应匹配实际滤波器更新频率，而非传感器 ODR。
当前 demo 以 ~30fps 渲染，所以 `sample_period = 1.0 / 30.0`。

## I2C 使用模式

### Async (推荐用于与 LCDC 共存)

```rust
bind_interrupts!(struct Irqs {
    I2C3 => i2c::InterruptHandler<peripherals::I2C3>;
});

let mut i2c = I2c::new(p.I2C3, p.PA40, p.PA39, Irqs, i2c::Config::default());
i2c.write_read(addr, &[reg], &mut buf).await?;
```

### Blocking

```rust
let mut i2c = I2c::new_blocking(p.I2C3, p.PA40, p.PA39, i2c::Config::default());
i2c.blocking_write_read(addr, &[reg], &mut buf)?;
```

Async 和 LCDC 共用中断绑定时，合并到同一个 `bind_interrupts!` 块：
```rust
bind_interrupts!(struct Irqs {
    LCDC1 => sifli_hal::lcdc::InterruptHandler<peripherals::LCDC1>;
    I2C3 => i2c::InterruptHandler<peripherals::I2C3>;
});
```
