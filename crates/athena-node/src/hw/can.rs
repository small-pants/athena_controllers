//! The CAN task: TWAI at 500 kbit/s.
//!
//! - RX: every frame is decoded with athena-can and published on [`RX`]
//!   (any task can subscribe), and its arrival time goes into a freshness
//!   table any task can query ([`is_fresh`]).
//! - TX: [`send`] queues a frame. The queue is bounded; when full it drops
//!   the oldest periodic frame, never an event frame
//!   (`crate::txqueue`), and counts drops.
//! - Bus-off: the controller is restarted automatically, the bus-off is
//!   counted, and `FaultCode::CAN_BUS_OFF` is raised until a frame goes
//!   out again.

use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use athena_can::{AnyMessage, Frame, Node};
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pubsub::{PubSubChannel, Subscriber};
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer, with_timeout};
use embedded_can::{Frame as _, Id};
use esp_hal::Async;
use esp_hal::twai::{EspTwaiError, EspTwaiFrame, StandardId, Twai, TwaiConfiguration};

use super::supervisor::Checkin;
use super::{faults, now_ms, power};
use crate::faults::FaultCode;
use crate::freshness::FreshnessTable;
use crate::txqueue::{Kind, Pushed, TxQueue};

/// Messages buffered per subscriber before the oldest is lost to it.
pub const RX_DEPTH: usize = 16;
pub const MAX_SUBSCRIBERS: usize = 8;
pub const TX_DEPTH: usize = 16;

/// How long one frame may wait for the bus (arbitration, retries) before
/// it's given up. A frame takes about 0.25 ms at 500 kbit/s.
const TX_TIMEOUT_MS: u64 = 10;
/// Wake at least this often, to check in and notice bus-off.
const IDLE_WAKE_MS: u64 = 50;
/// Wait after a bus-off restart before trying again.
const RECOVERY_PAUSE_MS: u64 = 100;

pub type RxChannel =
    PubSubChannel<CriticalSectionRawMutex, AnyMessage, RX_DEPTH, MAX_SUBSCRIBERS, 1>;
pub type RxSubscriber =
    Subscriber<'static, CriticalSectionRawMutex, AnyMessage, RX_DEPTH, MAX_SUBSCRIBERS, 1>;

/// Every decoded frame from the bus.
pub static RX: RxChannel = PubSubChannel::new();

static FRESHNESS: Mutex<CriticalSectionRawMutex, RefCell<FreshnessTable>> =
    Mutex::new(RefCell::new(FreshnessTable::new()));
static TX_QUEUE: Mutex<CriticalSectionRawMutex, RefCell<TxQueue<TX_DEPTH>>> =
    Mutex::new(RefCell::new(TxQueue::new()));
static TX_READY: Signal<CriticalSectionRawMutex, ()> = Signal::new();

static BUS_OFF_COUNT: AtomicU32 = AtomicU32::new(0);
static TX_FAILED_COUNT: AtomicU32 = AtomicU32::new(0);
static RX_ERROR_COUNT: AtomicU32 = AtomicU32::new(0);

/// A new subscriber to every decoded frame, or `None` if all
/// `MAX_SUBSCRIBERS` are taken.
pub fn subscribe() -> Option<RxSubscriber> {
    RX.subscriber().ok()
}

/// Whether the message with this ID has been received and isn't stale.
pub fn is_fresh(id: u16) -> bool {
    FRESHNESS.lock(|t| t.borrow().is_fresh(id, now_ms()))
}

/// Milliseconds since this message last arrived, if it ever has.
pub fn age_ms(id: u16) -> Option<u64> {
    FRESHNESS.lock(|t| t.borrow().age(id, now_ms()))
}

/// Queue a frame to send. Periodic frames may be dropped when the queue is
/// full; event frames never are (if the queue is full of events the frame
/// is refused and `CAN_TX_OVERFLOW` raised).
pub fn send(frame: Frame, kind: Kind) {
    match TX_QUEUE.lock(|q| q.borrow_mut().push(frame, kind)) {
        Pushed::Queued => {}
        Pushed::DroppedOldestPeriodic | Pushed::DroppedNewPeriodic => {
            defmt::debug!("CAN TX queue full: dropped a periodic frame")
        }
        Pushed::RefusedEvent => faults::raise(FaultCode::CAN_TX_OVERFLOW),
    }
    TX_READY.signal(());
}

