//! Reading the panel: the four MCP23017s (on their shared interrupt line,
//! and every 20 ms so a missed interrupt can't lose a change), the TEMP
//! encoder (PCNT) and its push, and the three pots (ADC1).

use athena_io::mcp23017::{ALL_OPEN, Mcp23017, Ports};
use athena_node::hw::supervisor::Checkin;
use athena_node::hw::{faults, now_ms};
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_futures::select::select;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::Timer;
use esp_hal::Async;
use esp_hal::analog::adc::{Adc, AdcPin};
use esp_hal::gpio::Input;
use esp_hal::i2c::master::I2c;
use esp_hal::pcnt::unit::Unit;
use esp_hal::peripherals::{ADC1, GPIO0, GPIO1, GPIO2};

use crate::board::{
    self, ENCODER_CLOCKWISE_POSITIVE, ENCODER_COUNTS_PER_DETENT, EXPANDER_ADDRESSES, EXPANDER_COUNT,
};
use crate::{faults as codes, panel};

pub type I2cBus = I2cDevice<'static, CriticalSectionRawMutex, I2c<'static, Async>>;

/// Poll at least this often.
const POLL_MS: u64 = 20;
/// Minimum time between reads, so an interrupt line stuck low can't hog
/// the CPU.
const MIN_GAP_MS: u64 = 2;
/// Clear the PCNT counter well before it reaches its ±32767 range.
const COUNTER_CLEAR_AT: i16 = 10_000;

pub struct Hardware {
    /// All four expanders' INT, wired-OR, active low.
    pub expander_interrupt: Input<'static>,
    pub encoder_unit: Unit<'static, 0>,
    /// Kept so the encoder pins stay configured as inputs.
    pub _encoder_a: Input<'static>,
    pub _encoder_b: Input<'static>,
    pub encoder_push: Input<'static>,
    pub adc: Adc<'static, ADC1<'static>, Async>,
    pub panel_pot: AdcPin<GPIO0<'static>, ADC1<'static>>,
    pub flood_pot: AdcPin<GPIO1<'static>, ADC1<'static>>,
    pub map_pot: AdcPin<GPIO2<'static>, ADC1<'static>>,
}

/// Turns PCNT counts into whole detents, keeping the remainder.
struct Encoder {
    last: i16,
    remainder: i32,
}

impl Encoder {
    fn detents(&mut self, unit: &Unit<'static, 0>) -> i32 {
        let value = unit.value();
        let mut counts = value.wrapping_sub(self.last) as i32;
        self.last = value;
        if value.unsigned_abs() > COUNTER_CLEAR_AT as u16 {
            unit.clear();
            self.last = 0;
        }
        if !ENCODER_CLOCKWISE_POSITIVE {
            counts = -counts;
        }
        self.remainder += counts;
        let detents = self.remainder / ENCODER_COUNTS_PER_DETENT;
        self.remainder -= detents * ENCODER_COUNTS_PER_DETENT;
        detents
    }
}

#[embassy_executor::task]
pub async fn inputs_task(mut i2c: I2cBus, mut hw: Hardware, checkin: Checkin) {
    let expanders = EXPANDER_ADDRESSES.map(Mcp23017::new);
    let mut ready = [false; EXPANDER_COUNT];
    let mut encoder = Encoder {
        last: hw.encoder_unit.value(),
        remainder: 0,
    };
    loop {
        checkin.check_in();
        let mut ports: [Ports; EXPANDER_COUNT] = [ALL_OPEN; EXPANDER_COUNT];
        for (i, e) in expanders.iter().enumerate() {
            if !ready[i] {
                ready[i] = e.init(&mut i2c).await.is_ok();
            }
            let read = if ready[i] {
                e.read(&mut i2c).await.ok()
            } else {
                None
            };
            ready[i] = read.is_some();
            faults::set(codes::EXPANDER[i], read.is_none());
            ports[i] = read.unwrap_or(ALL_OPEN);
        }
        let contacts = board::contacts(&ports, hw.encoder_push.is_low());
        let detents = encoder.detents(&hw.encoder_unit);
        let pots = [
            hw.adc.read_oneshot(&mut hw.panel_pot).await,
            hw.adc.read_oneshot(&mut hw.flood_pot).await,
            hw.adc.read_oneshot(&mut hw.map_pot).await,
        ];
        let now = now_ms();
        panel::with(|p| {
            p.contacts(&contacts, now);
            if detents != 0 {
                p.turn(detents);
            }
            p.pots(pots.map(Some));
        });
        Timer::after_millis(MIN_GAP_MS).await;
        select(
            hw.expander_interrupt.wait_for_low(),
            Timer::after_millis(POLL_MS - MIN_GAP_MS),
        )
        .await;
    }
}
