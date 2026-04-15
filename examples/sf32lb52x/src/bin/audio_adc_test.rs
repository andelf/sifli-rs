//! Minimal audio ADC (ADCIN) recording test - PAC level
//!
//! Goal: verify ADCIN microphone path works by recording samples via
//! AUDCODEC ADC → AUDPRC RX_CH0 → DMA → buffer, then printing them over UART.
//!
//! MIC: LMA2718T421 on ADCIN1 (analog electret mic)
//! Path: ADCIN1 → AUDCODEC sigma-delta ADC1 → CH0 digital → AUDPRC RX → DMA → SRAM

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;

use embassy_executor::Spawner;
use embassy_time::Timer;
use embedded_io::Write as _;

use sifli_hal::dma::{self, TransferOptions};
use sifli_hal::usart::{Config as UartConfig, Uart};

fn delay_us(us: u32) {
    cortex_m::asm::delay(us * 48);
}
fn delay_ms(ms: u32) {
    for _ in 0..ms {
        delay_us(1000);
    }
}

// Recording buffer: 480 stereo samples = 10ms @ 48kHz
// Each u32 = [R:hi16 | L:lo16] packed stereo
const BUF_LEN: usize = 480;
static mut REC_BUF: [u32; BUF_LEN] = [0u32; BUF_LEN];

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());

    // UART debug
    let mut uart_config = UartConfig::default();
    uart_config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, uart_config).unwrap();
    let _ = writeln!(usart, "\r\n=== Audio ADC (ADCIN) Recording Test v2 ===");

    // ========== CLOCKS ==========
    sifli_hal::pac::PMUC.hxt_cr1().modify(|w| w.set_buf_aud_en(true));
    sifli_hal::pac::HPSYS_RCC.enr2().modify(|w| {
        w.set_audcodec(true);
        w.set_audprc(true);
    });

    // CRITICAL: Enable LPSYS_RCC AUDCODEC clock (bit 24 of ENR1)
    // On SF32LB52x, the ADC analog portion still uses LP clock domain.
    // The C SDK does: hwp_lpsys_rcc->ENR1 |= LPSYS_RCC_ENR1_AUDCODEC;
    // LPSYS_RCC_BASE = 0x40000000, ENR1 at offset 0x04, AUDCODEC = bit 24
    unsafe {
        let lpsys_rcc_enr1 = 0x4000_0004 as *mut u32;
        let val = core::ptr::read_volatile(lpsys_rcc_enr1);
        core::ptr::write_volatile(lpsys_rcc_enr1, val | (1 << 24));
    }

    delay_ms(1);

    let codec = sifli_hal::pac::AUDCODEC;
    let audprc = sifli_hal::pac::AUDPRC;

    // ========== AUDCODEC: Bandgap + PLL (HAL_TURN_ON_PLL) ==========
    // C SDK: BG_CFG0 direct write with VREF_SEL=4 (3.3V AVDD)
    codec.bg_cfg0().write(|w| {
        w.set_en(true);
        w.set_lp_mode(false);
        w.set_vref_sel(4);          // 4: 3.3V AVDD (C SDK default)
        w.set_en_smpl(false);       // initially disabled
        w.set_en_rcflt(true);       // RC filter enabled (C SDK: 1)
        w.set_mic_vref_sel(4);      // C SDK: 4
    });
    codec.bg_cfg1().write(|w| w.0 = 48000);
    codec.bg_cfg2().write(|w| w.0 = 48_000_000);
    delay_us(100);
    // C SDK: doesn't enable EN_SMPL here, waits for refgen init
    delay_us(100);

    // PLL analog enable (C SDK: HAL_TURN_ON_PLL step 3)
    codec.pll_cfg0().modify(|w| w.set_en_iary(true));
    codec.pll_cfg0().modify(|w| w.set_en_vco(true));
    codec.pll_cfg0().modify(|w| w.set_en_ana(true));
    codec.pll_cfg0().modify(|w| w.set_icp_sel(8));
    codec.pll_cfg2().modify(|w| w.set_en_dig(true));
    codec.pll_cfg3().modify(|w| w.set_en_sdm(true));
    codec.pll_cfg4().modify(|w| w.set_en_clk_dig(true));
    delay_us(50);

    // ========== Refgen Init (HAL_AUCODEC_Refgen_Init) ==========
    codec.bg_cfg0().modify(|w| w.set_en_smpl(false));
    codec.refgen_cfg().modify(|w| { w.set_en_chop(false); w.set_en(true); });
    // PLL_CFG5 (0x50088098): enable chopping clocks for BG and refgen
    // EN_CLK_CHOP_BG = bit 7, EN_CLK_CHOP_REFGEN = bit 15
    unsafe {
        let pll_cfg5 = 0x5008_8098 as *mut u32;
        let val = core::ptr::read_volatile(pll_cfg5);
        core::ptr::write_volatile(pll_cfg5, val | (1 << 7) | (1 << 15));
    }
    delay_ms(2);
    codec.bg_cfg0().modify(|w| w.set_en_smpl(true));
    let _ = writeln!(usart, "Bandgap+Refgen OK");

    // VCO calibration
    let target_cnt: u32 = 1838;
    codec.pll_cfg0().modify(|w| w.set_open(true));
    codec.pll_cfg2().modify(|w| w.set_en_lf_vcin(true));
    codec.pll_cal_cfg().write(|w| { w.set_en(false); w.set_len(2000); });

    let mut fc_vco: u32 = 16;
    let mut delta: u32 = 8;
    while delta != 0 {
        codec.pll_cfg0().modify(|w| w.set_fc_vco(0));
        codec.pll_cfg0().modify(|w| w.set_fc_vco(fc_vco as u8));
        codec.pll_cal_cfg().modify(|w| w.set_en(true));
        while !codec.pll_cal_cfg().read().done() {}
        let cnt = codec.pll_cal_result().read().pll_cnt() as u32;
        codec.pll_cal_cfg().modify(|w| w.set_en(false));
        if cnt < target_cnt { fc_vco += delta; }
        else if cnt > target_cnt { fc_vco -= delta; }
        delta >>= 1;
    }
    codec.pll_cfg0().modify(|w| w.set_fc_vco(0));
    codec.pll_cfg0().modify(|w| w.set_fc_vco(fc_vco as u8));
    codec.pll_cfg2().modify(|w| w.set_en_lf_vcin(false));
    codec.pll_cfg0().modify(|w| w.set_open(false));
    delay_us(50);

    codec.pll_cfg2().modify(|w| w.set_rstb(true));
    delay_us(50);
    codec.pll_cfg3().write(|w| {
        w.set_sdin(0); w.set_fcw(5);
        w.set_en_sdm(true); w.set_sdmin_bypass(true);
    });
    codec.pll_cfg3().modify(|w| w.set_sdm_update(true));
    codec.pll_cfg3().modify(|w| w.set_sdmin_bypass(false));
    codec.pll_cfg2().modify(|w| w.set_rstb(false));
    delay_us(50);
    codec.pll_cfg2().modify(|w| w.set_rstb(true));
    delay_us(50);

    // Check PLL lock
    codec.pll_cfg1().modify(|w| { w.set_csd_en(true); w.set_csd_rst(true); });
    delay_us(50);
    codec.pll_cfg1().modify(|w| w.set_csd_rst(false));
    delay_us(100);
    let locked = !codec.pll_stat().read().unlock();
    let _ = writeln!(usart, "PLL fc_vco={} {}", fc_vco, if locked { "LOCKED" } else { "UNLOCKED!" });
    if locked { codec.pll_cfg1().modify(|w| w.set_csd_en(false)); }

    // ========== AUDCODEC: Config_Analog_ADCPath ==========
    // Step 1: MICBIAS enable (C SDK: Config_Analog_ADCPath lines 537-541)
    codec.bg_cfg0().modify(|w| w.set_en_smpl(false));
    codec.adc_ana_cfg().modify(|w| w.set_micbias_en(true));
    codec.adc_ana_cfg().modify(|w| w.set_micbias_chop_en(false));
    delay_ms(2);
    codec.bg_cfg0().modify(|w| w.set_en_smpl(true));
    let bg0_after = codec.bg_cfg0().read();
    let _ = writeln!(usart, "MICBIAS enabled (BG_CFG0=0x{:08x} vref_sel={} mic_vref_sel={})",
        bg0_after.0, bg0_after.vref_sel(), bg0_after.mic_vref_sel());

    // ========== AUDCODEC: ADC analog clocks (PLL_CFG6) ==========
    // C SDK codec_adc_clk_config[48kHz] = {48000, 0, 5, 0, 0, 1, 5, 0}
    //   sel_clk_adc = 1 (PLL for ADC1/ADC2 analog clocks!)
    //   sel_clk_adc_source = 0 (XTAL master)
    codec.pll_cfg6().write(|w| {
        w.set_sel_clk_chop_micbias(3);
        w.set_en_clk_chop_micbias(true);
        // ADC2 analog clock - must use PLL!
        w.set_sel_clk_adc2(true);      // PLL (C SDK: sel_clk_adc=1)
        w.set_diva_clk_adc2(5);
        w.set_en_clk_adc2(true);
        // ADC1 analog clock - must use PLL!
        w.set_sel_clk_adc1(true);      // PLL (C SDK: sel_clk_adc=1)
        w.set_diva_clk_adc1(5);
        w.set_en_clk_adc1(true);
        // ADC0 (digital) clock
        w.set_sel_clk_adc0(true);      // PLL
        w.set_diva_clk_adc0(5);
        w.set_en_clk_adc0(true);
        // Master clock source
        w.set_sel_clk_adc_source(0);   // XTAL
    });
    // Reset PLL after clock config change (C SDK does this)
    codec.pll_cfg2().modify(|w| w.set_rstb(false));
    delay_ms(1);
    codec.pll_cfg2().modify(|w| w.set_rstb(true));
    delay_us(50);

    let _ = writeln!(usart, "ADC clocks configured");

    // ========== AUDCODEC: ADC1 analog power-up ==========
    // Print defaults BEFORE config (to see bootloader values)
    let _ = writeln!(usart, "Defaults: ADC1_CFG1=0x{:08x} ADC1_CFG2=0x{:08x} ADC2_CFG1=0x{:08x}",
        codec.adc1_cfg1().read().0, codec.adc1_cfg2().read().0, codec.adc2_cfg1().read().0);

    // Use modify() like C SDK to preserve bootloader defaults for bias fields
    // C SDK sequence: set FSP, then VCMST, then CLEAR, then GC, then EN, then clear RSTB, then VREF_SEL
    codec.adc1_cfg1().modify(|w| w.set_fsp(0));
    codec.adc1_cfg1().modify(|w| w.set_vcmst(true));
    codec.adc1_cfg2().modify(|w| w.set_clear(true));
    codec.adc1_cfg1().modify(|w| w.set_gc(1));         // 0dB gain
    // Ensure SF32LB52x-specific bits are off
    codec.adc1_cfg1().modify(|w| { w.set_dacn_en(false); w.set_diff_en(false); });
    codec.adc1_cfg2().modify(|w| w.set_en(true));
    codec.adc1_cfg2().modify(|w| w.set_rstb(false));    // hold in reset
    codec.adc1_cfg1().modify(|w| w.set_vref_sel(2));

    // ADC2 analog power-up (same sequence)
    codec.adc2_cfg1().modify(|w| w.set_fsp(0));
    codec.adc2_cfg1().modify(|w| w.set_vcmst(true));
    codec.adc2_cfg2().modify(|w| w.set_clear(true));
    codec.adc2_cfg1().modify(|w| w.set_gc(1));
    codec.adc2_cfg2().modify(|w| w.set_en(true));
    codec.adc2_cfg2().modify(|w| w.set_rstb(false));
    codec.adc2_cfg1().modify(|w| w.set_vref_sel(2));

    // Wait 20ms for analog settling (C SDK: HAL_Delay(20))
    delay_ms(20);

    // Release reset, clear VCMST and CLEAR (C SDK exact order)
    codec.adc1_cfg2().modify(|w| w.set_rstb(true));
    codec.adc1_cfg1().modify(|w| w.set_vcmst(false));
    codec.adc1_cfg2().modify(|w| w.set_clear(false));
    codec.adc2_cfg2().modify(|w| w.set_rstb(true));
    codec.adc2_cfg1().modify(|w| w.set_vcmst(false));
    codec.adc2_cfg2().modify(|w| w.set_clear(false));

    let _ = writeln!(usart, "ADC analog powered up");

    // ========== PHASE 1: APB mode test (bypass AUDPRC+DMA) ==========
    let _ = writeln!(usart, "\r\n--- Phase 1: APB direct read test (op_mode=1) ---");

    // CFG: adc_en_dly_sel=3
    codec.cfg().modify(|w| w.set_adc_en_dly_sel(3));

    // ADC_CFG: APB mode (op_mode=1), XTAL, div=5, OSR=200
    codec.adc_cfg().write(|w| {
        w.set_osr_sel(0);          // OSR=200
        w.set_op_mode(1);          // APB mode: read directly from ADC_CH0_ENTRY
        w.set_path_reset(false);
        w.set_clk_src_sel(false);  // XTAL 48MHz
        w.set_clk_div(5);          // 48/(5+1)=8MHz
    });

    // ADC_CH0_CFG: enable, HPF on, 16-bit, max digital gain, DMA enabled for APB mode
    codec.adc_ch0_cfg().write(|w| {
        w.set_enable(true);
        w.set_hpf_bypass(false);
        w.set_hpf_coef(0x7);
        w.set_stb_inv(false);
        w.set_dma_en(true);        // APB mode needs DMA_EN to push data to ENTRY register
        w.set_rough_vol(0xc);      // +12dB
        w.set_fine_vol(0);
        w.set_data_format(true);   // 16-bit
    });

    // Enable ADC digital
    codec.cfg().modify(|w| w.set_adc_enable(true));

    // Print register readback for verification
    let adc_cfg_val = codec.adc_cfg().read().0;
    let ch0_cfg_val = codec.adc_ch0_cfg().read().0;
    let cfg_val = codec.cfg().read().0;
    let adc1_cfg1_val = codec.adc1_cfg1().read().0;
    let adc1_cfg2_val = codec.adc1_cfg2().read().0;
    let adc2_cfg1_val = codec.adc2_cfg1().read().0;
    let adc2_cfg2_val = codec.adc2_cfg2().read().0;
    let pll_cfg6_val = codec.pll_cfg6().read().0;
    let ana_cfg_val = codec.adc_ana_cfg().read().0;
    let bg0_val = codec.bg_cfg0().read().0;

    let _ = writeln!(usart, "Register readback:");
    let _ = writeln!(usart, "  CFG       = 0x{:08x}", cfg_val);
    let _ = writeln!(usart, "  ADC_CFG   = 0x{:08x}", adc_cfg_val);
    let _ = writeln!(usart, "  ADC_CH0   = 0x{:08x}", ch0_cfg_val);
    let _ = writeln!(usart, "  ADC1_CFG1 = 0x{:08x}", adc1_cfg1_val);
    let _ = writeln!(usart, "  ADC1_CFG2 = 0x{:08x}", adc1_cfg2_val);
    let _ = writeln!(usart, "  ADC2_CFG1 = 0x{:08x}", adc2_cfg1_val);
    let _ = writeln!(usart, "  ADC2_CFG2 = 0x{:08x}", adc2_cfg2_val);
    let _ = writeln!(usart, "  PLL_CFG6  = 0x{:08x}", pll_cfg6_val);
    let _ = writeln!(usart, "  ANA_CFG   = 0x{:08x}", ana_cfg_val);
    let _ = writeln!(usart, "  BG_CFG0   = 0x{:08x}", bg0_val);

    // Check FIFO status immediately
    let apb_stat0 = unsafe { core::ptr::read_volatile(0x50088018 as *const u32) };
    let irq0 = unsafe { core::ptr::read_volatile(0x50088008 as *const u32) };
    let _ = writeln!(usart, "  Immediate: APB_STAT=0x{:08x} IRQ=0x{:08x}", apb_stat0, irq0);

    // Wait for ADC to produce data
    delay_ms(50);

    // Check FIFO status after delay
    let apb_stat1 = unsafe { core::ptr::read_volatile(0x50088018 as *const u32) };
    let irq1 = unsafe { core::ptr::read_volatile(0x50088008 as *const u32) };
    let _ = writeln!(usart, "  After 50ms: APB_STAT=0x{:08x} IRQ=0x{:08x}", apb_stat1, irq1);
    let _ = writeln!(usart, "  ADC_CH0 FIFO cnt={}", (apb_stat1 >> 16) & 0xf);

    // Also read LPSYS_RCC_ENR1 to verify our write
    let lp_enr1 = unsafe { core::ptr::read_volatile(0x40000004 as *const u32) };
    let _ = writeln!(usart, "  LPSYS_RCC_ENR1=0x{:08x}", lp_enr1);

    // Read ADC_CH0_ENTRY directly (APB mode)
    let _ = writeln!(usart, "APB reads (CH0_ENTRY, 20 samples):");
    for i in 0..20u32 {
        let val = codec.adc_ch0_entry().read().0;
        let l = val as i16;
        let r = (val >> 16) as i16;
        let _ = writeln!(usart, "  [{:2}] 0x{:08x} L={:6} R={:6}", i, val, l, r);
        delay_us(500); // ~2 samples at 48kHz
    }

    // Also try raw data mode (op_mode=2) to see if analog front-end works
    let _ = writeln!(usart, "\r\n--- Phase 1b: Raw data APB mode (op_mode=2) ---");
    codec.cfg().modify(|w| w.set_adc_enable(false));
    delay_us(100);
    codec.adc_cfg().modify(|w| w.set_op_mode(2));
    codec.cfg().modify(|w| w.set_adc_enable(true));
    delay_ms(50);

    let _ = writeln!(usart, "Raw ADC reads (CH0_ENTRY, 20 samples):");
    for i in 0..20u32 {
        let val = codec.adc_ch0_entry().read().0;
        let _ = writeln!(usart, "  [{:2}] 0x{:08x}", i, val);
        delay_us(500);
    }

    // ========== PHASE 2: Normal mode with DMA ==========
    let _ = writeln!(usart, "\r\n--- Phase 2: Normal mode (op_mode=0) + DMA ---");

    // Disable ADC, switch to normal mode
    codec.cfg().modify(|w| w.set_adc_enable(false));
    delay_us(100);

    // ADC_CFG: normal mode (op_mode=0)
    codec.adc_cfg().write(|w| {
        w.set_osr_sel(0);
        w.set_op_mode(0);          // normal mode → AUDPRC RX
        w.set_path_reset(false);
        w.set_clk_src_sel(false);
        w.set_clk_div(5);
    });

    // ADC_CH0_CFG: no APB DMA for normal mode
    codec.adc_ch0_cfg().write(|w| {
        w.set_enable(true);
        w.set_hpf_bypass(false);
        w.set_hpf_coef(0x7);
        w.set_stb_inv(false);
        w.set_dma_en(false);       // data goes via AUDPRC, not APB
        w.set_rough_vol(0xc);
        w.set_fine_vol(0);
        w.set_data_format(true);
    });

    // Also enable CH1
    codec.adc_ch1_cfg().write(|w| {
        w.set_enable(true);
        w.set_hpf_bypass(false);
        w.set_hpf_coef(0x7);
        w.set_stb_inv(false);
        w.set_dma_en(false);
        w.set_rough_vol(0xc);
        w.set_fine_vol(0);
        w.set_data_format(true);
    });

    // Enable ADC digital
    codec.cfg().modify(|w| w.set_adc_enable(true));

    // ========== AUDPRC: Init ==========
    audprc.cfg().modify(|w| w.set_enable(false));
    audprc.cfg().modify(|w| { w.set_dac_path_flush(true); w.set_adc_path_flush(true); });
    delay_us(10);
    audprc.cfg().modify(|w| { w.set_dac_path_flush(false); w.set_adc_path_flush(false); });

    audprc.cfg().modify(|w| {
        w.set_audclk_div(0);
        w.set_stb_clk_sel(false);  // XTAL
        w.set_auto_gate_en(true);
    });
    audprc.cfg().modify(|w| w.set_audclk_div_update(true));

    // STB: 48MHz / 1000 = 48kHz strobe
    audprc.stb().write(|w| { w.set_dac_div(1000); w.set_adc_div(1000); });

    // ADC path config: source = AUDCODEC, 0dB volume
    audprc.adc_path_cfg0().write(|w| {
        w.set_rough_vol_l(0x6);    // 0dB
        w.set_fine_vol_l(0);
        w.set_rough_vol_r(0x6);    // 0dB
        w.set_fine_vol_r(0);
        w.set_src_sel(false);      // source = AUDCODEC
        w.set_data_swap(false);
        w.set_rx2tx_loopback(false);
    });

    // RX_CH0: 16-bit stereo, DMA masked initially
    audprc.rx_ch0_cfg().write(|w| {
        w.set_enable(false);
        w.set_format(false);       // 16-bit
        w.set_mode(true);          // stereo (L+R packed in one u32)
        w.set_dma_msk(true);       // masked until DMA ready
    });

    // Enable ADC path + global
    audprc.cfg().modify(|w| w.set_adc_path_en(true));
    audprc.cfg().modify(|w| w.set_enable(true));

    let _ = writeln!(usart, "AUDPRC configured");

    // ========== DMA: circular, peripheral (RX_CH0_ENTRY) → memory ==========
    let rx_entry_addr = audprc.rx_ch0_entry().as_ptr() as *mut u32;

    let mut opts = TransferOptions::default();
    opts.circular = true;  // continuous recording

    let transfer = unsafe {
        dma::Transfer::new_read(
            p.DMAC1_CH2,
            dma::Request::AudprcRxCh0,
            rx_entry_addr,
            &mut *core::ptr::addr_of_mut!(REC_BUF),
            opts,
        )
    };

    // Unmask DMA + enable RX_CH0
    audprc.rx_ch0_cfg().modify(|w| {
        w.set_dma_msk(false);
        w.set_enable(true);
    });

    let _ = writeln!(usart, "DMA circular started, recording continuously...");
    let _ = writeln!(usart, "Try clapping or speaking near the mic!\r\n");

    // Keep transfer alive
    core::mem::forget(transfer);

    // ========== Continuous monitoring loop ==========
    let mut round = 0u32;
    loop {
        Timer::after_millis(500).await;

        // Invalidate D-Cache before CPU reads DMA-written buffer
        unsafe {
            let mut scb = cortex_m::Peripherals::steal().SCB;
            scb.invalidate_dcache_by_address(
                core::ptr::addr_of!(REC_BUF) as usize,
                core::mem::size_of_val(&*core::ptr::addr_of!(REC_BUF)),
            );
        }

        let buf = unsafe { &*core::ptr::addr_of!(REC_BUF) };

        // Compute L and R channel statistics
        let mut min_l: i16 = i16::MAX;
        let mut max_l: i16 = i16::MIN;
        let mut min_r: i16 = i16::MAX;
        let mut max_r: i16 = i16::MIN;
        for &w in buf.iter() {
            let l = w as i16;
            let r = (w >> 16) as i16;
            if l < min_l { min_l = l; }
            if l > max_l { max_l = l; }
            if r < min_r { min_r = r; }
            if r > max_r { max_r = r; }
        }
        let pp_l = max_l as i32 - min_l as i32;
        let pp_r = max_r as i32 - min_r as i32;

        // Visual bar for L channel
        let bar_len = ((pp_l as u32).min(32768) * 40 / 32768) as usize;
        let mut bar = [b' '; 40];
        for b in bar.iter_mut().take(bar_len) {
            *b = b'#';
        }
        let bar_str = core::str::from_utf8(&bar).unwrap_or("");

        let _ = writeln!(usart, "[{:4}] L: pp={:5} [{:6}..{:6}] R: pp={:5} [{:6}..{:6}] |{}|",
            round, pp_l, min_l, max_l, pp_r, min_r, max_r, bar_str);

        // Every 10th round, print diagnostics
        if round % 10 == 0 {
            let _ = writeln!(usart, "  raw hex (first 8):");
            for i in 0..8 {
                let w = buf[i];
                let _ = writeln!(usart, "    [{:2}] 0x{:08x}  L={:6} R={:6}", i, w, w as i16, (w >> 16) as i16);
            }
        }

        round += 1;
    }
}
