//! How tasks run and wait. Each task has a native thread. WebAssembly has no
//! threads: there a task starts when other code waits, and runs on the stack of
//! the code that waits.

#[cfg(not(target_family = "wasm"))]
pub(crate) use native::{Started, start, wait};
#[cfg(target_family = "wasm")]
pub(crate) use single_thread::{Started, run_next, start, wait};

#[cfg(not(target_family = "wasm"))]
mod native {
    use std::io;
    use std::sync::{Condvar, Mutex, MutexGuard};
    use std::thread::{self, JoinHandle};

    pub(crate) struct Started(JoinHandle<()>);

    pub(crate) fn start(run: impl FnOnce() + Send + 'static) -> io::Result<Started> {
        thread::Builder::new().spawn(run).map(Started)
    }

    impl Started {
        pub(crate) fn join(self) {
            self.0
                .join()
                .unwrap_or_else(|_| crate::runtime_fail(b"runtime failure: task panicked\n"));
        }
    }

    pub(crate) fn wait<'a, T>(
        changed: &Condvar,
        _mutex: &'a Mutex<T>,
        guard: MutexGuard<'a, T>,
    ) -> MutexGuard<'a, T> {
        changed.wait(guard).unwrap_or_else(|err| err.into_inner())
    }
}

#[cfg(target_family = "wasm")]
mod single_thread {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::io;
    use std::rc::Rc;
    use std::sync::{Condvar, Mutex, MutexGuard};

    type Pending = (Box<dyn FnOnce()>, Rc<Cell<bool>>);

    thread_local! {
        static PENDING: RefCell<VecDeque<Pending>> = const { RefCell::new(VecDeque::new()) };
    }

    pub(crate) struct Started(Rc<Cell<bool>>);

    pub(crate) fn start(run: impl FnOnce() + 'static) -> io::Result<Started> {
        let ended = Rc::new(Cell::new(false));
        PENDING.with_borrow_mut(|pending| pending.push_back((Box::new(run), Rc::clone(&ended))));
        Ok(Started(ended))
    }

    impl Started {
        /// Runs this task now if it has not started. A task that started has
        /// ended, because the code that waits runs above it on the stack.
        pub(crate) fn join(self) {
            let own = PENDING.with_borrow_mut(|pending| {
                let index = pending
                    .iter()
                    .position(|(_, ended)| Rc::ptr_eq(ended, &self.0))?;
                pending.remove(index)
            });
            if let Some(task) = own {
                run(task);
            }
            if !self.0.get() {
                crate::runtime_fail(b"runtime failure: joined task did not end\n");
            }
        }
    }

    /// Runs the oldest task that has not started, up to its end.
    pub(crate) fn run_next() -> bool {
        let Some(task) = PENDING.with_borrow_mut(VecDeque::pop_front) else {
            return false;
        };
        run(task);
        true
    }

    fn run((run, ended): Pending) {
        let scope = crate::concurrency::current_scope();
        let task = crate::simulation::current_task();
        run();
        crate::simulation::enter_task(task);
        crate::concurrency::enter_scope(scope);
        ended.set(true);
    }

    pub(crate) fn wait<'a, T>(
        _changed: &Condvar,
        mutex: &'a Mutex<T>,
        guard: MutexGuard<'a, T>,
    ) -> MutexGuard<'a, T> {
        drop(guard);
        if !run_next() {
            crate::runtime_fail(
                b"runtime failure: every started task waits, and WebAssembly has no threads to continue one\n",
            );
        }
        mutex.lock().unwrap_or_else(|err| err.into_inner())
    }
}
