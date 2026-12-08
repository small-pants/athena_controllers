//! When each simulated message is due. Pure: time is passed in as ms.
//!
//! - Periodic messages go out at start, then every period. The phase is
//!   kept: an on-change send in between doesn't move the next periodic one.
//! - Messages sent "on change" also go out at the next poll after a field
//!   changes.
//! - A silenced message isn't sent at all until resumed; resuming sends it
//!   at once and restarts its period from then.

use athena_can::{MessageDef, Period};

#[derive(Clone, Debug)]
struct Entry {
    period_ms: Option<u64>,
    on_change: bool,
    next_due: u64,
    changed: bool,
    silenced: bool,
}

#[derive(Clone, Debug)]
pub struct Scheduler {
    entries: Vec<Entry>,
}

impl Scheduler {
    /// One entry per message, in the order given; everything is due at
    /// `start`.
    pub fn new(defs: &[&MessageDef], start: u64) -> Self {
        let entries = defs
            .iter()
            .map(|d| {
                let (period_ms, on_change) = match d.period {
                    Period::Every(p) => (Some(p as u64), false),
                    Period::EveryAndOnChange(p) => (Some(p as u64), true),
                    Period::OnChange => (None, true),
                };
                Entry {
                    period_ms,
                    on_change,
                    next_due: start,
                    changed: false,
                    silenced: false,
                }
            })
            .collect();
        Self { entries }
    }

    /// A field of message `i` changed value.
    pub fn changed(&mut self, i: usize) {
        if self.entries[i].on_change {
            self.entries[i].changed = true;
        }
    }

    pub fn silence(&mut self, i: usize) {
        self.entries[i].silenced = true;
    }

    pub fn resume(&mut self, i: usize, now: u64) {
        let e = &mut self.entries[i];
        if e.silenced {
            e.silenced = false;
            e.next_due = now;
            e.changed = false;
        }
    }

    pub fn is_silenced(&self, i: usize) -> bool {
        self.entries[i].silenced
    }

    /// The messages to send now, each once.
    pub fn due(&mut self, now: u64) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, e) in self.entries.iter_mut().enumerate() {
            if e.silenced {
                continue;
            }
            let mut send = std::mem::take(&mut e.changed);
            if let Some(p) = e.period_ms
                && now >= e.next_due
            {
                send = true;
                e.next_due += p;
                if e.next_due <= now {
                    // Fell behind (a stalled host): skip, don't burst.
                    e.next_due = now + p;
                }
            }
            if send {
                out.push(i);
            }
        }
        out
    }

    /// The earliest time anything is due, for sleeping until then.
    pub fn next_due(&self) -> Option<u64> {
        self.entries
            .iter()
            .filter(|e| !e.silenced)
            .map(|e| {
                if e.changed {
                    0
                } else {
                    e.period_ms.map_or(u64::MAX, |_| e.next_due)
                }
            })
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use athena_can::{ids, message_def};

    fn defs() -> Vec<&'static MessageDef> {
        vec![
            message_def(ids::HVAC_CMD).unwrap(), // 100 ms + on change
            message_def(ids::HEARTBEAT_BASE + 3).unwrap(), // 100 ms
            message_def(ids::DISP_EVENTS).unwrap(), // on change only
        ]
    }

    /// Times message `i` is sent while polling every ms in [from, to).
    fn sends(s: &mut Scheduler, i: usize, from: u64, to: u64) -> Vec<u64> {
        (from..to).filter(|&t| s.due(t).contains(&i)).collect()
    }

    #[test]
    fn periodic_messages_keep_their_rate() {
        let mut s = Scheduler::new(&defs(), 0);
        assert_eq!(sends(&mut s, 1, 0, 450), vec![0, 100, 200, 300, 400]);
    }

    #[test]
    fn on_change_sends_at_once_without_moving_the_period() {
        let mut s = Scheduler::new(&defs(), 0);
        assert_eq!(sends(&mut s, 0, 0, 130), vec![0, 100]);
        s.changed(0);
        assert_eq!(s.due(130), vec![0]);
        assert_eq!(sends(&mut s, 0, 131, 310), vec![200, 300]);
    }

    #[test]
    fn periodic_only_ignores_changes() {
        let mut s = Scheduler::new(&defs(), 0);
        s.due(0);
        s.changed(1);
        assert!(!s.due(50).contains(&1));
    }

    #[test]
    fn on_change_only_messages_wait_for_a_change() {
        let mut s = Scheduler::new(&defs(), 0);
        assert!(sends(&mut s, 2, 0, 1000).is_empty());
        s.changed(2);
        assert_eq!(sends(&mut s, 2, 1000, 2000), vec![1000]);
    }

    #[test]
    fn silence_and_resume() {
        let mut s = Scheduler::new(&defs(), 0);
        assert_eq!(sends(&mut s, 0, 0, 150), vec![0, 100]);
        s.silence(0);
        s.changed(0);
        assert!(sends(&mut s, 0, 150, 1000).is_empty());
        s.resume(0, 1037);
        assert_eq!(sends(&mut s, 0, 1037, 1250), vec![1037, 1137, 1237]);
    }

    #[test]
    fn falling_behind_skips_rather_than_bursts() {
        let mut s = Scheduler::new(&defs(), 0);
        s.due(0);
        assert!(s.due(1000).contains(&1));
        assert!(!s.due(1001).contains(&1));
        assert!(s.due(1100).contains(&1));
    }

    #[test]
    fn next_due_is_the_earliest() {
        let mut s = Scheduler::new(&defs(), 0);
        s.due(0);
        assert_eq!(s.next_due(), Some(100));
        s.changed(2);
        assert_eq!(s.next_due(), Some(0));
    }
}
