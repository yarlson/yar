use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::YarSlice;
use crate::memory::{self, DropFn};
use crate::simulation;
use crate::tasks::{self, Started};

type TaskEntry = extern "C" fn(*mut u8, *mut u8);

struct TaskgroupHandle {
    state: Mutex<Option<TaskgroupState>>,
}

#[cfg(test)]
impl Drop for TaskgroupHandle {
    fn drop(&mut self) {
        TASKGROUP_DROPS.set(TASKGROUP_DROPS.get() + 1);
    }
}

/// Cancellation and completion state shared by the tasks of one group. A scope
/// is also canceled when the task that opened it is canceled.
pub(crate) struct Scope {
    canceled: AtomicBool,
    first_finished: Mutex<Option<usize>>,
    finished: Condvar,
    finished_count: AtomicUsize,
    parent: Option<Arc<Scope>>,
    /// The tasks must run at the same time as others, and the first one to finish
    /// cancels the scope. No other thread can do it.
    #[cfg(target_family = "wasm")]
    needs_switch: AtomicBool,
}

impl Scope {
    fn nested() -> Arc<Self> {
        Arc::new(Self {
            canceled: AtomicBool::new(false),
            first_finished: Mutex::new(None),
            finished: Condvar::new(),
            finished_count: AtomicUsize::new(0),
            parent: current_scope(),
            #[cfg(target_family = "wasm")]
            needs_switch: AtomicBool::new(false),
        })
    }

    pub(crate) fn is_canceled(&self) -> bool {
        let mut scope = Some(self);
        while let Some(current) = scope {
            if current.canceled.load(Ordering::SeqCst) {
                return true;
            }
            scope = current.parent.as_deref();
        }
        false
    }

    fn is_inside(&self, other: &Scope) -> bool {
        std::ptr::eq(self, other)
            || self
                .parent
                .as_ref()
                .is_some_and(|parent| parent.is_inside(other))
    }

    fn has_finished(&self) -> bool {
        self.first_finished
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .is_some()
    }

    fn finish(&self, index: usize) {
        self.finished_count.fetch_add(1, Ordering::SeqCst);
        let mut first = self
            .first_finished
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if first.is_none() {
            *first = Some(index);
            self.finished.notify_all();
        }
        #[cfg(target_family = "wasm")]
        {
            drop(first);
            if self.needs_switch.load(Ordering::SeqCst) {
                self.cancel();
            }
        }
    }

    #[cfg(target_family = "wasm")]
    fn must_switch(&self) -> bool {
        self.needs_switch.load(Ordering::SeqCst)
            || self
                .parent
                .as_ref()
                .is_some_and(|scope| scope.must_switch())
    }

    fn wait_for_first(&self) -> usize {
        let mut first = self
            .first_finished
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        loop {
            if let Some(index) = *first {
                return index;
            }
            first = tasks::wait(&self.finished, &self.first_finished, first);
        }
    }

    /// Sets the flag, then wakes every sleeper and channel waiter. Waiters check
    /// the flag under the lock taken here, so none can miss the wakeup.
    fn cancel(&self) {
        self.canceled.store(true, Ordering::SeqCst);
        drop(SLEEP_LOCK.lock().unwrap_or_else(|err| err.into_inner()));
        SLEEP_WAKEUP.notify_all();
        simulation::wake_canceled();
        let waiting = channels()
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for channel in waiting {
            drop(channel.state.lock().unwrap_or_else(|err| err.into_inner()));
            channel.can_send.notify_all();
            channel.can_recv.notify_all();
        }
    }
}

thread_local! {
    static CURRENT_SCOPE: RefCell<Option<Arc<Scope>>> = const { RefCell::new(None) };
}
static SLEEP_LOCK: Mutex<()> = Mutex::new(());
static SLEEP_WAKEUP: Condvar = Condvar::new();

pub(crate) fn current_scope() -> Option<Arc<Scope>> {
    CURRENT_SCOPE.with_borrow(Clone::clone)
}

#[cfg(target_family = "wasm")]
pub(crate) fn enter_scope(scope: Option<Arc<Scope>>) {
    CURRENT_SCOPE.set(scope);
}

