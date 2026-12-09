//! Task deadlines for the watchdog supervisor (SPEC.md, Coding rules:
//! "Every node runs a hardware watchdog (about 1 s) fed only from the main
//! loop").
//!
//! Each task registers with its own deadline and checks in at least that
//! often. The watchdog is fed only while every task is on time, so one
//! stuck task means no feed, and the hardware resets the chip.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskId(pub u8);

#[derive(Clone, Copy, Debug)]
struct Task {
    name: &'static str,
    deadline_ms: u64,
    last: u64,
}

#[derive(Debug)]
pub struct Supervisor<const N: usize> {
    tasks: heapless::Vec<Task, N>,
}

impl<const N: usize> Default for Supervisor<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Supervisor<N> {
    pub const fn new() -> Self {
        Self {
            tasks: heapless::Vec::new(),
        }
    }

    /// Register a task that will check in at least every `deadline_ms`.
    /// `None` if the supervisor is full.
    pub fn register(&mut self, name: &'static str, deadline_ms: u64, now: u64) -> Option<TaskId> {
        let id = TaskId(self.tasks.len() as u8);
        self.tasks
            .push(Task {
                name,
                deadline_ms,
                last: now,
            })
            .ok()?;
        Some(id)
    }

    pub fn check_in(&mut self, id: TaskId, now: u64) {
        if let Some(t) = self.tasks.get_mut(id.0 as usize) {
            t.last = now;
        }
    }

    /// `Ok` if every task is within its deadline; otherwise the first late
    /// task's name. Feed the watchdog only on `Ok`.
    pub fn check(&self, now: u64) -> Result<(), &'static str> {
        match self
            .tasks
            .iter()
            .find(|t| now.saturating_sub(t.last) > t.deadline_ms)
        {
            Some(t) => Err(t.name),
            None => Ok(()),
        }
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_fed_only_while_every_task_checks_in() {
        let mut s = Supervisor::<4>::new();
        let can = s.register("can", 200, 0).unwrap();
        let hb = s.register("heartbeat", 300, 0).unwrap();
        for t in (0..2000).step_by(100) {
            s.check_in(can, t);
            s.check_in(hb, t);
            assert_eq!(s.check(t), Ok(()));
        }
    }

    #[test]
    fn a_stuck_task_stops_the_feed() {
        let mut s = Supervisor::<4>::new();
        let can = s.register("can", 200, 0).unwrap();
        let hb = s.register("heartbeat", 300, 0).unwrap();
        s.check_in(can, 1000);
        s.check_in(hb, 1000);
        // can keeps going; heartbeat stops.
        s.check_in(can, 1200);
        assert_eq!(s.check(1300), Ok(()));
        s.check_in(can, 1300);
        assert_eq!(s.check(1301), Err("heartbeat"));
    }

    #[test]
    fn each_task_has_its_own_deadline() {
        let mut s = Supervisor::<4>::new();
        s.register("fast", 50, 0).unwrap();
        let slow = s.register("slow", 5_000, 0).unwrap();
        assert_eq!(s.check(50), Ok(()));
        assert_eq!(s.check(51), Err("fast"));
        s.check_in(slow, 51);
    }

    #[test]
    fn registration_is_bounded() {
        let mut s = Supervisor::<1>::new();
        assert!(s.register("a", 1, 0).is_some());
        assert!(s.register("b", 1, 0).is_none());
    }
}
