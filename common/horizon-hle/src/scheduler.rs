use crate::sync::{Arbiter, Event, Mutex, Semaphore, SyncError};
use std::collections::{BTreeMap, VecDeque};

pub type ThreadId = u32;

/// Reason a thread is currently blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitReason {
    Sleep,
    Event,
    Mutex,
    Semaphore,
    Arbiter(u64),
    Custom,
}

/// Horizon thread lifecycle state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadState {
    Ready,
    Running,
    Waiting(WaitReason),
    Exited,
}

/// Cooperative Horizon thread control block.
#[derive(Clone, Debug)]
pub struct Thread {
    pub id: ThreadId,
    pub name: String,
    /// Horizon priority `0..=63` (lower numeric value = higher scheduling priority).
    pub priority: u8,
    pub state: ThreadState,
    pub wakeup_tick: Option<u64>,
    pub entry_pc: u64,
    pub stack_top: u64,
    pub tls_addr: u64,
}

/// Cooperative priority-based Horizon thread scheduler.
#[derive(Clone, Debug, Default)]
pub struct Scheduler {
    threads: BTreeMap<ThreadId, Thread>,
    /// Per-priority ready queues (`0..=63`).
    ready_queues: BTreeMap<u8, VecDeque<ThreadId>>,
    current: Option<ThreadId>,
    next_tid: ThreadId,
    now_ticks: u64,
}

impl Scheduler {
    pub fn new() -> Self {
        Scheduler {
            threads: BTreeMap::new(),
            ready_queues: BTreeMap::new(),
            current: None,
            next_tid: 1,
            now_ticks: 0,
        }
    }

    pub fn now_ticks(&self) -> u64 {
        self.now_ticks
    }

    pub fn current_thread(&self) -> Option<ThreadId> {
        self.current
    }

    pub fn thread(&self, tid: ThreadId) -> Option<&Thread> {
        self.threads.get(&tid)
    }

    pub fn spawn(
        &mut self,
        name: impl Into<String>,
        priority: u8,
        entry_pc: u64,
        stack_top: u64,
        tls_addr: u64,
    ) -> ThreadId {
        let tid = self.next_tid;
        self.next_tid += 1;
        let priority = priority.min(63);
        let thread = Thread {
            id: tid,
            name: name.into(),
            priority,
            state: ThreadState::Ready,
            wakeup_tick: None,
            entry_pc,
            stack_top,
            tls_addr,
        };
        self.threads.insert(tid, thread);
        self.ready_queues.entry(priority).or_default().push_back(tid);
        tid
    }

    /// Selects the highest-priority ready thread to run.
    pub fn schedule(&mut self) -> Option<ThreadId> {
        if let Some(cur) = self.current {
            if let Some(t) = self.threads.get(&cur) {
                if t.state == ThreadState::Running {
                    // Keep running unless a strictly higher-priority thread is ready.
                    let highest_ready = self.highest_ready_priority();
                    if highest_ready.is_none_or(|p| p >= t.priority) {
                        return Some(cur);
                    }
                    let cur_prio = t.priority;
                    if let Some(cur_thread) = self.threads.get_mut(&cur) {
                        cur_thread.state = ThreadState::Ready;
                    }
                    self.ready_queues
                        .entry(cur_prio)
                        .or_default()
                        .push_front(cur);
                }
            }
            self.current = None;
        }

        while let Some((&prio, queue)) = self.ready_queues.iter_mut().next() {
            let Some(tid) = queue.pop_front() else {
                self.ready_queues.remove(&prio);
                continue;
            };
            if queue.is_empty() {
                self.ready_queues.remove(&prio);
            }
            if let Some(t) = self.threads.get_mut(&tid) {
                if t.state == ThreadState::Ready {
                    t.state = ThreadState::Running;
                    self.current = Some(tid);
                    return Some(tid);
                }
            }
        }
        None
    }

    fn highest_ready_priority(&self) -> Option<u8> {
        self.ready_queues
            .iter()
            .find(|(_, q)| !q.is_empty())
            .map(|(&p, _)| p)
    }

    pub fn yield_current(&mut self) -> Option<ThreadId> {
        if let Some(cur) = self.current.take() {
            if let Some(t) = self.threads.get_mut(&cur) {
                if t.state == ThreadState::Running {
                    t.state = ThreadState::Ready;
                    let prio = t.priority;
                    self.ready_queues.entry(prio).or_default().push_back(cur);
                }
            }
        }
        self.schedule()
    }

