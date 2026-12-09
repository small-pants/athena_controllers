//! Multi-position selectors read as one contact per position (CAN appendix,
//! "3-position selector (2 bits) ... 3 = between positions or invalid";
//! "5-position rotary (3 bits) ... 7 = between positions or invalid").
//!
//! Exactly one closed contact is a position. None closed, or more than one,
//! is "between positions". The reading is debounced like a switch, so the
//! moment of travel between two detents (all contacts open for a few ms)
//! never shows; a selector left between detents, or a broken contact, does.

use crate::debounce::{Debounced, SWITCH_DEBOUNCE_MS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    /// Position index, 0-based, in the order the contacts are given.
    At(u8),
    /// No contact or more than one closed, for longer than the debounce.
    Between,
}

impl Position {
    /// The wire value: the position, or `invalid` (the field's all-ones
    /// value) when between positions.
    pub fn raw(self, invalid: u8) -> u8 {
        match self {
            Position::At(i) => i,
            Position::Between => invalid,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Selector<const N: usize> {
    debounce: Debounced<Position>,
}

impl<const N: usize> Default for Selector<N> {
    fn default() -> Self {
        Self::new(SWITCH_DEBOUNCE_MS)
    }
}

impl<const N: usize> Selector<N> {
    pub const fn new(debounce_ms: u32) -> Self {
        Self {
            debounce: Debounced::new(debounce_ms),
        }
    }

    /// The undebounced reading of the contacts.
    pub fn read(contacts: [bool; N]) -> Position {
        let mut closed = contacts.iter().enumerate().filter(|(_, c)| **c);
        match (closed.next(), closed.next()) {
            (Some((i, _)), None) => Position::At(i as u8),
            _ => Position::Between,
        }
    }

    /// Feed the contacts read at `now`; `None` until the first steady
    /// reading.
    pub fn update(&mut self, contacts: [bool; N], now: u64) -> Option<Position> {
        self.debounce.update(Self::read(contacts), now)
    }

    pub fn get(&self) -> Option<Position> {
        self.debounce.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_closed_contact_is_a_position() {
        assert_eq!(Selector::<3>::read([false, true, false]), Position::At(1));
        assert_eq!(
            Selector::<5>::read([false, false, false, false, true]),
            Position::At(4)
        );
    }

    #[test]
    fn three_position_selector_3_is_between_positions_or_invalid() {
        let mut s = Selector::<3>::default();
        s.update([false, false, false], 0);
        let p = s.update([false, false, false], 20).unwrap();
        assert_eq!(p, Position::Between);
        assert_eq!(p.raw(3), 3);
    }

    #[test]
    fn five_position_rotary_7_is_between_positions_or_invalid() {
        let mut s = Selector::<5>::default();
        s.update([true, true, false, false, false], 0);
        let p = s.update([true, true, false, false, false], 20).unwrap();
        assert_eq!(p, Position::Between);
        assert_eq!(p.raw(7), 7);
    }

    #[test]
    fn travel_between_detents_shorter_than_the_debounce_never_shows() {
        let mut s = Selector::<3>::default();
        s.update([true, false, false], 0);
        assert_eq!(s.update([true, false, false], 20), Some(Position::At(0)));
        // Moving to position 1: 8 ms with nothing closed.
        assert_eq!(s.update([false, false, false], 30), Some(Position::At(0)));
        assert_eq!(s.update([false, true, false], 38), Some(Position::At(0)));
        assert_eq!(s.update([false, true, false], 58), Some(Position::At(1)));
    }

    #[test]
    fn no_position_until_the_first_steady_reading() {
        let mut s = Selector::<3>::default();
        assert_eq!(s.update([false, true, false], 0), None);
        assert_eq!(s.get(), None);
    }
}
