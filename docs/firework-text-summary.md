# Text Firework Effect (lcdc_firework_text)

## Overview

在 SF32LB52x + CO5300 AMOLED (390x450, QSPI 120MHz) 上实现文字烟花效果。
依次显示 **HAPPY → NEW → YEAR → 2026!**，每个单词由多个火箭同时升空、在空中爆炸后火花汇聚成字形。

## Effect Pipeline

```
底边等间距发射 → 抛物线上升 → 同时到达字符中心 → 爆炸散射 → 归位成字 → 悬停闪烁 → 坠落消散
```

### 1. Multi-Rocket Launch (火箭发射)

- 每个字母对应一个火箭，从屏幕底边等间距发射
- 发射位置均匀分布：`launch_x = margin + span * i / (n - 1)`
- 到达位置固定：每个字母的屏幕中心坐标
- 所有火箭同帧到达（fuse = 25 帧），通过反算抛物线速度实现：
  ```
  vx = (target_x - launch_x) / t
  vy = (target_y - launch_y) / t - g * (t + 1) / 2
  ```

### 2. Explosion & Scatter (爆炸散射, Phase 1: Fly)

- 每个火箭爆炸时产生 2 帧中心闪光 (Flash)
- 火花从爆炸点向外散射（随机方向、随机速度）
- **爆发期 (age < 14 帧)**：轻阻力自由飞行 (drag 245/256)
- **归位期 (age >= 14 帧)**：柔和自导转向 (drag 200/256 + 12% 修正/帧)
- 最大飞行 55 帧或距离目标 < 3px 时 snap 到位

### 3. Hover & Twinkle (悬停闪烁, Phase 2: Hover)

- 火花锁定在字母像素位置，轻微抖动 (±48 sub-pixel)
- 随机亮度闪烁：10% 暗、8% 高亮、82% 正常
- 使用 `draw_blob` 渲染（柔和衰减光团，半径约 2.5px）
- 持续 55-75 帧（约 1 秒）

### 4. Fall & Fade (坠落消散, Phase 3: Fall)

- 重力接管 (g = 1<<6 per frame)，轻阻力 (250/256)
- 亮度随 life 衰减，从 glow 过渡到单像素点
- 40-60 帧后完全消失

### 5. Background Fireworks (背景烟花)

- 文字间歇期有普通牡丹烟花作为填充
- 文字显示期间烟花频率降低 (60 帧间隔，35% 概率)

## Architecture

```
TextSpark (100 个)           Spark (180 个, 背景烟花)
├── TMode::Fly               ├── 24 方向散射
│   ├── 爆发散射 (14帧)       ├── 重力 + 阻力
│   └── 自导归位 (至55帧)     └── 3 级渲染 (big_glow/glow/pixel)
├── TMode::Hover
│   └── 闪烁 + 抖动 (55-75帧)
└── TMode::Fall
    └── 重力 + 衰减 (40-60帧)

TextRocket (每字母1个)        Rocket (4 个, 背景)
├── 底边等间距发射             ├── 随机发射
├── 抛物线精确到达             ├── 随机引信
└── 同帧爆炸                   └── 普通爆炸
```

## Key Techniques

| 技术 | 说明 |
|------|------|
| 5x7 Bitmap Font | 硬编码点阵字形，每字符 5 列 × 7 行 bit pattern |
| Fixed-point Arithmetic | 位置/速度使用 `<<8` 定点数，避免浮点运算 |
| Additive Blending | `blend_add()` 实现光效叠加，不覆盖背景 |
| draw_blob | 5 层衰减光团 (100%→60%→31%→12%→边缘)，模拟柔和光点 |
| Trail History | 每个 TextSpark 记录 8 帧位置历史，渲染为渐淡拖尾 |
| Ballistic Trajectory | 火箭 vy 由抛物线方程反算，保证同帧同时到达 |
| Xorshift RNG | 无需 std 的轻量随机数生成器 |
| PSRAM Framebuffer | 390×450×2 = 351KB 帧缓冲放在 PSRAM (`.psram_bss` 段) |
| D-Cache Coherency | DMA 传输前需 `clean_dcache` (由 display driver 处理) |

## Word Colors

| Word | Color | RGB |
|------|-------|-----|
| HAPPY | Gold | (255, 210, 60) |
| NEW | Red | (255, 70, 50) |
| YEAR | Green | (60, 255, 120) |
| 2026! | Warm White | (255, 245, 210) |

## Timeline (per word)

| Phase | Duration | Frames |
|-------|----------|--------|
| Rocket flight | ~0.4s | 25 |
| Scatter & converge | ~0.9s | 55 |
| Hover & twinkle | ~1.0s | 55-75 |
| Fall & fade | ~0.7s | 40-60 |
| Idle (bg fireworks) | ~1.3s | 70-100 |
| **Total cycle** | **~4.3s** | **~270** |
