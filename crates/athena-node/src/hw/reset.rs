//! Reset reason and the panic handler.
//!
//! The panic handler writes a flag to RTC fast memory (kept across resets,
//! lost on power-off), logs the panic and resets the chip. At the next boot
//! `take_reset_reason` combines the chip's reset cause with that flag
//! (`crate::reset::classify`: a panic wins over the reset that followed).

use athena_can::ResetReason;
use esp_hal::ram;
use esp_hal::rtc_cntl::SocResetReason;

use crate::reset::{HwReset, PANIC_MAGIC, classify, panic_flag_set};

/// Zeroed by esp-hal on the first boot after power-on, then left alone
/// across resets.
#[ram(unstable(rtc_fast, persistent))]
static mut PANIC_FLAG: u32 = 0;

/// Read the reset cause and the panic flag, and clear the flag so the next
/// reset starts fresh. Call once at boot (`hw::start` does).
pub fn take_reset_reason() -> ResetReason {
    // SAFETY: called once at boot, before any task runs or anything else
    // touches the flag.
    let raw = unsafe {
        let p = core::ptr::addr_of_mut!(PANIC_FLAG);
        let raw = p.read_volatile();
        p.write_volatile(0);
        raw
    };
    let hw = match esp_hal::system::reset_reason() {
        // On the C6 a reset from the EN pin, a chip-level brownout and a
        // super-watchdog reset all report as ChipPowerOn.
        Some(SocResetReason::ChipPowerOn) => HwReset::PowerOn,
        Some(SocResetReason::SysBrownOut) => HwReset::Brownout,
        Some(
            SocResetReason::CoreMwdt0
            | SocResetReason::CoreMwdt1
            | SocResetReason::Cpu0Mwdt0
            | SocResetReason::Cpu0Mwdt1
            | SocResetReason::CoreRtcWdt
            | SocResetReason::Cpu0RtcWdt
            | SocResetReason::SysRtcWdt
            | SocResetReason::SysSuperWdt,
        ) => HwReset::Watchdog,
        Some(SocResetReason::CoreSw | SocResetReason::Cpu0Sw) => HwReset::Software,
        Some(SocResetReason::CoreDeepSleep) => HwReset::DeepSleepWake,
        // Debugger, USB, SDIO, eFuse CRC, or unreadable.
        _ => HwReset::Unknown,
    };
    classify(hw, panic_flag_set(raw))
}

/// Log, record the panic for the next heartbeat, reset.
#[cfg(feature = "panic-handler")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // SAFETY: single core, and in the panic handler nothing else runs.
    unsafe { core::ptr::addr_of_mut!(PANIC_FLAG).write_volatile(PANIC_MAGIC) };
    defmt::error!("panic: {}", defmt::Display2Format(info));
    // Give a debugger a moment to read the log before the reset.
    let start = esp_hal::time::Instant::now();
    while start.elapsed() < esp_hal::time::Duration::from_millis(100) {}
    esp_hal::system::software_reset()
}
