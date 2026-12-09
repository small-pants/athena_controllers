//! The node's fault registry, shared by every task. Each change is logged.

use core::cell::RefCell;

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;

use crate::faults::{Change, FaultCode, FaultRegistry};

/// Room for 16 distinct active faults; more still count in HEARTBEAT.
static FAULTS: Mutex<CriticalSectionRawMutex, RefCell<FaultRegistry<16>>> =
    Mutex::new(RefCell::new(FaultRegistry::new()));

fn log(change: Change, code: FaultCode) {
    match change {
        Change::Raised => defmt::warn!("fault raised: {=u16:#x} {}", code.0, code.name()),
        Change::Cleared => defmt::info!("fault cleared: {=u16:#x} {}", code.0, code.name()),
        Change::Full => defmt::error!(
            "fault {=u16:#x} {}: registry full, counted only",
            code.0,
            code.name()
        ),
        Change::Unchanged => {}
    }
}

pub fn raise(code: FaultCode) {
    let change = FAULTS.lock(|f| f.borrow_mut().raise(code));
    log(change, code);
}

pub fn clear(code: FaultCode) {
    let change = FAULTS.lock(|f| f.borrow_mut().clear(code));
    log(change, code);
}

pub fn set(code: FaultCode, active: bool) {
    let change = FAULTS.lock(|f| f.borrow_mut().set(code, active));
    log(change, code);
}

pub fn is_active(code: FaultCode) -> bool {
    FAULTS.lock(|f| f.borrow().is_active(code))
}

/// For HEARTBEAT.
pub fn count() -> u8 {
    FAULTS.lock(|f| f.borrow().count())
}
