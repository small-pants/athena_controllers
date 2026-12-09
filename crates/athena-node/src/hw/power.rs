//! The power state this node acts on, for every task (SPEC.md, Power
//! states). PWR sets its own; other nodes echo PWR's heartbeat, or PARKED
//! when it's stale (`crate::power::PowerTracker`).
//!
//! Tasks wait on changes with `receiver()`. Sleep isn't implemented yet:
//! [`enter_parked`] is the hook where it will go (see SPEC.md, Open
//! questions, "Wake on CAN traffic").

use core::cell::RefCell;

use athena_can::{Node, PowerState};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::{Receiver, Watch};

use crate::power::PowerTracker;

/// Up to 8 tasks can wait on power-state changes.
pub const MAX_RECEIVERS: usize = 8;

pub static POWER_STATE: Watch<CriticalSectionRawMutex, PowerState, MAX_RECEIVERS> = Watch::new();

static TRACKER: Mutex<CriticalSectionRawMutex, RefCell<PowerTracker>> =
    Mutex::new(RefCell::new(PowerTracker::new(Node::Unknown)));

pub(crate) fn init(node: Node) {
    TRACKER.lock(|t| *t.borrow_mut() = PowerTracker::new(node));
}

/// Wait for power-state changes: `receiver()?.changed().await`.
pub fn receiver() -> Option<Receiver<'static, CriticalSectionRawMutex, PowerState, MAX_RECEIVERS>> {
    POWER_STATE.receiver()
}

/// The power state to act on now (also published on `POWER_STATE` each
/// heartbeat).
pub fn state() -> PowerState {
    current(super::now_ms()).0
}

/// On PWR: the power state its logic decided. Ignored on other nodes.
pub fn set_own(state: PowerState) {
    TRACKER.lock(|t| t.borrow_mut().set_own(state));
}

pub(crate) fn pwr_heartbeat(state: PowerState, now: u64) {
    TRACKER.lock(|t| t.borrow_mut().pwr_heartbeat(state, now));
}

/// (state to act on, whether PWR's heartbeat is fresh)
pub(crate) fn current(now: u64) -> (PowerState, bool) {
    TRACKER.lock(|t| {
        let t = t.borrow();
        (t.current(now), t.pwr_fresh(now))
    })
}

/// Called when the node's power state becomes PARKED.
///
/// This is where the node will go to sleep below 1 mA (SPEC.md, Power
/// states). Not implemented: how to wake is still open (the ESP32-C6
/// can't wake from deep sleep on TWAI; see SPEC.md, Open questions). For
/// now the node stays awake and only logs.
pub fn enter_parked() {
    defmt::info!("power state PARKED: sleep not implemented yet, staying awake");
}
