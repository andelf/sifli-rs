#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_time::Timer;
use sifli_hal::timer::{SimplePwm, CountingMode};
use sifli_hal::time::Hertz;
use {defmt_rtt as _, panic_probe as _};

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = sifli_hal::init(Default::default());
    
    info!("Starting PWM basic test");
    
    // Create PWM at 1 kHz on GPTIM2
    let mut pwm = SimplePwm::new(
        p.GPTIM2,
        Hertz::hz(1000),
        CountingMode::EdgeAlignedUp,
    );
    
    let max = pwm.max_duty_cycle();
    info!("Max duty cycle: {}", max);
    
    // Get channel 1 and enable it
    let mut ch1 = pwm.ch1();
    ch1.enable();
    
    info!("PWM breathing effect - fade in/out");
    
    loop {
        // Fade in (0% -> 100%)
        for duty in 0..=max {
            ch1.set_duty_cycle(duty);
            Timer::after_millis(2).await;
        }
        
        // Fade out (100% -> 0%)
        for duty in (0..=max).rev() {
            ch1.set_duty_cycle(duty);
            Timer::after_millis(2).await;
        }
    }
}

