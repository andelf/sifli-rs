# SF32LB52x Audio ADC (ADCIN) 开发笔记

## 硬件概述

- **芯片**: SF32LB52x (Cortex-M33), 集成 AUDCODEC (Sigma-Delta ADC + DAC)
- **麦克风**: LMA2718T421 (模拟硅麦/MEMS), 接 ADCIN1 专用模拟引脚
- **音频路径**: ADCIN1 → AUDCODEC Sigma-Delta ADC1 → CH0 数字滤波 → AUDPRC RX → DMA → SRAM

## SF32LB52x 与其他 SF32 芯片的关键差异

### 统一 AUDCODEC

SF32LB52x 只有**一个统一的 AUDCODEC** (0x50088000), 而 SF32LB56x/58x 有独立的 HP (DAC) 和 LP (ADC) 两个 AUDCODEC 实例。

C SDK 源码中 `hwp_audcodec_lp` 在 SF32LB52x 上**不存在**。ROM 函数 (`__HAL_ROM_USED`) 在 52x 上会映射到统一的 `hwp_audcodec`。

### ADC1_CFG1 寄存器差异

SF32LB52x 的 ADC1_CFG1 比 LP 版本多出以下字段:
- `DACN_EN` (bit 21): DAC 环回到 ADC 输入
- `DIFF_EN` (bit 22): 差分输入模式
- `GC` 字段: 3 bits (0-7), 而 LP 版本是 5 bits (0-31)

### ADCIN 引脚

ADCIN1/ADCIN2 是**专用模拟引脚**, 无需 GPIO/pinmux 配置。在 C SDK 的 `bsp_pinmux.c` 中没有任何 ADCIN 相关设置。

### 时钟使能

SF32LB52x 上 `RCC_MOD_AUDCODEC_LP` 和 `RCC_MOD_AUDCODEC` 都映射到同一个 `HPSYS_RCC.ENR2.AUDCODEC`。`LPSYS_RCC_ENR1` bit 24 (`AUDCODEC`) 在 52x 头文件中未定义, 写入无效。

## 完整初始化流程

以下流程参照 C SDK 的 `HAL_TURN_ON_PLL()` + `HAL_AUCODEC_Refgen_Init()` + `HAL_AUDCODEC_Config_Analog_ADCPath()`:

### 1. 时钟使能

```rust
// HXT audio buffer
PMUC.hxt_cr1().modify(|w| w.set_buf_aud_en(true));
// HPSYS RCC: AUDCODEC + AUDPRC
HPSYS_RCC.enr2().modify(|w| { w.set_audcodec(true); w.set_audprc(true); });
```

### 2. Bandgap 配置 (BG_CFG0)

```rust
codec.bg_cfg0().write(|w| {
    w.set_en(true);
    w.set_lp_mode(false);
    w.set_vref_sel(4);       // 4: 3.3V AVDD
    w.set_en_smpl(false);    // 先禁用, 后续再使能
    w.set_en_rcflt(true);
    w.set_mic_vref_sel(4);
});
codec.bg_cfg1().write(|w| w.0 = 48000);
codec.bg_cfg2().write(|w| w.0 = 48_000_000);
delay_us(200);
```

**VREF_SEL 必须匹配实际 AVDD 电压**: 4 = 3.3V, 2 = 1.8V。错误的 VREF_SEL 会导致参考电压不匹配。

### 3. PLL 使能与 VCO 校准

```rust
codec.pll_cfg0().modify(|w| w.set_en_iary(true));
codec.pll_cfg0().modify(|w| w.set_en_vco(true));
codec.pll_cfg0().modify(|w| w.set_en_ana(true));
codec.pll_cfg0().modify(|w| w.set_icp_sel(8));
codec.pll_cfg2().modify(|w| w.set_en_dig(true));
codec.pll_cfg3().modify(|w| w.set_en_sdm(true));
codec.pll_cfg4().modify(|w| w.set_en_clk_dig(true));
delay_us(50);
// ... VCO binary search calibration (target_cnt=1838) ...
```

### 4. Refgen 初始化

