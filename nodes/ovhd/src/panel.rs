//! The node's logic (`athena_logic::ovhd::Ovhd`), shared by the tasks, plus
//! the CAN receive and transmit tasks.

use core::cell::RefCell;

use athena_logic::ovhd::{HvacSelection, Ovhd};
use athena_node::hw::settings::SettingsStore;
use athena_node::hw::supervisor::Checkin;
use athena_node::hw::{can, now_ms, power};
use athena_node::txqueue::Kind;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, Ticker, with_timeout};

use crate::setting;

static PANEL: Mutex<CriticalSectionRawMutex, RefCell<Option<Ovhd>>> =
    Mutex::new(RefCell::new(None));

pub fn init(panel: Ovhd) {
    PANEL.lock(|p| *p.borrow_mut() = Some(panel));
}

/// Run `f` on the logic; `None` before `init`.
pub fn with<R>(f: impl FnOnce(&mut Ovhd) -> R) -> Option<R> {
    PANEL.lock(|p| p.borrow_mut().as_mut().map(f))
}

/// Every decoded frame into the logic.
#[embassy_executor::task]
pub async fn can_rx_task(checkin: Checkin) {
    let Some(mut rx) = can::subscribe() else {
        defmt::error!("no CAN subscriber slot left for OVHD");
        return;
    };
    loop {
        checkin.check_in();
        if let Ok(msg) = with_timeout(Duration::from_millis(500), rx.next_message_pure()).await {
            let now = now_ms();
            with(|p| p.received(&msg, now));
        }
    }
}

/// OVHD_SWITCHES, OVHD_ANALOG and HVAC_CMD when due (polled every 10 ms),
/// and the climate selection to flash after a change.
#[embassy_executor::task]
pub async fn tx_task(mut settings: SettingsStore<{ setting::COUNT }>, checkin: Checkin) {
    let mut ticker = Ticker::every(Duration::from_millis(10));
    let mut tick: u32 = 0;
    loop {
        checkin.check_in();
        let now = now_ms();
        let state = power::state();
        let frames = with(|p| {
            p.set_power_state(state);
            p.frames_due(now)
        });
        for frame in frames.into_iter().flatten().flatten() {
            can::send(frame, Kind::Periodic);
        }
        tick = tick.wrapping_add(1);
        if tick.is_multiple_of(100) {
            if let Some(selection) = with(|p| p.take_unsaved_hvac()).flatten() {
                store(&mut settings, &selection);
            }
            // Rate-limited inside: at most one write per setting per 10 s.
            settings.flush().await;
        }
        ticker.next().await;
    }
}

fn store(settings: &mut SettingsStore<{ setting::COUNT }>, s: &HvacSelection) {
    let results = [
        settings.set(setting::SET_TEMPERATURE, s.set_fahrenheit),
        settings.set(setting::HVAC_FLAGS, s.flags() as i32),
    ];
    if results.iter().any(|r| r.is_err()) {
        defmt::warn!("couldn't store the climate selection");
    }
}