pub(crate) fn task_canceled() -> bool {
    CURRENT_SCOPE.with_borrow(|scope| scope.as_ref().is_some_and(|scope| scope.is_canceled()))
}

/// Sleeps for the span and returns false if the task was canceled first.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn sleep(span: Duration) -> bool {
    let Some(scope) = current_scope() else {
        thread::sleep(span);
        return true;
    };
    let start = Instant::now();
    {
        let mut guard = SLEEP_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        loop {
            if scope.is_canceled() {
                return false;
            }
            let remaining = span.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return true;
            }
            guard = SLEEP_WAKEUP
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|err| err.into_inner())
                .0;
        }
    }
}

/// Runs the tasks that have not started, then sleeps for the rest of the span.
/// Returns false if the task was canceled first.
#[cfg(target_family = "wasm")]
pub(crate) fn sleep(span: Duration) -> bool {
    thread_local! {
        static SLEEPERS: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) };
    }
    let wake = Instant::now() + span;
    let Some(scope) = current_scope() else {
        sleep_until(wake);
        return true;
    };
    SLEEPERS.with_borrow_mut(|sleepers| sleepers.push(wake));
    while Instant::now() < wake && !scope.is_canceled() && tasks::run_next() {}
    let wakes_first = SLEEPERS.with_borrow_mut(|sleepers| {
        sleepers.pop();
        sleepers.iter().all(|other| *other >= wake)
    });
    if scope.is_canceled() {
        return false;
    }
    // The task below this one on the stack would go on first and could win.
    if scope.must_switch() && !(wakes_first && simulation::none_ready()) {
        super::runtime_fail(
            b"runtime failure: this program must switch between tasks, and WebAssembly has no threads\n",
        );
    }
    sleep_until(wake);
    true
}

/// A WebAssembly host can end a sleep too early, and Node.js does.
#[cfg(target_family = "wasm")]
fn sleep_until(wake: Instant) {
    loop {
        let remaining = wake.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        thread::sleep(remaining);
    }
}

struct TaskgroupState {
    scope: Arc<Scope>,
    elem_size: usize,
    drop_result: DropFn,
    tasks: Vec<Task>,
}

struct Task {
    started: Started,
    context: usize,
    result: usize,
}

struct ChannelHandle {
    state: Mutex<ChannelState>,
    can_send: Condvar,
    can_recv: Condvar,
}

struct ChannelState {
    elem_size: usize,
    capacity: usize,
    count: usize,
    head: usize,
    tail: usize,
    closed: bool,
    buffer: usize,
    drop_value: DropFn,
}

impl ChannelState {
    fn slot(&self, index: usize) -> *mut u8 {
        (self.buffer + index * self.elem_size) as *mut u8
    }
}

