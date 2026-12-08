//! Linux SocketCAN: candleLight adapters (gs_usb driver, appear as can0)
//! and virtual vcan interfaces. The bitrate is set on the interface, not
//! here: `sudo ip link set can0 up type can bitrate 500000`.

use std::io::ErrorKind;
use std::time::Duration;

use anyhow::{Context, Result};
use socketcan::{
    CanFrame as SockFrame, CanSocket, EmbeddedFrame, ExtendedId, Id, Socket, StandardId,
};

use super::{BITRATE, Bus};
use crate::frame::CanFrame;

pub struct SocketCan {
    sock: CanSocket,
    iface: String,
}

impl SocketCan {
    pub fn open(iface: &str) -> Result<Self> {
        let sock = CanSocket::open(iface).with_context(|| {
            format!(
                "can't open CAN interface {iface}. Is the adapter plugged in and the interface up?\n  \
                 sudo ip link set {iface} up type can bitrate {BITRATE}\n  \
                 (for a virtual bus: sudo modprobe vcan && sudo ip link add dev {iface} type vcan && sudo ip link set {iface} up)"
            )
        })?;
        Ok(Self {
            sock,
            iface: iface.into(),
        })
    }
}

impl Bus for SocketCan {
    fn send(&mut self, f: &CanFrame) -> Result<()> {
        let id: Id = if f.extended {
            ExtendedId::new(f.id).context("bad extended ID")?.into()
        } else {
            StandardId::new(f.id as u16)
                .context("bad standard ID")?
                .into()
        };
        let frame = SockFrame::new(id, f.bytes()).context("bad frame")?;
        self.sock
            .write_frame(&frame)
            .with_context(|| format!("sending on {} (bus off or interface down?)", self.iface))
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<CanFrame>> {
        let timeout = timeout.max(Duration::from_micros(100));
        match self.sock.read_frame_timeout(timeout) {
            Ok(SockFrame::Data(d)) => {
                let (id, extended) = match d.id() {
                    Id::Standard(s) => (s.as_raw() as u32, false),
                    Id::Extended(e) => (e.as_raw(), true),
                };
                let mut data = [0u8; 8];
                let bytes = d.data();
                data[..bytes.len()].copy_from_slice(bytes);
                Ok(Some(CanFrame {
                    id,
                    extended,
                    len: bytes.len() as u8,
                    data,
                }))
            }
            // Remote and error frames aren't part of the Athena protocol.
            Ok(_) => Ok(None),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(e).with_context(|| format!("reading from {}", self.iface)),
        }
    }

    fn iface(&self) -> &str {
        &self.iface
    }
}
