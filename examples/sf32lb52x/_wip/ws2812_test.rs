#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Timer;
use sifli_hal::timer::{SimplePwm, CountingMode};
use sifli_hal::time::Hertz;
use sifli_hal::usart::{Config, Uart};
use embedded_io::Write;
use {defmt_rtt as _, panic_probe as _};

// WS2812 验证程序 - 测试单一颜色
// 用于排查时序和颜色编码问题

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());
    
    // 初始化 UART
    let mut config = Config::default();
    config.baudrate = 1000000;
    let mut usart = Uart::new_blocking(p.USART1, p.PA18, p.PA19, config).unwrap();
    
    // 启用 RGB LED 电源
    sifli_hal::pac::PMUC.peri_ldo().modify(|w| {
        w.set_en_vdd33_ldo3(true);
        w.set_vdd33_ldo3_pd(false);
    });
    cortex_m::asm::delay(1000);
    
    // 配置 PA32 pinmux
    sifli_hal::pac::HPSYS_PINMUX.pad_pa0_38(32).modify(|w| {
        w.set_fsel(5);
        w.set_pe(false);
    });
    
    // 启用 PA32 输出
    sifli_hal::pac::HPSYS_GPIO.doesr1().write_value(
        sifli_hal::pac::hpsys_gpio::regs::Doesr1(1 << 0)
    );
    
    // 配置 GPTIM2 Pin Routing
    sifli_hal::pac::HPSYS_CFG.gptim2_pinr().modify(|w| {
        w.set_ch1_pin(32);
    });
    
    let _ = writeln!(usart, "\r\n=== WS2812 Verification Test ===");
    
    // 获取时钟
    let clocks = sifli_hal::rcc::clocks();
    let sysclk = clocks.sysclk.to_hertz().unwrap().0;
    let gptim2_clk = clocks.clk_peri_div2.to_hertz().unwrap().0;
    
    let _ = writeln!(usart, "SYSCLK: {} Hz", sysclk);
    let _ = writeln!(usart, "GPTIM2 Clock: {} Hz", gptim2_clk);
    
    // 创建 PWM
    let mut pwm = SimplePwm::new(
        p.GPTIM2,
        Hertz::khz(800),
        CountingMode::EdgeAlignedUp,
    );
    
    let max = pwm.max_duty_cycle();
    let bit0 = max * 32 / 100;
    let bit1 = max * 64 / 100;
    
    let _ = writeln!(usart, "PWM: max={}, bit0={}, bit1={}", max, bit0, bit1);
    
    // 计算延迟
    let delay_cycles = (sysclk / 1_000_000) * 125 / 100;  // 1.25us
    let _ = writeln!(usart, "Delay cycles: {} (for 1.25us)", delay_cycles);
    
    // ⚠️ 警告：软件延迟不精确！
    let _ = writeln!(usart, "WARNING: Software delay is imprecise!");
    let _ = writeln!(usart, "         Actual timing may vary due to:");
    let _ = writeln!(usart, "         - set_duty_cycle() execution time");
    let _ = writeln!(usart, "         - Pipeline delays");
    let _ = writeln!(usart, "         - Cache/memory latency");
    let _ = writeln!(usart, "Recommendation: Use oscilloscope to measure actual timing\n");
    
    let mut ch1 = pwm.ch1();
    ch1.enable();
    
    // 测试序列
    let test_cases = [
        ("BLACK (all 0)", [0u8, 0, 0]),      // 应该关闭
        ("RED (R=FF)", [255, 0, 0]),         // 应该是红色
        ("GREEN (G=FF)", [0, 255, 0]),       // 应该是绿色
        ("BLUE (B=FF)", [0, 0, 255]),        // 应该是蓝色
        ("CYAN (GB=FF)", [0, 255, 255]),     // 青色
        ("MAGENTA (RB=FF)", [255, 0, 255]),  // 紫色
        ("YELLOW (RG=FF)", [255, 255, 0]),   // 黄色
        ("WHITE (RGB=FF)", [255, 255, 255]), // 白色
        ("DIM RED (R=10)", [16, 0, 0]),      // 暗红色
    ];
    
    for (name, rgb) in &test_cases {
        let [r, g, b] = rgb;
        
        let _ = writeln!(usart, "Testing: {} (R={}, G={}, B={})", name, r, g, b);
        
        // 编码为 WS2812 GRB 格式
        let mut ws2812_data = [bit0; 25];
        
        // Green (bits 0-7) - MSB first
        for i in 0..8 {
            ws2812_data[i] = if (g & (0x80 >> i)) != 0 { bit1 } else { bit0 };
        }
        
        // Red (bits 8-15)
        for i in 0..8 {
            ws2812_data[8 + i] = if (r & (0x80 >> i)) != 0 { bit1 } else { bit0 };
        }
        
        // Blue (bits 16-23)
        for i in 0..8 {
            ws2812_data[16 + i] = if (b & (0x80 >> i)) != 0 { bit1 } else { bit0 };
        }
        
        ws2812_data[24] = 0;  // Reset
        
        // 打印前几个 bit 用于验证编码
        let _ = write!(usart, "  GRB bits: ");
        for i in 0..8 {
            let _ = write!(usart, "{}", if ws2812_data[i] == bit1 { '1' } else { '0' });
        }
        let _ = write!(usart, " ");
        for i in 8..16 {
            let _ = write!(usart, "{}", if ws2812_data[i] == bit1 { '1' } else { '0' });
        }
        let _ = write!(usart, " ");
        for i in 16..24 {
            let _ = write!(usart, "{}", if ws2812_data[i] == bit1 { '1' } else { '0' });
        }
        let _ = writeln!(usart, "");
        
        // 发送数据（禁用中断确保时序）
        cortex_m::interrupt::free(|_| {
            for &duty in &ws2812_data {
                ch1.set_duty_cycle(duty);
                cortex_m::asm::delay(delay_cycles as u32);
            }
        });
        
        // Reset
        ch1.set_duty_cycle(0);
        Timer::after_micros(80).await;  // 增加到 80us 确保 reset
        
        let _ = writeln!(usart, "  Sent. Waiting 3 seconds...\n");
        
        // 保持 3 秒观察效果
        Timer::after_millis(3000).await;
    }
    
    let _ = writeln!(usart, "\nTest complete. Looping last color (WHITE)...");
    
    // 持续发送白色
    loop {
        let mut ws2812_data = [bit1; 25];  // 全1 = 白色
        ws2812_data[24] = 0;
        
        cortex_m::interrupt::free(|_| {
            for &duty in &ws2812_data {
                ch1.set_duty_cycle(duty);
                cortex_m::asm::delay(delay_cycles as u32);
            }
        });
        
        ch1.set_duty_cycle(0);
        Timer::after_micros(80).await;
        Timer::after_millis(50).await;  // 20Hz 刷新
    }
}