static UNJOINED_TASKS: AtomicUsize = AtomicUsize::new(0);
static CHANNELS: OnceLock<Mutex<BTreeMap<usize, Arc<ChannelHandle>>>> = OnceLock::new();
#[cfg(test)]
thread_local! {
    static TASKGROUP_DROPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn taskgroup_new(elem_size: i64, drop_result: DropFn) -> *mut u8 {
    if elem_size < 0 {
        super::runtime_fail(b"runtime failure: invalid taskgroup element size\n");
    }

    let handle = Box::new(TaskgroupHandle {
        state: Mutex::new(Some(TaskgroupState {
            scope: Scope::nested(),
            elem_size: usize::try_from(elem_size).unwrap_or_else(|_| {
                super::runtime_fail(b"runtime failure: invalid taskgroup element size\n")
            }),
            drop_result,
            tasks: Vec::new(),
        })),
    });
    Box::into_raw(handle).cast::<u8>()
}

/// Starts a task. The entry function consumes the values in `ctx`; the
/// taskgroup frees the `ctx` block after the task ends.
pub(crate) fn taskgroup_spawn(group: *mut u8, entry: *mut u8, ctx: *mut u8) {
    if group.is_null() || entry.is_null() {
        super::runtime_fail(b"runtime failure: invalid taskgroup spawn\n");
    }

    let handle = taskgroup_from_ptr(group);
    let elem_size = {
        let state = handle.state.lock().unwrap_or_else(|err| err.into_inner());
        let Some(state) = state.as_ref() else {
            super::runtime_fail(b"runtime failure: invalid taskgroup spawn\n");
        };
        state.elem_size
    };
    let result = if elem_size == 0 {
        ptr::null_mut()
    } else {
        memory::alloc(elem_size)
    };

    // SAFETY: codegen passes a function pointer with the yar_task_entry ABI as
    // an opaque ptr, matching the generated-code runtime ABI boundary.
    let entry: TaskEntry = unsafe { std::mem::transmute(entry) };
    let context = ctx as usize;
    let result_address = result as usize;
    let mut state = handle.state.lock().unwrap_or_else(|err| err.into_inner());
    let Some(state) = state.as_mut() else {
        super::runtime_fail(b"runtime failure: invalid taskgroup spawn\n");
    };
    state
        .tasks
        .try_reserve(1)
        .unwrap_or_else(|_| super::yar_trap_oom());
    if !add_unjoined_tasks(&UNJOINED_TASKS, 1) {
        super::runtime_fail(b"runtime failure: task accounting exhausted\n");
    }
    let scope = Arc::clone(&state.scope);
    let index = state.tasks.len();
    let task = simulation::add_task();
    let started = tasks::start(move || {
        simulation::enter_task(task);
        CURRENT_SCOPE.set(Some(Arc::clone(&scope)));
        entry(context as *mut u8, result_address as *mut u8);
        scope.finish(index);
        simulation::end_task();
    })
    .unwrap_or_else(|_| {
        if !remove_unjoined_tasks(&UNJOINED_TASKS, 1) {
            super::runtime_fail(b"runtime failure: task accounting corrupted\n");
        }
        super::runtime_fail(b"runtime failure: cannot spawn task\n")
    });
    state.tasks.push(Task {
        started,
        context,
        result: result_address,
    });
}

/// Starts a task that the returned handle owns.
pub(crate) fn task_start(entry: *mut u8, ctx: *mut u8) -> *mut u8 {
    let group = taskgroup_new(0, None);
    // An endless task would keep its owner from running.
    #[cfg(target_family = "wasm")]
    if let Some(state) = &*taskgroup_from_ptr(group)
        .state
        .lock()
        .unwrap_or_else(|err| err.into_inner())
    {
        state.scope.needs_switch.store(true, Ordering::SeqCst);
    }
    taskgroup_spawn(group, entry, ctx);
    group
}

/// Cancels the task and waits for its end.
pub(crate) fn task_release(task: *mut u8) {
    let Some(mut state) = take_taskgroup(task) else {
        return;
    };
    if current_scope().is_some_and(|scope| scope.is_inside(&state.scope)) {
        super::runtime_fail(b"runtime failure: a task cannot wait for its own end\n");
    }
    state.scope.cancel();
    join_tasks(&mut state);
}

pub(crate) fn taskgroup_wait(group: *mut u8) -> YarSlice {
    match take_taskgroup(group) {
        Some(state) => collect_results(state),
        None => empty_slice(),
    }
}

/// Waits for the first task to finish, cancels the others, joins all of them,
/// and returns the first result as a one-element slice. It drops the results
/// of the other tasks.
pub(crate) fn race_wait(group: *mut u8) -> YarSlice {
    let Some(mut state) = take_taskgroup(group).filter(|state| !state.tasks.is_empty()) else {
        super::runtime_fail(b"runtime failure: race has no tasks\n");
    };
    let scope = Arc::clone(&state.scope);
    #[cfg(target_family = "wasm")]
    scope.needs_switch.store(true, Ordering::SeqCst);
    let winner = simulation::blocking(
        move || scope.has_finished(),
        || state.scope.wait_for_first(),
    );
    state.scope.cancel();
    let results = join_tasks(&mut state);
    for (index, &result) in results.iter().enumerate() {
        if index == winner {
            continue;
        }
        // SAFETY: the joined task initialized its result, and only this group
        // owns the block.
        unsafe {
            if let Some(drop_result) = state.drop_result {
                drop_result(result);
            }
            memory::free(result);
        }
    }
    YarSlice {
        ptr: results[winner],
        len: 1,
        cap: 1,
    }
}

fn take_taskgroup(group: *mut u8) -> Option<TaskgroupState> {
    if group.is_null() {
        return None;
    }

    // SAFETY: taskgroup handles are compiler-internal, allocated by
    // taskgroup_new, and consumed exactly once by generated taskgroup code.
    let handle = unsafe { Box::from_raw(group.cast::<TaskgroupHandle>()) };
    let mut guard = handle.state.lock().unwrap_or_else(|err| err.into_inner());
    let state = guard.take();
    drop(guard);
    drop(handle);
    state
}

pub(crate) fn chan_new(elem_size: i64, capacity: i32, drop_value: DropFn) -> *mut u8 {
    if elem_size < 0 {
        super::runtime_fail(b"runtime failure: invalid channel element size\n");
    }
    if capacity <= 0 {
        super::runtime_fail(b"runtime failure: invalid channel capacity\n");
    }

    let elem_size = usize::try_from(elem_size).unwrap_or_else(|_| {
        super::runtime_fail(b"runtime failure: invalid channel element size\n")
    });
    let capacity = capacity as usize;
    let Some(buffer_size) = elem_size.checked_mul(capacity) else {
        super::runtime_fail(b"runtime failure: invalid channel capacity\n");
    };

    let handle = memory::alloc(size_of::<usize>());
    let channel = Arc::new(ChannelHandle {
        state: Mutex::new(ChannelState {
            elem_size,
            capacity,
            count: 0,
            head: 0,
            tail: 0,
            closed: false,
            buffer: memory::alloc(buffer_size) as usize,
            drop_value,
        }),
        can_send: Condvar::new(),
        can_recv: Condvar::new(),
    });
    if channels()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .insert(handle as usize, channel)
        .is_some()
    {
        super::runtime_fail(b"runtime failure: channel registry corrupted\n");
    }
    handle
}

/// Removes one owner. The last one drops the buffered values and frees the
/// channel.
///
/// # Safety
///
/// `handle` must be null or a channel that the caller owns a count of.
pub(crate) unsafe fn chan_release(handle: *mut u8) {
    if !unsafe { memory::release(handle) } {
        return;
    }
    let channel = channels()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .remove(&(handle as usize));
    let Some(channel) = channel else {
        super::runtime_fail(b"runtime failure: channel registry corrupted\n");
    };
    let mut state = channel.state.lock().unwrap_or_else(|err| err.into_inner());
    // SAFETY: no owner remains, and the first count slots from head hold
    // initialized values.
    unsafe {
        if let Some(drop_value) = state.drop_value {
            for offset in 0..state.count {
                drop_value(state.slot((state.head + offset) % state.capacity));
            }
        }
        memory::free(state.buffer as *mut u8);
        memory::free(handle);
    }
    state.count = 0;
    state.closed = true;
}

/// Locks the channel when it is ready or the task is canceled.
fn lock_when<'a>(
    channel: &'a Arc<ChannelHandle>,
    changed: &Condvar,
    is_ready: fn(&ChannelState) -> bool,
) -> MutexGuard<'a, ChannelState> {
    loop {
        let state = channel.state.lock().unwrap_or_else(|err| err.into_inner());
        if is_ready(&state) || task_canceled() {
            return state;
        }
        drop(state);

        // The task counts as running again before it takes a value. Otherwise
        // simulated time could move while the task holds the only value.
        let (observed, scope) = (Arc::clone(channel), current_scope());
        simulation::blocking(
            move || {
                scope.as_ref().is_some_and(|scope| scope.is_canceled())
                    || is_ready(&observed.state.lock().unwrap_or_else(|err| err.into_inner()))
            },
            || {
                let mut state = channel.state.lock().unwrap_or_else(|err| err.into_inner());
                while !is_ready(&state) && !task_canceled() {
                    state = tasks::wait(changed, &channel.state, state);
                }
            },
        );
    }
}

