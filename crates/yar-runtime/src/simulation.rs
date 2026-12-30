//! Simulated time for tests. It stands still while a task can run. When every
//! task is blocked, it moves to the earliest simulated sleep and wakes that one
//! task, so equal programs see the same times and the same order of wakeups.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

use crate::concurrency::{Scope, current_scope};
use crate::tasks;
use std::sync::Arc;

struct Simulation {
    now: i64,
    /// The main thread and every task that has not ended.
    tasks: usize,
    blocked: BTreeMap<u64, Blocked>,
}

enum Blocked {
    /// Tells whether the operation could go on. A task that was woken but does
    /// not run yet is not blocked.
    Until(Box<dyn Fn() -> bool + Send>),
    Sleep {
        wake: i64,
        awake: bool,
        scope: Option<Arc<Scope>>,
    },
}

static SIMULATION: Mutex<Simulation> = Mutex::new(Simulation {
    now: 0,
    tasks: 1,
    blocked: BTreeMap::new(),
});
static WAKEUP: Condvar = Condvar::new();
static NEXT_TASK: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static TASK: Cell<u64> = const { Cell::new(0) };
}

fn lock() -> MutexGuard<'static, Simulation> {
    SIMULATION.lock().unwrap_or_else(|err| err.into_inner())
}

impl Simulation {
    fn advance(&mut self) {
        if self.blocked.len() < self.tasks {
            return;
        }
        let mut next: Option<(i64, u64)> = None;
        for (&task, blocked) in &self.blocked {
            match blocked {
                Blocked::Sleep { awake, scope, .. }
                    if *awake || scope.as_ref().is_some_and(|scope| scope.is_canceled()) =>
                {
                    return;
                }
                Blocked::Sleep { wake, .. } => {
                    next = Some(next.map_or((*wake, task), |next| next.min((*wake, task))));
                }
                Blocked::Until(_) => {}
            }
        }
        let Some((time, task)) = next else { return };
        if self
            .blocked
            .values()
            .any(|blocked| matches!(blocked, Blocked::Until(is_ready) if is_ready()))
        {
            return;
        }
        self.now = self.now.max(time);
        if let Some(Blocked::Sleep { awake, .. }) = self.blocked.get_mut(&task) {
            *awake = true;
        }
        WAKEUP.notify_all();
    }
}

/// Counts a task before its thread starts, and returns its identity.
pub(crate) fn add_task() -> u64 {
    lock().tasks += 1;
    NEXT_TASK.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn enter_task(task: u64) {
    TASK.set(task);
}

#[cfg(target_family = "wasm")]
pub(crate) fn current_task() -> u64 {
    TASK.get()
}

/// Tells that no blocked task could go on now.
#[cfg(target_family = "wasm")]
pub(crate) fn none_ready() -> bool {
    !lock()
        .blocked
        .values()
        .any(|blocked| matches!(blocked, Blocked::Until(is_ready) if is_ready()))
}

/// The effects of the task must be visible before this call.
pub(crate) fn end_task() {
    let mut simulation = lock();
    simulation.tasks -= 1;
    simulation.advance();
}

/// Runs an operation that can block until `is_ready`. The caller must hold no
/// lock that `is_ready` takes.
pub(crate) fn blocking<T>(
    is_ready: impl Fn() -> bool + Send + 'static,
    operation: impl FnOnce() -> T,
) -> T {
    let task = TASK.get();
    {
        let mut simulation = lock();
        simulation
            .blocked
            .insert(task, Blocked::Until(Box::new(is_ready)));
        simulation.advance();
    }
    let result = operation();
    let finished = lock().blocked.remove(&task);
    drop(finished);
    result
}

pub(crate) fn wake_canceled() {
    drop(lock());
    WAKEUP.notify_all();
}

pub(crate) fn now() -> i64 {
    lock().now
}

pub(crate) enum Slept {
    Done,
    Canceled,
    Overflow,
}

pub(crate) fn sleep(nanoseconds: i64) -> Slept {
    let (task, scope) = (TASK.get(), current_scope());
    let is_canceled = || scope.as_ref().is_some_and(|scope| scope.is_canceled());
    let mut simulation = lock();
    let Some(wake) = simulation.now.checked_add(nanoseconds) else {
        return Slept::Overflow;
    };
    simulation.blocked.insert(
        task,
        Blocked::Sleep {
            wake,
            awake: false,
            scope: scope.clone(),
        },
    );
    simulation.advance();
    loop {
        let awake = matches!(
            simulation.blocked.get(&task),
            Some(Blocked::Sleep { awake: true, .. })
        );
        if awake || is_canceled() {
            simulation.blocked.remove(&task);
            return if is_canceled() {
                Slept::Canceled
            } else {
                Slept::Done
            };
        }
        simulation = tasks::wait(&WAKEUP, &SIMULATION, simulation);
    }
}
