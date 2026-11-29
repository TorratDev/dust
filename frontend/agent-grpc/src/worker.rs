//! Each session lives on its own thread: `Emu` is not `Send`, and sessions step concurrently.
//!
//! On a breakpoint or watchpoint hit the thread sends the hit on the session's event channel and,
//! while emulation stays stopped mid-frame, keeps running the jobs it receives (memory reads,
//! hook changes, ...) until one of them requests `Continue`.
//!
//! Hosted sessions live on a thread their host runs (the desktop GUI's emulation thread), which
//! polls for jobs with [`HostedPoller::run_pending`]; hits block that thread the same way.

use crate::pb;
use dust_agent::{HitHandler, Scenario, Session, SessionOptions};
use std::{
    future::Future,
    ops::ControlFlow,
    path::PathBuf,
    rc::Rc,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use tokio::sync::{broadcast, oneshot};

type Job = Box<dyn FnOnce(&mut Session) + Send>;

/// Events buffered per subscriber before the slowest one starts missing them.
const EVENT_CAPACITY: usize = 1024;

#[derive(Debug)]
pub enum CallError {
    /// The worker thread is gone (the session was destroyed or its thread panicked).
    Stopped,
}

/// Handle to a session's worker thread; dropping every clone stops the thread once its current
/// job finishes (or, at a hook hit, makes the running step fail).
#[derive(Clone)]
pub struct Worker {
    jobs: mpsc::Sender<Job>,
    events: broadcast::Sender<pb::Event>,
    hosted: bool,
    /// The session's loaded scenario, mirrored here so `StepBatch` can check discrete actions
    /// before any session steps.
    scenario: Arc<Mutex<Option<Arc<Scenario>>>>,
}

/// Sends hits as events and serves jobs until one requests `Continue`, or stops the step once the
/// session's handles are all dropped.
///
/// With a `timeout`, a hit also resumes once that long passes without any job (no client is
/// driving the session any more, e.g. it went away without continuing).
fn hit_handler(
    jobs_rx: Rc<mpsc::Receiver<Job>>,
    events: broadcast::Sender<pb::Event>,
    timeout: Option<Duration>,
) -> HitHandler {
    Box::new(move |session, hit| {
        // No subscriber is fine: `Events` replays the current hit on subscribing.
        let _ = events.send(crate::hit_event(hit));
        while !session.take_continue() {
            let job = match timeout {
                Some(timeout) => match jobs_rx.recv_timeout(timeout) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return ControlFlow::Break(()),
                },
                None => match jobs_rx.recv() {
                    Ok(job) => job,
                    Err(_) => return ControlFlow::Break(()),
                },
            };
            job(session);
        }
        ControlFlow::Continue(())
    })
}

/// Sends hand-backs after a help request as events.
fn control_returned_handler(
    events: broadcast::Sender<pb::Event>,
) -> dust_agent::ControlReturnedHandler {
    Box::new(move |returned| {
        let _ = events.send(crate::control_returned_event(returned));
    })
}

/// The host's end of a hosted session's job channel, to send to the host's thread.
pub struct HostedJobs {
    jobs: mpsc::Receiver<Job>,
    events: broadcast::Sender<pb::Event>,
}

impl HostedJobs {
    /// Sets the session's hit handler; call on the host's thread with the hosted session.
    pub fn attach(self, session: &mut Session) -> HostedPoller {
        let jobs = Rc::new(self.jobs);
        session.set_control_returned_handler(Some(control_returned_handler(self.events.clone())));
        session.set_hit_handler(Some(hit_handler(Rc::clone(&jobs), self.events, None)));
        HostedPoller { jobs }
    }
}

/// Runs a hosted session's jobs on the host's thread.
pub struct HostedPoller {
    jobs: Rc<mpsc::Receiver<Job>>,
}

impl HostedPoller {
    /// Runs the queued jobs on `session`, stopping early after one requests a reset (see
    /// [`Session::reset_requested`]) so the host can rebuild the emulator before the next job.
    /// Returns whether any job ran.
    pub fn run_pending(&self, session: &mut Session) -> bool {
        let mut ran = false;
        while !session.reset_requested() {
            let Ok(job) = self.jobs.try_recv() else {
                break;
            };
            job(session);
            ran = true;
        }
        ran
    }

