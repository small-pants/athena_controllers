//! In-process bus: every endpoint on a hub receives what the others send.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};

use super::Bus;
use crate::frame::CanFrame;

/// Each endpoint's id and the sender that feeds its receive queue.
type Ports = Vec<(usize, Sender<CanFrame>)>;

#[derive(Clone, Default)]
pub struct MemHub {
    ports: Arc<Mutex<Ports>>,
}

impl MemHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// A new node on the bus. It doesn't receive its own frames, like a
    /// real CAN controller.
    pub fn endpoint(&self) -> MemBus {
        self.join(false)
    }

    /// An endpoint that also receives its own frames (`--bus mem`).
    pub fn loopback(&self) -> MemBus {
        self.join(true)
    }

    fn join(&self, loopback: bool) -> MemBus {
        let (tx, rx) = mpsc::channel();
        let mut ports = self.ports.lock().unwrap_or_else(|e| e.into_inner());
        let id = ports.len();
        ports.push((id, tx));
        MemBus {
            id,
            loopback,
            rx,
            hub: self.clone(),
        }
    }
}

pub struct MemBus {
    id: usize,
    loopback: bool,
    rx: Receiver<CanFrame>,
    hub: MemHub,
}

impl Bus for MemBus {
    fn send(&mut self, frame: &CanFrame) -> Result<()> {
        let ports = self
            .hub
            .ports
            .lock()
            .map_err(|_| anyhow!("mem bus poisoned"))?;
        for (id, tx) in ports.iter() {
            if *id != self.id || self.loopback {
                // A dropped endpoint is a node that left the bus.
                let _ = tx.send(*frame);
            }
        }
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<CanFrame>> {
        if timeout.is_zero() {
            return match self.rx.try_recv() {
                Ok(f) => Ok(Some(f)),
                Err(TryRecvError::Empty) => Ok(None),
                Err(TryRecvError::Disconnected) => Err(anyhow!("mem bus closed")),
            };
        }
        match self.rx.recv_timeout(timeout) {
            Ok(f) => Ok(Some(f)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(anyhow!("mem bus closed")),
        }
    }

    fn iface(&self) -> &str {
        "mem"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_hear_each_other_not_themselves() {
        let hub = MemHub::new();
        let mut a = hub.endpoint();
        let mut b = hub.endpoint();
        let f = CanFrame::new(0x123, &[1, 2]);
        a.send(&f).unwrap();
        assert_eq!(b.recv(Duration::ZERO).unwrap(), Some(f));
        assert_eq!(a.recv(Duration::ZERO).unwrap(), None);
    }

    #[test]
    fn loopback_hears_itself() {
        let mut a = MemHub::new().loopback();
        let f = CanFrame::new(0x123, &[]);
        a.send(&f).unwrap();
        assert_eq!(a.recv(Duration::from_millis(1)).unwrap(), Some(f));
    }
}
