//! The hardware watchdog (TIMG1 MWDT, 1 s), fed only by the supervisor task
//! and only while every registered task has checked in within its own
//! deadline. A stuck task means no feed, and the chip resets with reset
//! reason "watchdog". If a task hogs the CPU, the supervisor itself can't
//! run, with the same result. Never fed from an interrupt or a timer
//! callback.

use core::cell::RefCell;

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::Timer;
use esp_hal::peripherals::TIMG1;
use esp_hal::time::Duration;
use esp_hal::timer::timg::{MwdtStage, Wdt};

use super::{faults, now_ms};
use crate::faults::FaultCode;
use crate::supervisor::{Supervisor, TaskId};

pub const WATCHDOG_TIMEOUT_MS: u64 = 1_000;
/// How often the supervisor checks deadlines and feeds.
const CHECK_EVERY_MS: u64 = 200;

static SUPERVISOR: Mutex<CriticalSectionRawMutex, RefCell<Supervisor<12>>> =
    Mutex::new(RefCell::new(Supervisor::new()));

/// A registered task's handle for checking in.
#[derive(Clone, Copy, Debug)]
pub struct Checkin(Option<TaskId>);

impl Checkin {
    /// Call at least once per deadline.
    pub fn check_in(&self) {
        if let Some(id) = self.0 {
            SUPERVISOR.lock(|s| s.borrow_mut().check_in(id, now_ms()));
        }
    }
}

/// Register a task that will check in at least every `deadline_ms`. Do it
/// before spawning the task. If the supervisor is full the task isn't
/// watched; that's logged as an error (raise the capacity).
pub fn register(name: &'static str, deadline_ms: u64) -> Checkin {
    let id = SUPERVISOR.lock(|s| s.borrow_mut().register(name, deadline_ms, now_ms()));
    if id.is_none() {
        defmt::error!("supervisor full: task {} is not watched", name);
    }
    Checkin(id)
}

#[embassy_executor::task]
pub async fn watchdog_task(mut wdt: Wdt<TIMG1<'static>>) {
    wdt.set_timeout(
        MwdtStage::Stage0,
        Duration::from_millis(WATCHDOG_TIMEOUT_MS),
    );
    wdt.enable();
    let mut reported = false;
    loop {
        match SUPERVISOR.lock(|s| s.borrow().check(now_ms())) {
            Ok(()) => {
                wdt.feed();
                reported = false;
            }
            Err(name) => {
                if !reported {
                    defmt::error!(
                        "task {} missed its deadline: not feeding the watchdog",
                        name
                    );
                    faults::raise(FaultCode::TASK_STUCK);
                    reported = true;
                }
            }
        }
        Timer::after_millis(CHECK_EVERY_MS).await;
    }
}
