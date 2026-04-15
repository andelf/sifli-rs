#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Timer;
use sifli_hal::timer::{SimplePwm, PwmPin, Channel, CountingMode};
use sifli_hal::time::Hertz;
use sifli_hal::usart::{Config, Uart};
use embedded_io::Write;
use {defmt_rtt as _, panic_probe as _};

// PWM DMA 功能测试
// 
// 目的：验证 GPTIM2 Update DMA 是否能正常工作
// 测试方法：使用 DMA 自动改变 PWM 占空比

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());
    
    // UART 调试
    let mut config = Config::default();
    config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, config).unwrap();
    
    // 启用 RGB LED 电源
    sifli_hal::pac::PMUC.peri_ldo().modify(|w| {
        w.set_en_vdd33_ldo3(true);
        w.set_vdd33_ldo3_pd(false);
    });
    
    let _ = writeln!(usart, "\r\n=== PWM DMA Test ===\n");
    
    let clocks = sifli_hal::rcc::clocks();
    let _ = writeln!(usart, "GPTIM2 Clock: {} Hz", clocks.clk_peri_div2.to_hertz().unwrap().0);
    
    // 创建慢速 PWM 便于观察（10Hz，容易用 LED 看到）
    let mut pwm = SimplePwm::new(
        p.GPTIM2,
        Some(PwmPin::new(p.PA32)),
        None, None, None,
        Hertz::hz(10),  // 10Hz，周期 100ms
        CountingMode::EdgeAlignedUp,
    );
    
    let max = pwm.max_duty_cycle();
    let _ = writeln!(usart, "PWM: freq=10Hz, max_duty={}", max);
    
    // 准备 DMA 数据：渐变占空比
    // 10 个值，每个值输出一个 PWM 周期（100ms）
    // 总时长：10 × 100ms = 1 秒
    let dma_data: [u16; 10] = [
        0,              // 0%
        max / 10,       // 10%
        max * 2 / 10,   // 20%
        max * 3 / 10,   // 30%
        max * 4 / 10,   // 40%
        max * 5 / 10,   // 50%
        max * 6 / 10,   // 60%
        max * 7 / 10,   // 70%
        max * 8 / 10,   // 80%
        max * 9 / 10,   // 90%
    ];
    
    let _ = writeln!(usart, "DMA buffer:");
    for (i, &duty) in dma_data.iter().enumerate() {
        let _ = writeln!(usart, "  [{}]: duty={} ({}%)", i, duty, duty * 100 / max);
    }
    
    let _ = writeln!(usart, "\nStarting DMA transfer...");
    let _ = writeln!(usart, "Expected: LED should fade in over 1 second (10 steps)\n");
    
    // 检查 DMA 配置前的状态
    let dier_before = sifli_hal::pac::GPTIM2.dier().read();
    let _ = writeln!(usart, "GPTIM2.DIER before: UDE={}", dier_before.ude());
    
    // 🎯 测试 DMA！（只能调用一次）
    let start = embassy_time::Instant::now();
    
    pwm.waveform_up_blocking(
        p.DMAC1_CH1,
        Channel::Ch1,
        &dma_data
    );
    
    let elapsed_ms = start.elapsed().as_millis();
    
    let _ = writeln!(usart, "DMA transfer completed in {} ms", elapsed_ms);
    let _ = writeln!(usart, "Expected: ~1000 ms (10 updates × 100ms)");
    
    // 检查 DMA 后的状态
    let dier_after = sifli_hal::pac::GPTIM2.dier().read();
    let ccr_final = sifli_hal::pac::GPTIM2.ccr(0).read().ccr();
    let _ = writeln!(usart, "\nGPTIM2 status after DMA:");
    let _ = writeln!(usart, "  DIER.UDE: {}", dier_after.ude());
    let _ = writeln!(usart, "  CCR1: {} (should be last value: {})", ccr_final, dma_data[9]);
    
    // 验证结果
    if elapsed_ms >= 900 && elapsed_ms <= 1100 {
        let _ = writeln!(usart, "\n✅ DMA timing CORRECT! ({} ms ≈ 1000 ms)", elapsed_ms);
        let _ = writeln!(usart, "   DMA hardware is working properly!");
    } else {
        let _ = writeln!(usart, "\n❌ DMA timing WRONG! ({} ms vs 1000 ms)", elapsed_ms);
        let _ = writeln!(usart, "   Something is not configured correctly.");
    }
    
    if ccr_final == dma_data[9] {
        let _ = writeln!(usart, "✅ CCR value CORRECT! DMA updated the register.");
    } else {
        let _ = writeln!(usart, "❌ CCR value WRONG! ({} vs {})", ccr_final, dma_data[9]);
    }
    
    let _ = writeln!(usart, "\n=== Test Complete ===");
    let _ = writeln!(usart, "If both checks passed, DMA is ready for WS2812!");
    let _ = writeln!(usart, "Next step: Implement reborrow to allow repeated DMA calls.\n");
    
    // 保持 PWM 输出最后的占空比
    let _ = writeln!(usart, "LED should stay at 90% brightness...");
    
    loop {
        Timer::after_secs(1).await;
    }
}

