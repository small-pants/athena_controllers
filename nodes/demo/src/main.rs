//! Demo node: athena-node on an ESP32-C6 devkit with an SN65HVD230 CAN
//! transceiver. Node id 15 (unused on the Athena bus).
//!
//! - Sends HEARTBEAT 0x70F every 100 ms.
//! - Logs every decoded frame.
//! - Raises PWR_HEARTBEAT_STALE while PWR's heartbeat is missing or stale.
//! - Counts its boots in the settings partition.
//! - Feature `hang`: after 10 s a task stops checking in; the watchdog
//!   resets the chip and the next heartbeat says "watchdog".
//! - Feature `panic`: after 10 s it panics; the next heartbeat says "panic".
//!
//! Pins: GPIO6 TWAI TX → transceiver D, GPIO7 TWAI RX ← transceiver R (as
//! athena_hvac).

#![no_std]
#![no_main]
#![deny(clippy::mem_forget, clippy::large_stack_frames)]

use athena_can::AnyMessage;
use athena_node::hw::{self, Board, NodeConfig, settings::SettingsStore, supervisor};
use athena_node::settings::SettingDef;
use embassy_executor::Spawner;
use embassy_time::Timer;
use esp_hal::clock::CpuClock;
use esp_hal::interrupt::software::SoftwareInterruptControl;
use esp_hal::timer::timg::TimerGroup;

use defmt_rtt as _;

esp_bootloader_esp_idf::esp_app_desc!();

/// Not a real Athena node: 15 is unused, so the demo can share the bus.
const DEMO_NODE_ID: u8 = 15;

static SETTINGS: [SettingDef; 1] = [SettingDef {
    key: 1,
    name: "boot count",
    default: 0,
    min: 0,
    max: i32::MAX,
}];
const BOOT_COUNT: u8 = 1;

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    let sw_int = SoftwareInterruptControl::new(peripherals.SW_INTERRUPT);
    esp_rtos::start(timg0.timer0, sw_int.software_interrupt0);

    let config = NodeConfig {
        node_id: DEMO_NODE_ID,
        fw_major: athena_node::version_part(env!("CARGO_PKG_VERSION_MAJOR")),
        fw_minor: athena_node::version_part(env!("CARGO_PKG_VERSION_MINOR")),
    };
    hw::start(
        &spawner,
        config,
        Board {
            twai: peripherals.TWAI0,
            can_rx: peripherals.GPIO7,
            can_tx: peripherals.GPIO6,
            timg1: peripherals.TIMG1,
        },
    );

    let mut settings = SettingsStore::<1>::open(peripherals.FLASH, &SETTINGS).await;
    let boots = settings.get(BOOT_COUNT).unwrap_or(0).saturating_add(1);
    defmt::info!("boot number {}", boots);
    if settings.set(BOOT_COUNT, boots).is_err() {
        defmt::warn!("boot count out of range");
    }
    settings.flush().await;

    hw::spawn(
        &spawner,
        "log",
        log_task(supervisor::register("log", 1_000)),
    );
    hw::spawn(
        &spawner,
        "misbehave",
        misbehave_task(supervisor::register("misbehave", 500)),
    );
}

/// Log every decoded frame.
#[embassy_executor::task]
async fn log_task(checkin: supervisor::Checkin) {
    let Some(mut rx) = hw::can::subscribe() else {
        defmt::error!("no CAN subscriber slot left");
        return;
    };
    loop {
        checkin.check_in();
        // Wake at least every 500 ms to check in, even on a quiet bus.
        let wait = embassy_time::Duration::from_millis(500);
        if let Ok(msg) = embassy_time::with_timeout(wait, rx.next_message_pure()).await {
            log_message(&msg);
        }
    }
}

fn log_message(msg: &AnyMessage) {
    match msg {
        AnyMessage::Heartbeat(hb) => defmt::info!(
            "HEARTBEAT {} power {} reset {} up {}s faults {}",
            hb.node.name(),
            hw::label(athena_can::PowerState::VALUES, hb.power_state.raw()),
            hw::label(athena_can::ResetReason::VALUES, hb.reset_reason.raw()),
            hb.uptime_s,
            hb.fault_count
        ),
        other => defmt::info!("{}", defmt::Debug2Format(other)),
    }
}

/// Checks in normally; with feature `hang` it stops after 10 s, with
/// feature `panic` it panics after 10 s.
#[embassy_executor::task]
async fn misbehave_task(checkin: supervisor::Checkin) {
    let start = hw::now_ms();
    loop {
        checkin.check_in();
        Timer::after_millis(100).await;
        if hw::now_ms() - start >= 10_000 {
            if cfg!(feature = "hang") {
                defmt::warn!("demo: hanging this task (feature hang); expect a watchdog reset");
                loop {
                    // Still yields to the executor, so only the supervisor
                    // can notice: this task stops checking in.
                    Timer::after_millis(1_000).await;
                }
            }
            if cfg!(feature = "panic") {
                defmt::warn!("demo: panicking (feature panic)");
                #[allow(clippy::panic)]
                {
                    panic!("deliberate demo panic");
                }
            }
        }
    }
}
