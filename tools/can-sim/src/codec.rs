//! Encoding and decoding any Athena message from its signal descriptions.
//!
//! can-sim works field by field (a scenario sets `off = true`), so it packs
//! frames through athena-can's `Signal` tables rather than the typed
//! structs. Tests check this gives the same bytes as athena-can's own
//! encoders.

use athena_can::{DecodeError, MessageDef, Mux};

use crate::frame::CanFrame;

/// The multiplexer values a multiplexed message defines, in order; empty
/// for a plain message.
pub fn mux_values(def: &MessageDef) -> Vec<u8> {
    let mut v: Vec<u8> = def
        .signals
        .iter()
        .filter_map(|s| match s.mux {
            Mux::Muxed(m) => Some(m),
            _ => None,
        })
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Pack one frame from raw values (one per signal, in `def.signals` order).
/// For a multiplexed message, `mux` picks which frame: its multiplexer is
/// set to that value and only that group's signals are packed.
pub fn encode(def: &MessageDef, raw: &[u64], mux: Option<u8>) -> CanFrame {
    let mut data = [0u8; 8];
    for (sig, &r) in def.signals.iter().zip(raw) {
        match (sig.mux, mux) {
            (Mux::Plain, _) => sig.put_raw(&mut data, r),
            (Mux::Multiplexor, Some(m)) => sig.put_raw(&mut data, m as u64),
            (Mux::Muxed(v), Some(m)) if v == m => sig.put_raw(&mut data, r),
            _ => {}
        }
    }
    CanFrame::new(def.id, &data[..def.dlc])
}

/// Every frame one period of this message consists of: one for a plain
/// message, one per multiplexer value (sent back to back) otherwise.
pub fn encode_all(def: &MessageDef, raw: &[u64]) -> Vec<CanFrame> {
    let muxes = mux_values(def);
    if muxes.is_empty() {
        vec![encode(def, raw, None)]
    } else {
        muxes
            .into_iter()
            .map(|m| encode(def, raw, Some(m)))
            .collect()
    }
}

/// The (signal index, raw value) pairs present in this frame. A multiplexed
/// frame carries the multiplexer, the plain signals and its group only.
pub fn decode(def: &MessageDef, data: &[u8]) -> Result<Vec<(usize, u64)>, DecodeError> {
    def.check_len(data)?;
    let mux = def
        .signals
        .iter()
        .find(|s| s.mux == Mux::Multiplexor)
        .map(|s| s.get_raw(data) as u8);
    if let Some(m) = mux
        && !mux_values(def).contains(&m)
    {
        return Err(DecodeError::BadMux(m));
    }
    Ok(def
        .signals
        .iter()
        .enumerate()
        .filter(|(_, s)| match s.mux {
            Mux::Plain | Mux::Multiplexor => true,
            Mux::Muxed(v) => Some(v) == mux,
        })
        .map(|(i, s)| (i, s.get_raw(data)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use athena_can::{MESSAGES, message_def};

    /// Re-encoding the decoded fields of a typed athena-can frame must give
    /// back the same bytes, for every message.
    fn assert_round_trip(frame: athena_can::Frame) {
        let def = message_def(frame.id).unwrap();
        let fields = decode(def, frame.bytes()).unwrap();
        let mut raw = vec![0u64; def.signals.len()];
        for (i, r) in &fields {
            raw[*i] = *r;
        }
        let mux = def
            .signals
            .iter()
            .position(|s| s.mux == Mux::Multiplexor)
            .map(|i| raw[i] as u8);
        assert_eq!(
            encode(def, &raw, mux).bytes(),
            frame.bytes(),
            "{}",
            def.name
        );
    }

    #[test]
    fn matches_athena_can_golden_frames() {
        // The same frames as athena-can's tests/golden.rs.
        let golden: &[(u16, &[u8])] = &[
            (0x100, &[0xB5, 0x04, 0x52, 0x73, 0x56, 0xC2, 0xC1, 0x44]),
            (0x100, &[0x38, 0xFF, 0xFF, 0x0F, 0x19, 0xFF, 0x07, 0x00]),
            (0x400, &[0x34, 0x08, 0x66, 0x30]),
            (0x300, &[0x81, 0, 0, 0, 0, 0, 0x70, 0x40]),
            (0x200, &[0x21, 0x21, 0x20, 0x00, 0xF5, 0x01]),
            (0x706, &[0x06, 0x0A, 0x10, 0x0E, 0x00, 0x01, 0x02, 0x00]),
        ];
        for (id, bytes) in golden {
            let mut f = athena_can::Frame::new(*id, bytes.len());
            f.data[..bytes.len()].copy_from_slice(bytes);
            assert_round_trip(f);
            // And athena-can's typed decoder accepts them.
            athena_can::decode(*id, bytes).unwrap();
        }
    }

    #[test]
    fn every_message_round_trips_with_every_bit_set() {
        for def in MESSAGES {
            for mux in mux_values(def).into_iter().map(Some).chain([None]) {
                let raw: Vec<u64> = def.signals.iter().map(|s| s.raw_max()).collect();
                if mux.is_none() && !mux_values(def).is_empty() {
                    continue;
                }
                let f = encode(def, &raw, mux);
                let back = decode(def, f.bytes()).unwrap();
                for (i, r) in back {
                    let s = &def.signals[i];
                    let want = match s.mux {
                        Mux::Multiplexor => mux.unwrap() as u64,
                        _ => s.raw_max(),
                    };
                    assert_eq!(r, want, "{}.{}", def.name, s.name);
                }
            }
        }
    }

    #[test]
    fn typed_hvac_cmd_matches_generic() {
        use athena_can::{Fan, hvac::HvacCmd};
        let cmd = HvacCmd {
            set_temp_cc: 2111,
            off: false,
            auto: true,
            ac: false,
            recirc: true,
            defrost: false,
            upper: false,
            lower: true,
            fan: Fan::Med,
            sequence: 9,
        };
        assert_round_trip(cmd.encode());
    }

    #[test]
    fn multiplexed_messages_send_every_group() {
        let def = crate::names::message("PWR_CURRENTS").unwrap();
        let raw = vec![0; def.signals.len()];
        let frames = encode_all(def, &raw);
        assert_eq!(frames.len(), 9);
        assert_eq!(frames[4].data[0], 4);
        assert_eq!(
            decode(def, &[9, 0, 0, 0, 0, 0, 0]),
            Err(DecodeError::BadMux(9))
        );
    }
}