/// Moves the value into the channel. The caller keeps ownership when the
/// status is not zero.
pub(crate) fn chan_send(handle: *mut u8, value: *const u8) -> i32 {
    if handle.is_null() {
        return 1;
    }

    let Some(channel) = channel_from_ptr(handle) else {
        return 1;
    };
    let mut state = lock_when(&channel, &channel.can_send, |state| {
        state.closed || state.count < state.capacity
    });
    if state.closed || state.count == state.capacity {
        return 1;
    }

    if state.elem_size > 0 {
        if value.is_null() {
            return 1;
        }
        // SAFETY: the generated caller provides elem_size initialized bytes
        // and the tail slot lies inside the channel buffer.
        unsafe {
            ptr::copy_nonoverlapping(value, state.slot(state.tail), state.elem_size);
        }
    }
    state.tail = (state.tail + 1) % state.capacity;
    state.count += 1;
    channel.can_recv.notify_one();
    0
}

pub(crate) fn chan_recv(handle: *mut u8, out: *mut u8) -> i32 {
    if handle.is_null() {
        return 1;
    }

    let Some(channel) = channel_from_ptr(handle) else {
        return 1;
    };
    let mut state = lock_when(&channel, &channel.can_recv, |state| {
        state.closed || state.count > 0
    });
    if state.count == 0 {
        return 1;
    }

    if state.elem_size > 0 {
        if out.is_null() {
            return 1;
        }
        let slot = state.slot(state.head);
        // SAFETY: out points to elem_size writable bytes by compiler/runtime ABI
        // and the head slot lies inside the channel buffer.
        unsafe {
            ptr::copy_nonoverlapping(slot, out, state.elem_size);
            ptr::write_bytes(slot, 0, state.elem_size);
        }
    }
    state.head = (state.head + 1) % state.capacity;
    state.count -= 1;
    channel.can_send.notify_one();
    0
}