```rust
codec.bg_cfg0().modify(|w| w.set_en_smpl(false));
codec.refgen_cfg().modify(|w| { w.set_en_chop(false); w.set_en(true); });
// PLL_CFG5 (0x50088098): 使能 BG 和 refgen 的 chopping 时钟
unsafe {
    let pll_cfg5 = 0x5008_8098 as *mut u32;
    let val = core::ptr::read_volatile(pll_cfg5);
    core::ptr::write_volatile(pll_cfg5, val | (1 << 7) | (1 << 15));
}
delay_ms(2);
codec.bg_cfg0().modify(|w| w.set_en_smpl(true));
```

### 5. MICBIAS 使能

```rust
codec.bg_cfg0().modify(|w| w.set_en_smpl(false));
codec.adc_ana_cfg().modify(|w| w.set_micbias_en(true));
codec.adc_ana_cfg().modify(|w| w.set_micbias_chop_en(false));
delay_ms(2);
codec.bg_cfg0().modify(|w| w.set_en_smpl(true));
```

### 6. ADC 模拟时钟 (PLL_CFG6)

```rust
codec.pll_cfg6().write(|w| {
    w.set_sel_clk_chop_micbias(3);
    w.set_en_clk_chop_micbias(true);
    w.set_sel_clk_adc2(true);   // PLL (sel_clk_adc=1)
    w.set_diva_clk_adc2(5);
    w.set_en_clk_adc2(true);
    w.set_sel_clk_adc1(true);   // PLL
    w.set_diva_clk_adc1(5);
    w.set_en_clk_adc1(true);
    w.set_sel_clk_adc0(true);   // PLL
    w.set_diva_clk_adc0(5);
    w.set_en_clk_adc0(true);
    w.set_sel_clk_adc_source(0); // XTAL
});
// PLL 复位 (配置 PLL_CFG6 后必须)
codec.pll_cfg2().modify(|w| w.set_rstb(false));
delay_ms(1);
codec.pll_cfg2().modify(|w| w.set_rstb(true));
```

ADC1/ADC2 模拟时钟源**必须选择 PLL** (`sel_clk_adc=true`), 而非 XTAL。C SDK `codec_adc_clk_config[48kHz]` 中 `sel_clk_adc=1`。

### 7. ADC 模拟配置 (关键!)

```rust
// !! 必须使用 modify(), 不能用 write() !!
codec.adc1_cfg1().modify(|w| w.set_fsp(0));
codec.adc1_cfg1().modify(|w| w.set_vcmst(true));
codec.adc1_cfg2().modify(|w| w.set_clear(true));
codec.adc1_cfg1().modify(|w| w.set_gc(1));  // 0dB
codec.adc1_cfg1().modify(|w| { w.set_dacn_en(false); w.set_diff_en(false); });
codec.adc1_cfg2().modify(|w| w.set_en(true));
codec.adc1_cfg2().modify(|w| w.set_rstb(false));  // 保持复位
codec.adc1_cfg1().modify(|w| w.set_vref_sel(2));
// ADC2 同理...

delay_ms(20);  // 等待模拟稳定

// 释放复位
codec.adc1_cfg2().modify(|w| w.set_rstb(true));
codec.adc1_cfg1().modify(|w| w.set_vcmst(false));
codec.adc1_cfg2().modify(|w| w.set_clear(false));
```

### 8. 数字路径配置

```rust
// AUDCODEC 数字: op_mode=0 (normal → AUDPRC)
codec.adc_cfg().write(|w| {
    w.set_osr_sel(0); w.set_op_mode(0);
    w.set_clk_src_sel(false); w.set_clk_div(5);
});
codec.adc_ch0_cfg().write(|w| {
    w.set_enable(true); w.set_hpf_coef(0x7);
    w.set_rough_vol(0xc); w.set_data_format(true); // 16-bit
});
codec.cfg().modify(|w| w.set_adc_enable(true));

// AUDPRC: ADC path
audprc.stb().write(|w| { w.set_adc_div(1000); w.set_dac_div(1000); });
audprc.adc_path_cfg0().write(|w| {
    w.set_rough_vol_l(0x6); w.set_rough_vol_r(0x6); // 0dB
});
audprc.rx_ch0_cfg().write(|w| {
    w.set_format(false); w.set_mode(true); // 16-bit stereo packed
    w.set_dma_msk(true); // DMA masked until ready
});
audprc.cfg().modify(|w| { w.set_adc_path_en(true); w.set_enable(true); });
```

