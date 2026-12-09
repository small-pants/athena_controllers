//! PCA9685 16-channel 12-bit PWM driver, used for lamps and backlights.
//!
//! Outputs are totem-pole (to drive MOSFET gates) and start fully off. All
//! 16 channels are written in one transaction. Duty is 0-4096: 0 fully
//! off, 4096 fully on, anything between a 12-bit PWM.

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::I2c;

const MODE1: u8 = 0x00;
const MODE2: u8 = 0x01;
const LED0_ON_L: u8 = 0x06;
const ALL_LED_ON_L: u8 = 0xFA;
const PRE_SCALE: u8 = 0xFE;

const MODE1_RESTART: u8 = 0x80;
const MODE1_AUTO_INCREMENT: u8 = 0x20;
const MODE1_SLEEP: u8 = 0x10;
/// MODE2: totem-pole outputs.
const MODE2_OUTDRV: u8 = 0x04;
/// The full-on / full-off bit in LEDn_ON_H / LEDn_OFF_H.
const FULL: u8 = 0x10;

pub const CHANNELS: usize = 16;
/// Duty for fully on.
pub const DUTY_FULL: u16 = 4096;
/// Internal oscillator.
const OSCILLATOR_HZ: u32 = 25_000_000;

/// PRE_SCALE for a PWM frequency (datasheet 7.3.5), held to 3..=255
/// (about 1526 Hz down to 24 Hz).
pub const fn prescale(frequency_hz: u32) -> u8 {
    let f = if frequency_hz == 0 { 1 } else { frequency_hz };
    let d = 4096 * f;
    let p = (OSCILLATOR_HZ + d / 2) / d;
    let p = if p < 4 { 4 } else { p };
    if p > 256 { 255 } else { (p - 1) as u8 }
}

/// Brightness in permille (0-1000) to duty (0-4096), rounded.
pub const fn duty_from_permille(permille: u16) -> u16 {
    let p = if permille > 1000 { 1000 } else { permille } as u32;
    ((p * DUTY_FULL as u32 + 500) / 1000) as u16
}

/// LEDn_ON_L, ON_H, OFF_L, OFF_H for a duty.
pub const fn channel_registers(duty: u16) -> [u8; 4] {
    if duty == 0 {
        [0, 0, 0, FULL]
    } else if duty >= DUTY_FULL {
        [0, FULL, 0, 0]
    } else {
        [0, 0, (duty & 0xFF) as u8, (duty >> 8) as u8]
    }
}

pub struct Pca9685 {
    address: u8,
}

impl Pca9685 {
    /// `address` is 0x40-0x7F (A5..A0 strapping); not the all-call 0x70.
    pub const fn new(address: u8) -> Self {
        Self { address }
    }

    /// Set the PWM frequency, totem-pole outputs, every channel off, and
    /// start the oscillator.
    pub async fn init<I: I2c, D: DelayNs>(
        &self,
        i2c: &mut I,
        delay: &mut D,
        frequency_hz: u32,
    ) -> Result<(), I::Error> {
        // The prescaler can only be set while asleep.
        i2c.write(self.address, &[MODE1, MODE1_SLEEP | MODE1_AUTO_INCREMENT])
            .await?;
        i2c.write(self.address, &[PRE_SCALE, prescale(frequency_hz)])
            .await?;
        i2c.write(self.address, &[MODE2, MODE2_OUTDRV]).await?;
        i2c.write(self.address, &[ALL_LED_ON_L, 0, 0, 0, FULL])
            .await?;
        i2c.write(self.address, &[MODE1, MODE1_AUTO_INCREMENT])
            .await?;
        // Oscillator start-up.
        delay.delay_us(500).await;
        i2c.write(self.address, &[MODE1, MODE1_RESTART | MODE1_AUTO_INCREMENT])
            .await
    }

    /// Set all 16 channels (duty 0-4096) in one transaction.
    pub async fn set_all<I: I2c>(
        &self,
        i2c: &mut I,
        duty: &[u16; CHANNELS],
    ) -> Result<(), I::Error> {
        let mut buf = [0u8; 1 + 4 * CHANNELS];
        buf[0] = LED0_ON_L;
        for (chunk, d) in buf[1..].as_chunks_mut::<4>().0.iter_mut().zip(duty) {
            chunk.copy_from_slice(&channel_registers(*d));
        }
        i2c.write(self.address, &buf).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_i2c::FakeI2c;
    use embassy_futures::block_on;

    struct NoDelay;
    impl DelayNs for NoDelay {
        async fn delay_ns(&mut self, _ns: u32) {}
    }

    #[test]
    fn prescale_for_1_khz_and_the_limits() {
        // 25 MHz / (4096 × 6) = 1017 Hz.
        assert_eq!(prescale(1000), 5);
        assert_eq!(prescale(200), 30);
        assert_eq!(prescale(5000), 3);
        assert_eq!(prescale(1), 255);
    }

    #[test]
    fn duty_from_brightness_and_full_on_off_bits() {
        assert_eq!(duty_from_permille(0), 0);
        assert_eq!(duty_from_permille(250), 1024);
        assert_eq!(duty_from_permille(1000), 4096);
        assert_eq!(duty_from_permille(5000), 4096);
        assert_eq!(channel_registers(0), [0, 0, 0, 0x10]);
        assert_eq!(channel_registers(4096), [0, 0x10, 0, 0]);
        assert_eq!(channel_registers(1024), [0, 0, 0x00, 0x04]);
        assert_eq!(channel_registers(4095), [0, 0, 0xFF, 0x0F]);
    }

    #[test]
    fn init_sleeps_to_set_the_prescaler_and_starts_with_every_channel_off() {
        let mut bus = FakeI2c::default();
        block_on(Pca9685::new(0x40).init(&mut bus, &mut NoDelay, 1000)).unwrap();
        let w: Vec<Vec<u8>> = bus.writes.into_iter().map(|(_, b)| b).collect();
        assert_eq!(
            w,
            vec![
                vec![0x00, 0x30],
                vec![0xFE, 5],
                vec![0x01, 0x04],
                vec![0xFA, 0, 0, 0, 0x10],
                vec![0x00, 0x20],
                vec![0x00, 0xA0],
            ]
        );
    }

    #[test]
    fn set_all_writes_every_channel_in_one_transaction() {
        let mut bus = FakeI2c::default();
        let mut duty = [0u16; CHANNELS];
        duty[0] = 4096;
        duty[15] = 1024;
        block_on(Pca9685::new(0x40).set_all(&mut bus, &duty)).unwrap();
        assert_eq!(bus.writes.len(), 1);
        let (addr, bytes) = &bus.writes[0];
        assert_eq!((*addr, bytes.len(), bytes[0]), (0x40, 65, 0x06));
        assert_eq!(&bytes[1..5], &[0, 0x10, 0, 0]);
        assert_eq!(&bytes[5..9], &[0, 0, 0, 0x10]);
        assert_eq!(&bytes[61..65], &[0, 0, 0x00, 0x04]);
    }
}