pub(crate) fn chan_close(handle: *mut u8) {
    if handle.is_null() {
        return;
    }

    let Some(channel) = channel_from_ptr(handle) else {
        return;
    };
    let mut state = channel.state.lock().unwrap_or_else(|err| err.into_inner());
    state.closed = true;
    channel.can_send.notify_all();
    channel.can_recv.notify_all();
}

/// Returns whether a validated boolean channel has been closed without
/// consuming a buffered value. Process cancellation uses channel closure as a
/// level-triggered signal so every observer sees the same state.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn cancellation_requested(handle: *mut u8) -> Option<bool> {
    let channel = channel_from_ptr(handle)?;
    let state = channel.state.lock().unwrap_or_else(|err| err.into_inner());
    (state.elem_size == size_of::<bool>()).then_some(state.closed)
}

fn taskgroup_from_ptr<'a>(group: *mut u8) -> &'a TaskgroupHandle {
    let ptr = group.cast::<TaskgroupHandle>();
    if ptr.is_null() {
        super::runtime_fail(b"runtime failure: invalid taskgroup spawn\n");
    }

    // SAFETY: taskgroup handles are created by taskgroup_new with Box::leak and
    // remain valid for the process lifetime.
    unsafe { &*ptr }
}

fn channel_from_ptr(handle: *mut u8) -> Option<Arc<ChannelHandle>> {
    if handle.is_null() {
        return None;
    }
    channels()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .get(&(handle as usize))
        .cloned()
}

/// Joins every task, frees the contexts, and returns the result blocks in
/// spawn order.
fn join_tasks(state: &mut TaskgroupState) -> Vec<*mut u8> {
    let count = state.tasks.len();
    let tasks = std::mem::take(&mut state.tasks);
    let scope = Arc::clone(&state.scope);
    let results = simulation::blocking(
        move || scope.finished_count.load(Ordering::SeqCst) == count,
        || join_all(tasks),
    );
    if !remove_unjoined_tasks(&UNJOINED_TASKS, count) {
        super::runtime_fail(b"runtime failure: task accounting corrupted\n");
    }
    results
}

fn join_all(tasks: Vec<Task>) -> Vec<*mut u8> {
    tasks
        .into_iter()
        .map(|task| {
            task.started.join();
            // SAFETY: the task consumed the context values and has ended.
            unsafe { memory::free(task.context as *mut u8) };
            task.result as *mut u8
        })
        .collect()
}