    /// Like [`HostedPoller::run_pending`], but if no job is queued, waits up to `timeout` for one
    /// first (a paused host can then answer calls right away instead of at its next loop).
    pub fn run_pending_or_wait(&self, session: &mut Session, timeout: Duration) -> bool {
        if session.reset_requested() {
            return false;
        }
        if self.run_pending(session) {
            return true;
        }
        let job = match self.jobs.recv_timeout(timeout) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => return false,
            // The session was removed: no call will come, but the host still expects the wait.
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(timeout);
                return false;
            }
        };
        job(session);
        self.run_pending(session);
        true
    }
}

impl Worker {
    /// Creates the session on a new thread and returns once it is built.
    pub async fn spawn(
        name: String,
        rom: PathBuf,
        opts: SessionOptions,
        hit_timeout: Option<Duration>,
    ) -> Result<Self, dust_agent::Error> {
        let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
        let (events_tx, _) = broadcast::channel(EVENT_CAPACITY);
        let (ready_tx, ready_rx) = oneshot::channel();
        let thread_events = events_tx.clone();
        thread::Builder::new()
            .name(format!("dust session {name}"))
            .spawn(move || {
                let mut session = match Session::new(rom, &opts) {
                    Ok(session) => {
                        let _ = ready_tx.send(Ok(()));
                        session
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                };
                session.subscribe_logs(Box::new({
                    let events = thread_events.clone();
                    move |entry| {
                        let _ = events.send(crate::log_event(entry));
                        true
                    }
                }));
                let jobs_rx = Rc::new(jobs_rx);
                session.set_hit_handler(Some(hit_handler(
                    Rc::clone(&jobs_rx),
                    thread_events,
                    hit_timeout,
                )));
                while let Ok(job) = jobs_rx.recv() {
                    job(&mut session);
                }
            })
            .expect("couldn't spawn session thread");
        match ready_rx.await {
            Ok(Ok(())) => Ok(Worker {
                jobs: jobs_tx,
                events: events_tx,
                hosted: false,
                scenario: Default::default(),
            }),
            Ok(Err(err)) => Err(err),
            Err(_) => panic!("session thread exited during creation"),
        }
    }

    /// A worker for a session that lives on its host's thread; the host runs the jobs (see
    /// [`HostedJobs::attach`]).
    pub fn hosted() -> (Self, HostedJobs) {
        let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
        let (events_tx, _) = broadcast::channel(EVENT_CAPACITY);
        (
            Worker {
                jobs: jobs_tx,
                events: events_tx.clone(),
                hosted: true,
                scenario: Default::default(),
            },
            HostedJobs {
                jobs: jobs_rx,
                events: events_tx,
            },
        )
    }

    pub fn is_hosted(&self) -> bool {
        self.hosted
    }

    pub fn scenario(&self) -> Option<Arc<Scenario>> {
        self.scenario.lock().unwrap().clone()
    }

    pub fn set_scenario(&self, scenario: Arc<Scenario>) {
        *self.scenario.lock().unwrap() = Some(scenario);
    }

    /// Runs `f` on the session's thread and returns its result. The job is queued right away, and
    /// the returned future doesn't keep the worker alive.
    pub fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Session) -> R + Send + 'static,
    ) -> impl Future<Output = Result<R, CallError>> + Send + 'static {
        let (tx, rx) = oneshot::channel();
        let sent = self.jobs.send(Box::new(move |session| {
            let _ = tx.send(f(session));
        }));
        async move {
            sent.map_err(|_| CallError::Stopped)?;
            rx.await.map_err(|_| CallError::Stopped)
        }
    }

    /// Subscribes to the session's events and runs `f` on its thread in the same job, so no event
    /// sent after `f` saw the session is missed.
    pub fn call_subscribed<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Session) -> R + Send + 'static,
    ) -> impl Future<Output = Result<(broadcast::Receiver<pb::Event>, R), CallError>> + Send + 'static
    {
        let events = self.events.clone();
        self.call(move |session| (events.subscribe(), f(session)))
    }

    /// Subscribes to hook hits and log entries, returning the hit the session is stopped at, if any. Both happen
    /// on the session's thread, which sends the hits, so no hit is missed or seen twice.
    pub fn subscribe(
        &self,
    ) -> impl Future<Output = Result<(broadcast::Receiver<pb::Event>, Option<pb::Event>), CallError>>
           + Send
           + 'static {
        let events = self.events.clone();
        self.call(move |session| {
            (
                events.subscribe(),
                session.current_hit().map(crate::hit_event),
            )
        })
    }
}
