use crate::scheduler::ThreadId;
use std::collections::{HashMap, VecDeque};

/// Errors returned by kernel synchronization primitives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncError {
    NotOwner,
    InvalidCount,
    Overflow,
}

/// Horizon event reset semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetType {
    /// Automatically clears when a single waiting thread is woken.
    OneShot,
    /// Stays signaled until explicitly cleared.
    Sticky,
    /// Wakes all current waiters and immediately resets to unsignaled.
    Pulse,
}

/// Kernel synchronization event.
#[derive(Clone, Debug)]
pub struct Event {
    pub reset_type: ResetType,
    pub signaled: bool,
    pub waiters: VecDeque<ThreadId>,
}

impl Event {
    pub fn new(reset_type: ResetType) -> Self {
        Event {
            reset_type,
            signaled: false,
            waiters: VecDeque::new(),
        }
    }

    /// Signals the event and returns thread IDs that should be woken.
    pub fn signal(&mut self) -> Vec<ThreadId> {
        let mut woken = Vec::new();
        match self.reset_type {
            ResetType::OneShot => {
                if let Some(tid) = self.waiters.pop_front() {
                    woken.push(tid);
                    self.signaled = false;
                } else {
                    self.signaled = true;
                }
            }
            ResetType::Sticky => {
                self.signaled = true;
                woken.extend(self.waiters.drain(..));
            }
            ResetType::Pulse => {
                woken.extend(self.waiters.drain(..));
                self.signaled = false;
            }
        }
        woken
    }

    pub fn clear(&mut self) {
        self.signaled = false;
    }

    /// Attempts to wait on the event; returns `true` if satisfied immediately,
    /// or `false` after enqueuing `tid` into `waiters`.
    pub fn try_wait(&mut self, tid: ThreadId) -> bool {
        if self.signaled {
            if self.reset_type == ResetType::OneShot {
                self.signaled = false;
            }
            true
        } else {
            if !self.waiters.contains(&tid) {
                self.waiters.push_back(tid);
            }
            false
        }
    }
}

/// Recursive kernel mutex.
#[derive(Clone, Debug, Default)]
pub struct Mutex {
    pub owner: Option<ThreadId>,
    pub lock_count: u32,
    pub waiters: VecDeque<ThreadId>,
}

impl Mutex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attempts to acquire the mutex for `tid`. Returns `true` if acquired immediately.
    pub fn try_lock(&mut self, tid: ThreadId) -> bool {
        match self.owner {
            None => {
                self.owner = Some(tid);
                self.lock_count = 1;
                true
            }
            Some(owner) if owner == tid => {
                self.lock_count = self.lock_count.saturating_add(1);
                true
            }
            Some(_) => {
                if !self.waiters.contains(&tid) {
                    self.waiters.push_back(tid);
                }
                false
            }
        }
    }

    /// Releases one recursive lock level. If unlocked and a waiter exists, transfers ownership
    /// to the next waiter and returns `Ok(Some(next_tid))`.
    pub fn unlock(&mut self, tid: ThreadId) -> Result<Option<ThreadId>, SyncError> {
        if self.owner != Some(tid) {
            return Err(SyncError::NotOwner);
        }
        self.lock_count -= 1;
        if self.lock_count > 0 {
            return Ok(None);
        }
        if let Some(next_tid) = self.waiters.pop_front() {
            self.owner = Some(next_tid);
            self.lock_count = 1;
            Ok(Some(next_tid))
        } else {
            self.owner = None;
            Ok(None)
        }
    }
}

/// Counting kernel semaphore.
#[derive(Clone, Debug)]
pub struct Semaphore {
    pub count: i32,
    pub max_count: i32,
    pub waiters: VecDeque<ThreadId>,
}

impl Semaphore {
    pub fn new(initial_count: i32, max_count: i32) -> Self {
        Semaphore {
            count: initial_count,
            max_count,
            waiters: VecDeque::new(),
        }
    }

    pub fn try_acquire(&mut self, tid: ThreadId) -> bool {
        if self.count > 0 {
            self.count -= 1;
            true
        } else {
            if !self.waiters.contains(&tid) {
                self.waiters.push_back(tid);
            }
            false
        }
    }

    /// Releases `release_count` permits, returning `(prev_count, woken_threads)`.
    pub fn release(&mut self, release_count: i32) -> Result<(i32, Vec<ThreadId>), SyncError> {
        if release_count < 0 {
            return Err(SyncError::InvalidCount);
        }
        let prev = self.count;
        let new_total = self.count.checked_add(release_count).ok_or(SyncError::Overflow)?;
        if new_total > self.max_count {
            return Err(SyncError::Overflow);
        }
        self.count = new_total;
        let mut woken = Vec::new();
        while self.count > 0 {
            let Some(tid) = self.waiters.pop_front() else {
                break;
            };
            self.count -= 1;
            woken.push(tid);
        }
        Ok((prev, woken))
    }
}

/// Address arbiter (`svcArbitrateAddress` / `svcWaitForAddress` / `svcSignalToAddress`).
#[derive(Clone, Debug, Default)]
pub struct Arbiter {
    waiters: HashMap<u64, VecDeque<ThreadId>>,
}

impl Arbiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn wait_at(&mut self, addr: u64, tid: ThreadId) {
        let queue = self.waiters.entry(addr).or_default();
        if !queue.contains(&tid) {
            queue.push_back(tid);
        }
    }

    /// Signals up to `count` waiters (`None` = wake all) waiting on `addr`.
    pub fn signal(&mut self, addr: u64, count: Option<usize>) -> Vec<ThreadId> {
        let Some(queue) = self.waiters.get_mut(&addr) else {
            return Vec::new();
        };
        let mut woken = Vec::new();
        let limit = count.unwrap_or(usize::MAX);
        for _ in 0..limit {
            let Some(tid) = queue.pop_front() else {
                break;
            };
            woken.push(tid);
        }
        if queue.is_empty() {
            self.waiters.remove(&addr);
        }
        woken
    }

    pub fn waiter_count(&self, addr: u64) -> usize {
        self.waiters.get(&addr).map_or(0, VecDeque::len)
    }
}
