//! HEARTBEAT every 100 ms (CAN appendix, 0x700 + node id): node id, the
//! power state the node is acting on, last reset reason, uptime, firmware
//! version and active fault count. Also publishes power-state changes and,
//! on nodes other than PWR, raises a fault while PWR's heartbeat is stale.

use athena_can::heartbeat::{self, Heartbeat};
use athena_can::{Frame, ResetReason, ids};
use embassy_time::{Duration, Ticker};

use super::supervisor::Checkin;
use super::{NodeConfig, can, faults, now_ms, power};
use crate::faults::FaultCode;
use crate::txqueue::Kind;

/// After boot, how long to wait for PWR's first heartbeat before calling
/// it stale.
const PWR_GRACE_MS: u64 = 1_000;

/// The heartbeat on 0x700 + `node_id`, with that id in byte 0 (so test
/// nodes with ids athena-can doesn't name still send a proper heartbeat).
fn heartbeat_frame(hb: &Heartbeat, node_id: u8) -> Frame {
    let mut f = hb.encode();
    f.id = ids::HEARTBEAT_BASE + node_id as u16;
    heartbeat::NODE_ID.put_u(&mut f.data, node_id as u64);
    f
}

#[embassy_executor::task]
pub async fn heartbeat_task(config: NodeConfig, reset_reason: ResetReason, checkin: Checkin) {
    let mut ticker = Ticker::every(Duration::from_millis(100));
    let sender = power::POWER_STATE.sender();
    let mut last = None;
    loop {
        let now = now_ms();
        let (state, pwr_fresh) = power::current(now);
        if !config.is_pwr() && now >= PWR_GRACE_MS {
            faults::set(FaultCode::PWR_HEARTBEAT_STALE, !pwr_fresh);
        }
        if last != Some(state) {
            defmt::info!(
                "power state {}",
                super::label(athena_can::PowerState::VALUES, state.raw())
            );
            sender.send(state);
            if state == athena_can::PowerState::Parked {
                power::enter_parked();
            }
            last = Some(state);
        }
        let hb = Heartbeat {
            node: config.role(),
            power_state: state,
            reset_reason,
            uptime_s: (now / 1000).min(u32::MAX as u64) as u32,
            fw_major: config.fw_major,
            fw_minor: config.fw_minor,
            fault_count: faults::count(),
        };
        can::send(heartbeat_frame(&hb, config.node_id), Kind::Periodic);
        checkin.check_in();
        ticker.next().await;
    }
}
