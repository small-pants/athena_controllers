//! Lamps and backlights through the PCA9685. Its OE line is held high (all
//! outputs off) from reset until the logic has valid inputs, and whenever
//! the driver stops answering.

use athena_io::pca9685::Pca9685;
use athena_node::hw::supervisor::Checkin;
use athena_node::hw::{faults, now_ms};
use embassy_time::{Delay, Duration, Ticker};
use esp_hal::gpio::Output;

use crate::board::{self, LAMP_DRIVER_ADDRESS, LAMP_PWM_FREQUENCY_HZ};
use crate::inputs::I2cBus;
use crate::{faults as codes, panel};

#[embassy_executor::task]
pub async fn lamps_task(mut i2c: I2cBus, mut output_enable: Output<'static>, checkin: Checkin) {
    let driver = Pca9685::new(LAMP_DRIVER_ADDRESS);
    let mut ready = false;
    let mut written = None;
    let mut ticker = Ticker::every(Duration::from_millis(20));
    loop {
        checkin.check_in();
        if !ready {
            ready = driver
                .init(&mut i2c, &mut Delay, LAMP_PWM_FREQUENCY_HZ)
                .await
                .is_ok();
            written = None;
            faults::set(codes::LAMP_DRIVER, !ready);
        }
        let now = now_ms();
        match panel::with(|p| p.lamps(now)).flatten() {
            Some(out) if ready => {
                let duty = board::lamp_duties(&out);
                if written != Some(duty) {
                    if driver.set_all(&mut i2c, &duty).await.is_ok() {
                        written = Some(duty);
                    } else {
                        ready = false;
                        faults::raise(codes::LAMP_DRIVER);
                    }
                }
            }
            _ => {}
        }
        // Outputs on only once a valid state has been written.
        if ready && written.is_some() {
            output_enable.set_low();
        } else {
            output_enable.set_high();
        }
        ticker.next().await;
    }
}