fn collect_results(mut state: TaskgroupState) -> YarSlice {
    let results = join_tasks(&mut state);
    let len = i32::try_from(results.len())
        .unwrap_or_else(|_| super::runtime_fail(b"runtime failure: invalid taskgroup size\n"));
    if state.elem_size == 0 || results.is_empty() {
        return YarSlice {
            ptr: ptr::null_mut(),
            len,
            cap: len,
        };
    }
    let Some(total_size) = state.elem_size.checked_mul(results.len()) else {
        super::runtime_fail(b"runtime failure: invalid taskgroup size\n");
    };
    let ptr = memory::alloc(total_size);
    for (index, result) in results.into_iter().enumerate() {
        // SAFETY: ptr holds one element per task. The bits move out of the
        // result block, which is then freed.
        unsafe {
            ptr::copy_nonoverlapping(result, ptr.add(index * state.elem_size), state.elem_size);
            memory::free(result);
        }
    }
    YarSlice { ptr, len, cap: len }
}

fn empty_slice() -> YarSlice {
    YarSlice {
        ptr: ptr::null_mut(),
        len: 0,
        cap: 0,
    }
}

pub(crate) fn unjoined_tasks() -> usize {
    UNJOINED_TASKS.load(Ordering::SeqCst)
}

// Rust 1.95 renamed `fetch_update`, and older versions do not have the new name.
#[allow(deprecated)]
fn add_unjoined_tasks(counter: &AtomicUsize, count: usize) -> bool {
    counter
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
            current.checked_add(count)
        })
        .is_ok()
}

#[allow(deprecated)]
fn remove_unjoined_tasks(counter: &AtomicUsize, count: usize) -> bool {
    counter
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
            current.checked_sub(count)
        })
        .is_ok()
}

