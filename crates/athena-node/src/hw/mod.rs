//! The ESP32-C6 side: esp-hal drivers and Embassy tasks around the pure
//! modules. Every node calls [`start`] once at boot.

use athena_can::{Node, ResetReason};
use embassy_executor::Spawner;
use esp_hal::gpio::interconnect::{PeripheralInput, PeripheralOutput};
use esp_hal::peripherals::{TIMG1, TWAI0};
use esp_hal::timer::timg::TimerGroup;
use esp_hal::twai::{BaudRate, TwaiConfiguration, TwaiMode};

pub mod can;
pub mod faults;
pub mod heartbeat;
pub mod power;
pub mod reset;
pub mod settings;
pub mod supervisor;

/// Milliseconds since boot, the time base for every pure module.
pub fn now_ms() -> u64 {
    embassy_time::Instant::now().as_millis()
}

#[derive(Clone, Copy, Debug)]
pub struct NodeConfig {
    /// Node id: HEARTBEAT goes out on 0x700 + id (CAN appendix, Node ids).
    /// Usually `Node::X.id()`; any 1-15 works for test nodes.
    pub node_id: u8,
    /// From the node crate's `CARGO_PKG_VERSION_MAJOR` / `_MINOR` (see
    /// `athena_node::version_part`).
    pub fw_major: u8,
    pub fw_minor: u8,
}

impl NodeConfig {
    /// The node's role, `Node::Unknown` for an id athena-can doesn't name.
    pub fn role(&self) -> Node {
        Node::from_raw(self.node_id as u64)
    }

    /// PWR decides the power state itself; everyone else echoes it.
    pub fn is_pwr(&self) -> bool {
        self.role() == Node::Pwr
    }
}

/// The node's pins and peripherals for the shared plumbing.
pub struct Board<RX, TX> {
    pub twai: TWAI0<'static>,
    /// From the transceiver's RXD.
    pub can_rx: RX,
    /// To the transceiver's TXD.
    pub can_tx: TX,
    /// TIMG1's watchdog is the supervisor's; TIMG0 is left for esp-rtos.
    pub timg1: TIMG1<'static>,
}

/// Start the CAN task (500 kbit/s), the heartbeat task (every 100 ms) and
/// the watchdog supervisor (1 s). Returns the reset reason, which the
/// heartbeat reports until the next reset.
pub fn start<RX, TX>(spawner: &Spawner, config: NodeConfig, board: Board<RX, TX>) -> ResetReason
where
    RX: PeripheralInput<'static>,
    TX: PeripheralOutput<'static>,
{
    let reset_reason = reset::take_reset_reason();
    defmt::info!(
        "node {} ({}) firmware {}.{} starting; last reset: {}",
        config.node_id,
        config.role().name(),
        config.fw_major,
        config.fw_minor,
        label(ResetReason::VALUES, reset_reason.raw())
    );
    power::init(config.role());

    let twai = TwaiConfiguration::new(
        board.twai,
        board.can_rx,
        board.can_tx,
        BaudRate::B500K,
        TwaiMode::Normal,
    )
    .into_async();
    let wdt = TimerGroup::new(board.timg1).wdt;

    let can_checkin = supervisor::register("can", 500);
    let hb_checkin = supervisor::register("heartbeat", 500);
    spawn(spawner, "can", can::can_task(twai, can_checkin));
    spawn(
        spawner,
        "heartbeat",
        heartbeat::heartbeat_task(config, reset_reason, hb_checkin),
    );
    spawn(spawner, "watchdog", supervisor::watchdog_task(wdt));
    reset_reason
}

/// The wire label of an athena-can enum value, for logs.
pub fn label(values: &'static [(u64, &'static str)], raw: u64) -> &'static str {
    values
        .iter()
        .find(|(r, _)| *r == raw)
        .map_or("?", |(_, l)| *l)
}

/// Spawn a task, logging (not panicking) if the executor refuses.
pub fn spawn<S>(spawner: &Spawner, name: &str, token: embassy_executor::SpawnToken<S>) {
    if let Err(e) = spawner.spawn(token) {
        defmt::error!("couldn't start task {}: {}", name, e);
    }
}
