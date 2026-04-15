#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Instant, Duration};
use sifli_hal::timer::{SimplePwm, CountingMode};
use sifli_hal::time::Hertz;
use sifli_hal::usart::{Config, Uart};
use embedded_io::Write;
use {defmt_rtt as _, panic_probe as _};

// Timer 工作验证程序
// 目的：验证 GPTIM2 的实际工作频率和 Update 事件

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());
    
    let mut config = Config::default();
    config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, config).unwrap();
    
    let _ = writeln!(usart, "\r\n=== GPTIM2 Frequency Verification ===\n");
    
    let clocks = sifli_hal::rcc::clocks();
    let _ = writeln!(usart, "SYSCLK: {} Hz", clocks.sysclk.to_hertz().unwrap().0);
    let _ = writeln!(usart, "GPTIM2 Clock: {} Hz\n", clocks.clk_peri_div2.to_hertz().unwrap().0);
    
    // 创建低频 PWM 便于计数
    let test_freq_hz = 1000;  // 1kHz，容易验证
    let mut pwm = SimplePwm::new(
        p.GPTIM2,
        Hertz::hz(test_freq_hz),
        CountingMode::EdgeAlignedUp,
    );
    
    let arr = sifli_hal::pac::GPTIM2.arr().read().arr();
    let psc = sifli_hal::pac::GPTIM2.psc().read().psc();
    
    let _ = writeln!(usart, "Test 1: {} Hz PWM", test_freq_hz);
    let _ = writeln!(usart, "  PSC = {}", psc);
    let _ = writeln!(usart, "  ARR = {}", arr);
    let _ = writeln!(usart, "  Expected freq = 24,000,000 / ({} + 1) / ({} + 1) = {} Hz", 
        psc, arr, 24_000_000 / ((psc as u32 + 1) * (arr as u32 + 1)));
    
    let gptim2 = sifli_hal::pac::GPTIM2;
    
    // 启用通道并设置初始占空比（直接操作寄存器）
    gptim2.ccr(0).write(|w| w.set_ccr(pwm.max_duty_cycle() / 2));
    gptim2.ccer().modify(|w| w.set_cce(0, true));
    
    // 测试：计数 Update 标志触发次数
    let _ = writeln!(usart, "\nCounting Timer Update events...");
    
    // 清除 Update 标志
    gptim2.sr().modify(|w| w.set_uif(false));
    
    let start = Instant::now();
    let mut count = 0u32;
    
    // 计数 1 秒（不在 interrupt::free 中）
    while start.elapsed() < Duration::from_secs(1) {
        if gptim2.sr().read().uif() {
            count += 1;
            gptim2.sr().modify(|w| w.set_uif(false));  // 清除标志
        }
    }
    
    let _ = writeln!(usart, "  Counted {} updates in 1 second", count);
    let _ = writeln!(usart, "  Expected: {} updates", test_freq_hz);
    if count > 0 {
        let error_pct = ((count as i32 - test_freq_hz as i32).abs() as u32 * 100) / test_freq_hz;
        let _ = writeln!(usart, "  Error: {}%", error_pct);
    }
    
    // 测试 800kHz（WS2812 频率）
    let _ = writeln!(usart, "\nTest 2: 800 kHz PWM (WS2812 frequency)");
    pwm.set_frequency(Hertz::khz(800));
    
    let arr = sifli_hal::pac::GPTIM2.arr().read().arr();
    let psc = sifli_hal::pac::GPTIM2.psc().read().psc();
    
    let _ = writeln!(usart, "  PSC = {}", psc);
    let _ = writeln!(usart, "  ARR = {}", arr);
    let _ = writeln!(usart, "  Calculated freq = {} Hz", 24_000_000 / ((psc as u32 + 1) * (arr as u32 + 1)));
    
    // 清除标志
    gptim2.sr().modify(|w| w.set_uif(false));
    
    let start = Instant::now();
    let mut count = 0u32;
    
    // 计数 100ms（800kHz 太快，1秒会溢出）
    while start.elapsed() < Duration::from_millis(100) {
        if gptim2.sr().read().uif() {
            count += 1;
            gptim2.sr().modify(|w| w.set_uif(false));
        }
    }
    
    let _ = writeln!(usart, "  Counted {} updates in 100ms", count);
    let _ = writeln!(usart, "  Expected: {} updates (80000 for 800kHz)", 80_000);
    let _ = writeln!(usart, "  Measured freq: {} kHz", count * 10);
    
    // 测试：等待 Update 的方式发送数据
    let _ = writeln!(usart, "\nTest 3: Synchronized bit transmission");
    let _ = writeln!(usart, "  Testing if we can sync to Update event...\n");
    
    let max = pwm.max_duty_cycle();
    let bit0 = max * 32 / 100;
    let bit1 = max * 64 / 100;
    
    // 测试发送一个简单的序列
    let test_pattern = [bit1, bit0, bit1, bit0, bit1, bit0, bit1, bit0];  // 10101010
    
    let _ = writeln!(usart, "Sending test pattern (10101010) using Update sync:");
    
    let start_ticks = embassy_time::Instant::now().as_ticks();
    
    // 发送测试数据（使用 Update 同步）
    for &duty in &test_pattern {
        // 设置占空比（直接写寄存器）
        gptim2.ccr(0).write(|w| w.set_ccr(duty));
        
        // 等待 Timer Update 事件（精确同步到PWM周期）
        gptim2.sr().modify(|w| w.set_uif(false));  // 清除标志
        while !gptim2.sr().read().uif() {}          // 等待下一个周期
    }
    
    let end_ticks = embassy_time::Instant::now().as_ticks();
    let elapsed_us = (end_ticks - start_ticks) / 1000;
    let _ = writeln!(usart, "  Sent {} bits in {} us", test_pattern.len(), elapsed_us);
    let _ = writeln!(usart, "  Expected: {} us (8 bits × 1.25us)", test_pattern.len() * 125 / 100);
    let _ = writeln!(usart, "  Time per bit: {} us", elapsed_us / test_pattern.len() as u64);
    
    let _ = writeln!(usart, "\n=== Verification Complete ===");
    let _ = writeln!(usart, "If timing is correct, we can use Update event sync for WS2812!");
    
    loop {
        embassy_time::Timer::after_secs(1).await;
    }
}