#[derive(Clone, Copy, Debug, defmt::Format)]
pub struct Stats {
    pub bus_off: u32,
    pub tx_failed: u32,
    pub rx_errors: u32,
    pub tx_dropped_periodic: u32,
    pub tx_refused_events: u32,
}

pub fn stats() -> Stats {
    let (dropped, refused) = TX_QUEUE.lock(|q| {
        let q = q.borrow();
        (q.dropped_periodic, q.refused_events)
    });
    Stats {
        bus_off: BUS_OFF_COUNT.load(Ordering::Relaxed),
        tx_failed: TX_FAILED_COUNT.load(Ordering::Relaxed),
        rx_errors: RX_ERROR_COUNT.load(Ordering::Relaxed),
        tx_dropped_periodic: dropped,
        tx_refused_events: refused,
    }
}

fn received(frame: &EspTwaiFrame) {
    if frame.is_remote_frame() {
        return;
    }
    let Id::Standard(id) = frame.id() else { return };
    let id = id.as_raw();
    let now = now_ms();
    FRESHNESS.lock(|t| t.borrow_mut().seen(id, now));
    match athena_can::decode(id, frame.data()) {
        Ok(msg) => {
            if let AnyMessage::Heartbeat(hb) = &msg
                && hb.node == Node::Pwr
            {
                power::pwr_heartbeat(hb.power_state, now);
            }
            RX.immediate_publisher().publish_immediate(msg);
        }
        Err(_) => {
            RX_ERROR_COUNT.fetch_add(1, Ordering::Relaxed);
            defmt::debug!("CAN: undecodable frame {=u16:#x}", id);
        }
    }
}

/// Send everything queued. Returns false if the bus is off.
async fn transmit_queued(twai: &mut Twai<'static, Async>) -> bool {
    let mut warned = false;
    while let Some(frame) = TX_QUEUE.lock(|q| q.borrow_mut().pop()) {
        let Some(f) = StandardId::new(frame.id).and_then(|id| EspTwaiFrame::new(id, frame.bytes()))
        else {
            continue;
        };
        match with_timeout(
            Duration::from_millis(TX_TIMEOUT_MS),
            twai.transmit_async(&f),
        )
        .await
        {
            Ok(Ok(())) => {
                if faults::is_active(FaultCode::CAN_BUS_OFF) {
                    faults::clear(FaultCode::CAN_BUS_OFF);
                }
            }
            Ok(Err(EspTwaiError::BusOff)) => return false,
            // No ACK (alone on the bus) or lost arbitration for too long:
            // the frame is dropped (dropping the future aborts it).
            Ok(Err(_)) | Err(_) => {
                TX_FAILED_COUNT.fetch_add(1, Ordering::Relaxed);
                if !warned {
                    defmt::debug!("CAN: transmit failed or timed out (no ACK?)");
                    warned = true;
                }
            }
        }
    }
    true
}

#[embassy_executor::task]
pub async fn can_task(config: TwaiConfiguration<'static, Async>, checkin: Checkin) {
    let mut twai = config.start();
    loop {
        checkin.check_in();
        if twai.is_bus_off() || !transmit_queued(&mut twai).await {
            let n = BUS_OFF_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
            defmt::warn!("CAN: bus-off (#{}), restarting the controller", n);
            faults::raise(FaultCode::CAN_BUS_OFF);
            twai = twai.stop().start();
            Timer::after_millis(RECOVERY_PAUSE_MS).await;
            continue;
        }
        match select(
            twai.receive_async(),
            select(TX_READY.wait(), Timer::after_millis(IDLE_WAKE_MS)),
        )
        .await
        {
            Either::First(Ok(frame)) => received(&frame),
            Either::First(Err(EspTwaiError::BusOff)) => {}
            Either::First(Err(_)) => {
                RX_ERROR_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            Either::Second(_) => {}
        }
    }
}