fn channels() -> &'static Mutex<BTreeMap<usize, Arc<ChannelHandle>>> {
    CHANNELS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskgroup_wait_consumes_and_reclaims_the_handle() {
        let drops_before = TASKGROUP_DROPS.get();
        let handle = taskgroup_new(0, None);

        assert_eq!(taskgroup_wait(handle), empty_slice());
        assert_eq!(TASKGROUP_DROPS.get(), drops_before + 1);
    }

    #[test]
    fn task_accounting_rejects_overflow_and_underflow() {
        let counter = AtomicUsize::new(usize::MAX);
        assert!(!add_unjoined_tasks(&counter, 1));
        assert_eq!(counter.load(Ordering::SeqCst), usize::MAX);

        let counter = AtomicUsize::new(0);
        assert!(!remove_unjoined_tasks(&counter, 1));
        assert_eq!(counter.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn releasing_the_last_owner_removes_the_channel() {
        let handle = chan_new(size_of::<usize>() as i64, 1, None);
        let channel = Arc::downgrade(&channel_from_ptr(handle).unwrap());

        // SAFETY: the test owns the only count.
        unsafe { chan_release(handle) };

        // A parallel test can get a new channel at the same address.
        assert!(
            channel_from_ptr(handle)
                .is_none_or(|current| !std::ptr::eq(Arc::as_ptr(&current), channel.as_ptr()))
        );
    }

    #[test]
    fn closing_a_channel_wakes_a_blocked_sender() {
        use std::sync::mpsc;
        use std::time::Duration;

        let handle = chan_new(size_of::<i32>() as i64, 1, None);
        let first = 17_i32;
        assert_eq!(chan_send(handle, (&first as *const i32).cast()), 0);

        let address = handle as usize;
        let (result_tx, result_rx) = mpsc::channel();
        let sender = thread::spawn(move || {
            let second = 29_i32;
            result_tx
                .send(chan_send(
                    address as *mut u8,
                    (&second as *const i32).cast(),
                ))
                .unwrap();
        });
        assert!(result_rx.recv_timeout(Duration::from_millis(20)).is_err());

        chan_close(handle);

        assert_eq!(result_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 1);
        sender.join().unwrap();
    }

    static BLOCKED_CHANNEL: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn finish_with_seven(_context: *mut u8, result: *mut u8) {
        // SAFETY: the race below stores i32 results.
        unsafe { result.cast::<i32>().write(7) };
    }

    extern "C" fn sleep_for_a_minute(_context: *mut u8, result: *mut u8) {
        let completed = sleep(Duration::from_secs(60));
        // SAFETY: the race below stores i32 results.
        unsafe { result.cast::<i32>().write(i32::from(completed)) };
    }

    extern "C" fn receive_forever(_context: *mut u8, result: *mut u8) {
        let mut received = 0_i32;
        let status = chan_recv(
            BLOCKED_CHANNEL.load(Ordering::SeqCst) as *mut u8,
            (&mut received as *mut i32).cast(),
        );
        // SAFETY: the race below stores i32 results.
        unsafe { result.cast::<i32>().write(status) };
    }

    #[test]
    fn race_returns_the_first_result_and_releases_blocked_losers() {
        let channel = chan_new(size_of::<i32>() as i64, 1, None);
        BLOCKED_CHANNEL.store(channel as usize, Ordering::SeqCst);
        let group = taskgroup_new(size_of::<i32>() as i64, None);
        for entry in [
            sleep_for_a_minute as TaskEntry,
            receive_forever,
            finish_with_seven,
        ] {
            taskgroup_spawn(group, entry as *mut u8, ptr::null_mut());
        }

        let start = Instant::now();
        let winner = race_wait(group);

        assert!(start.elapsed() < Duration::from_secs(30));
        assert_eq!(winner.len, 1);
        // SAFETY: the winner slice holds one i32 result.
        assert_eq!(unsafe { winner.ptr.cast::<i32>().read() }, 7);
        assert!(!task_canceled());
    }

    #[test]
    fn cancellation_reaches_nested_scopes_only() {
        let outer = Scope::nested();
        CURRENT_SCOPE.set(Some(Arc::clone(&outer)));
        let inner = Scope::nested();
        CURRENT_SCOPE.set(None);

        inner.cancel();
        assert!(inner.is_canceled() && !outer.is_canceled());

        CURRENT_SCOPE.set(Some(Arc::clone(&outer)));
        let sibling = Scope::nested();
        CURRENT_SCOPE.set(None);
        outer.cancel();
        assert!(sibling.is_canceled());
    }

    #[test]
    fn cancellation_probe_validates_and_does_not_consume_the_channel() {
        let handle = chan_new(size_of::<bool>() as i64, 1, None);
        assert_eq!(cancellation_requested(handle), Some(false));

        let signal = true;
        assert_eq!(chan_send(handle, (&signal as *const bool).cast()), 0);
        assert_eq!(cancellation_requested(handle), Some(false));

        let channel = channel_from_ptr(handle).unwrap();
        assert_eq!(
            channel
                .state
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .count,
            1
        );

        chan_close(handle);
        assert_eq!(cancellation_requested(handle), Some(true));
        assert_eq!(cancellation_requested(ptr::null_mut()), None);

        let wrong_element_type = chan_new(size_of::<i64>() as i64, 1, None);
        assert_eq!(cancellation_requested(wrong_element_type), None);

        // SAFETY: the test owns the only count.
        unsafe { chan_release(handle) };
        assert_eq!(cancellation_requested(handle), None);
    }

    #[test]
    fn receiving_clears_the_consumed_slot_in_the_managed_buffer() {
        let handle = chan_new(size_of::<usize>() as i64, 2, None);
        let first = 0x1234_5678_usize;
        let second = 0x2345_6789_usize;
        assert_eq!(chan_send(handle, first.to_ne_bytes().as_ptr()), 0);
        assert_eq!(chan_send(handle, second.to_ne_bytes().as_ptr()), 0);

        let mut received = 0_usize;
        assert_eq!(
            chan_recv(handle, (&mut received as *mut usize).cast::<u8>()),
            0
        );

        assert_eq!(received, first);
        assert_eq!(buffer_words(handle), [0, second]);
    }

    fn buffer_words(handle: *mut u8) -> [usize; 2] {
        let channel = channel_from_ptr(handle).unwrap();
        let state = channel.state.lock().unwrap_or_else(|err| err.into_inner());
        // SAFETY: the channel buffer holds two usize slots.
        unsafe { ptr::read(state.buffer as *const [usize; 2]) }
    }
}