    pub fn block_current(&mut self, reason: WaitReason, timeout_ticks: Option<u64>) -> Option<ThreadId> {
        let cur = self.current.take()?;
        if let Some(t) = self.threads.get_mut(&cur) {
            t.state = ThreadState::Waiting(reason);
            t.wakeup_tick = timeout_ticks.map(|dt| self.now_ticks.saturating_add(dt));
        }
        Some(cur)
    }

    pub fn exit_current(&mut self) -> Option<ThreadId> {
        let cur = self.current.take()?;
        if let Some(t) = self.threads.get_mut(&cur) {
            t.state = ThreadState::Exited;
            t.wakeup_tick = None;
        }
        Some(cur)
    }

    pub fn wake_thread(&mut self, tid: ThreadId) -> bool {
        let Some(t) = self.threads.get_mut(&tid) else {
            return false;
        };
        if !matches!(t.state, ThreadState::Waiting(_)) {
            return false;
        }
        t.state = ThreadState::Ready;
        t.wakeup_tick = None;
        let prio = t.priority;
        self.ready_queues.entry(prio).or_default().push_back(tid);
        true
    }

    /// Advances virtual time and wakes any threads whose sleep/wait timeout expired.
    pub fn advance_time(&mut self, delta_ticks: u64) -> Vec<ThreadId> {
        self.now_ticks = self.now_ticks.saturating_add(delta_ticks);
        let expired: Vec<ThreadId> = self
            .threads
            .iter()
            .filter_map(|(&tid, t)| match (t.state, t.wakeup_tick) {
                (ThreadState::Waiting(_), Some(deadline)) if self.now_ticks >= deadline => Some(tid),
                _ => None,
            })
            .collect();
        for &tid in &expired {
            self.wake_thread(tid);
        }
        expired
    }

    pub fn wait_event(&mut self, event: &mut Event, timeout_ticks: Option<u64>) -> bool {
        let Some(cur) = self.current else {
            return false;
        };
        if event.try_wait(cur) {
            true
        } else {
            self.block_current(WaitReason::Event, timeout_ticks);
            false
        }
    }

    pub fn signal_event(&mut self, event: &mut Event) -> usize {
        let woken = event.signal();
        let count = woken.len();
        for tid in woken {
            self.wake_thread(tid);
        }
        count
    }

    pub fn lock_mutex(&mut self, mutex: &mut Mutex, timeout_ticks: Option<u64>) -> bool {
        let Some(cur) = self.current else {
            return false;
        };
        if mutex.try_lock(cur) {
            true
        } else {
            self.block_current(WaitReason::Mutex, timeout_ticks);
            false
        }
    }

    pub fn unlock_mutex(&mut self, mutex: &mut Mutex) -> Result<(), SyncError> {
        let cur = self.current.ok_or(SyncError::NotOwner)?;
        if let Some(next_tid) = mutex.unlock(cur)? {
            self.wake_thread(next_tid);
        }
        Ok(())
    }

    pub fn acquire_semaphore(&mut self, sem: &mut Semaphore, timeout_ticks: Option<u64>) -> bool {
        let Some(cur) = self.current else {
            return false;
        };
        if sem.try_acquire(cur) {
            true
        } else {
            self.block_current(WaitReason::Semaphore, timeout_ticks);
            false
        }
    }

    pub fn release_semaphore(&mut self, sem: &mut Semaphore, count: i32) -> Result<i32, SyncError> {
        let (prev, woken) = sem.release(count)?;
        for tid in woken {
            self.wake_thread(tid);
        }
        Ok(prev)
    }

    pub fn arbitrate_wait(&mut self, arbiter: &mut Arbiter, addr: u64, timeout_ticks: Option<u64>) {
        if let Some(cur) = self.current {
            arbiter.wait_at(addr, cur);
            self.block_current(WaitReason::Arbiter(addr), timeout_ticks);
        }
    }

    pub fn arbitrate_signal(&mut self, arbiter: &mut Arbiter, addr: u64, count: Option<usize>) -> usize {
        let woken = arbiter.signal(addr, count);
        let n = woken.len();
        for tid in woken {
            self.wake_thread(tid);
        }
        n
    }
}
