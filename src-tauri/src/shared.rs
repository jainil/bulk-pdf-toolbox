//! Resources every tool's engine shares, so several tools can run at once
//! (decision D1) without fighting over the machine.

use std::sync::{Arc, Mutex, Weak};

use tokio::sync::Notify;

/// A CPU budget shared by every engine. Each running file holds
/// [`crate::tool::Tool::cpu_weight`] units (OCR: its threads per file), so
/// running OCR and Compress together doesn't oversubscribe the CPU.
pub struct Scheduler {
    capacity: u32,
    used: Mutex<u32>,
    /// Engines to wake when units come free.
    wakers: Mutex<Vec<Weak<Notify>>>,
}

impl Scheduler {
    pub fn new(capacity: u32) -> Self {
        Scheduler {
            capacity: capacity.max(1),
            used: Mutex::new(0),
            wakers: Mutex::new(Vec::new()),
        }
    }

    /// One unit per CPU thread of this machine.
    pub fn for_this_machine() -> Self {
        Self::new(
            std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(4),
        )
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    pub fn used(&self) -> u32 {
        *self.used.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take `units` (clamped to 1..=capacity) if they are free. A file
    /// heavier than the whole budget may still run alone, so nothing is ever
    /// stuck. Returns the units actually held, to pass to [`release`].
    ///
    /// [`release`]: Scheduler::release
    pub fn try_acquire(&self, units: u32) -> Option<u32> {
        let units = units.clamp(1, self.capacity);
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        if *used == 0 || *used + units <= self.capacity {
            *used += units;
            Some(units)
        } else {
            None
        }
    }

    pub fn release(&self, units: u32) {
        {
            let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
            *used = used.saturating_sub(units);
        }
        let mut w = self.wakers.lock().unwrap_or_else(|e| e.into_inner());
        w.retain(|n| match n.upgrade() {
            Some(n) => {
                n.notify_one();
                true
            }
            None => false,
        });
    }

    /// Wake `n` whenever units are released.
    pub fn register(&self, n: &Arc<Notify>) {
        self.wakers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Arc::downgrade(n));
    }
}

/// Everything the engines share. Cheap to clone.
#[derive(Clone)]
pub struct Shared {
    pub scheduler: Arc<Scheduler>,
}

impl Shared {
    pub fn new() -> Self {
        Shared {
            scheduler: Arc::new(Scheduler::for_this_machine()),
        }
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_is_shared_and_never_blocks_a_lone_file() {
        let s = Scheduler::new(8);
        let a = s.try_acquire(6).unwrap();
        assert_eq!(s.try_acquire(4), None, "would oversubscribe");
        let b = s.try_acquire(2).unwrap();
        assert_eq!(s.used(), 8);
        s.release(a);
        s.release(b);
        // Heavier than the budget: clamped, and allowed when idle.
        assert_eq!(s.try_acquire(64), Some(8));
        assert_eq!(s.try_acquire(1), None);
        s.release(8);
        assert_eq!(s.used(), 0);
    }

    #[tokio::test]
    async fn release_wakes_registered_engines() {
        let s = Scheduler::new(1);
        let n = Arc::new(Notify::new());
        s.register(&n);
        let u = s.try_acquire(1).unwrap();
        s.release(u);
        tokio::time::timeout(std::time::Duration::from_secs(1), n.notified())
            .await
            .expect("woken");
    }
}