### 9. DMA 启动

```rust
let transfer = dma::Transfer::new_read(
    dmac_ch, dma::Request::AudprcRxCh0,
    audprc.rx_ch0_entry().as_ptr(),
    &mut rec_buf, TransferOptions { circular: true, ..Default::default() },
);
audprc.rx_ch0_cfg().modify(|w| { w.set_dma_msk(false); w.set_enable(true); });
```

DMA 写入 → CPU 读取前必须 invalidate D-Cache:
```rust
scb.invalidate_dcache_by_address(buf_addr, buf_size);
```

## 调试过程中踩过的坑

### 坑 1: write() vs modify() — 根本原因

**症状**: ADC 输出恒定 -1 (0xFFFF), sigma-delta 原始数据全 1。

**原因**: `ADC1_CFG1` 寄存器的 bootloader 默认值为 `0x00065b33`, 包含关键的运放偏置电流设置:
- `peri_bm` (bits[1:0])
- `bm_int1` (bits[14:12])
- `bm_int2` (bits[11:9])

使用 `write()` 会先将整个寄存器清零再写入指定位, 导致这些偏置电流被清为 0, 内部运放无法正常工作, sigma-delta 调制器输出卡在满量程。

**修复**: 使用 `modify()` 替代 `write()`, 只修改需要改变的位, 保留 bootloader 设置的偏置电流默认值。这与 C SDK 的 read-modify-write (`|=`, `&=`) 行为一致。

**教训**: 对于模拟外设寄存器, 除非完全理解所有字段含义并显式设置每个字段, 否则**必须使用 modify() 而非 write()**。Bootloader/ROM 可能已经校准了某些模拟参数。

### 坑 2: BG_CFG0 VREF_SEL 不匹配

Bootloader 默认 `VREF_SEL=12` (2.2V), 但实际 AVDD 是 3.3V。C SDK `HAL_TURN_ON_PLL` 显式设置 `VREF_SEL=4` (3.3V)。

虽然最终修复是 modify/write 问题, 但 VREF_SEL 也必须正确设置。

### 坑 3: ADC 模拟时钟源选择错误

最初将 `sel_clk_adc1`/`sel_clk_adc2` 设为 `false` (XTAL), 但 C SDK 的 `codec_adc_clk_config[48kHz]` 中 `sel_clk_adc=1`, 表示 ADC1/ADC2 的模拟时钟源应选 PLL。

### 坑 4: PLL_CFG5 chopping 时钟未使能

C SDK 的 `HAL_AUCODEC_Refgen_Init` 会使能 `PLL_CFG5.EN_CLK_CHOP_BG` 和 `EN_CLK_CHOP_REFGEN`。此寄存器不在当前 PAC 中, 需要用裸地址 `0x50088098` 访问。

### 坑 5: APB_STAT 诊断的价值

`APB_STAT` (0x50088018) 中的 `ADC_CH0_FIFO_CNT` (bits[19:16]) 可以确认 FIFO 是否有数据。当 FIFO 计数 > 0 时, 说明数字路径工作正常, 问题在模拟域。

## op_mode 说明

| op_mode | 描述 | 数据路径 |
|---------|------|----------|
| 0 | Normal | AUDCODEC → AUDPRC RX → DMA |
| 1 | APB | AUDCODEC → ADC_CH0_ENTRY (直接读) |
| 2 | Raw | Sigma-delta 原始比特流 → ADC_CH0_ENTRY |

正常录音使用 `op_mode=0`。C SDK 驱动初始默认 `opmode=1`, 在 `AUDIO_CTL_SETINPUT(AUDPRC_RX_FROM_CODEC)` 时切换为 0。

## 数据格式

`data_format=true` (16-bit): 每个 DMA word (u32) = `[R:hi16 | L:lo16]`, 有符号 16-bit PCM。

## 寄存器地址备忘

| 寄存器 | 地址 | 说明 |
|--------|------|------|
| AUDCODEC_BASE | 0x50088000 | |
| APB_STAT | 0x50088018 | FIFO 状态 |
| PLL_CFG5 | 0x50088098 | Chopping 时钟 (PAC 中缺失) |
| LPSYS_RCC_BASE | 0x40000000 | |
