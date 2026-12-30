use std::{mem::MaybeUninit, ptr, thread};

/// Lends the terminal on standard input to a child in its own process group. The
/// kernel stops a process of another group as soon as it reads the terminal.
pub(crate) struct Terminal {
    own_group: i32,
    child_group: i32,
    lent: bool,
    child_stopped: bool,
}

impl Terminal {
    /// Returns `None` when standard input is not the controlling terminal.
    pub(crate) fn lend(child_group: i32) -> Option<Self> {
        // SAFETY: getpgrp only reads the state of this process.
        let own_group = unsafe { libc::getpgrp() };
        foreground_group()?;
        let mut terminal = Self {
            own_group,
            child_group,
            lent: false,
            child_stopped: true,
        };
        terminal.resume_child();
        Some(terminal)
    }

    /// Suspends this job when the child stops, as for Ctrl-Z, and continues the
    /// child when the shell puts this job in the foreground again.
    pub(crate) fn follow_child(&mut self) {
        if let Some(signal) = self.stop_signal() {
            self.child_stopped = true;
            self.take_back();
            // The child can read before it gets the terminal. That is no suspension.
            let too_early = matches!(signal, libc::SIGTTIN | libc::SIGTTOU)
                && foreground_group() == Some(self.own_group);
            if !too_early {
                // SAFETY: group 0 is the group of this process. The kernel ignores
                // the signal if no shell could continue the group.
                unsafe { libc::kill(0, libc::SIGTSTP) };
            }
        }
        self.resume_child();
    }

    /// Ctrl-C reached only the child. Pass it on to the group that lent the terminal.
    pub(crate) fn pass_on_interrupt(self) {
        if self.lent {
            drop(self);
            // SAFETY: group 0 is the group of this process.
            unsafe { libc::kill(0, libc::SIGINT) };
            // The kernel can deliver the signal after kill returns.
            thread::sleep(crate::POLL_INTERVAL);
        }
    }

    fn resume_child(&mut self) {
        if !self.child_stopped || foreground_group() != Some(self.own_group) {
            return;
        }
        self.lent = set_foreground_group(self.child_group);
        self.child_stopped = false;
        // SAFETY: a negative PID targets only the group of the child.
        unsafe { libc::kill(-self.child_group, libc::SIGCONT) };
    }

    fn take_back(&mut self) {
        if self.lent {
            set_foreground_group(self.own_group);
            self.lent = false;
        }
    }

    fn stop_signal(&self) -> Option<i32> {
        let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
        let child = libc::id_t::try_from(self.child_group).ok()?;
        // SAFETY: waitid fills `info`. Without WEXITED it does not reap the child.
        unsafe {
            let result = libc::waitid(
                libc::P_PID,
                child,
                info.as_mut_ptr(),
                libc::WSTOPPED | libc::WNOHANG,
            );
            let info = info.assume_init();
            (result == 0 && info.si_pid() != 0).then(|| info.si_status())
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.take_back();
    }
}

fn foreground_group() -> Option<i32> {
    // SAFETY: tcgetpgrp only reads the state of the terminal.
    let group = unsafe { libc::tcgetpgrp(libc::STDIN_FILENO) };
    (group >= 0).then_some(group)
}

/// A background process gets SIGTTOU for this call unless it blocks the signal.
fn set_foreground_group(group: i32) -> bool {
    let mut blocked = MaybeUninit::<libc::sigset_t>::uninit();
    let mut previous = MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: the signal sets are initialized before they are read, and the mask
    // of this thread is restored.
    unsafe {
        libc::sigemptyset(blocked.as_mut_ptr());
        libc::sigaddset(blocked.as_mut_ptr(), libc::SIGTTOU);
        let mask = libc::SIG_BLOCK;
        if libc::pthread_sigmask(mask, blocked.as_ptr(), previous.as_mut_ptr()) != 0 {
            return false;
        }
        let result = libc::tcsetpgrp(libc::STDIN_FILENO, group);
        libc::pthread_sigmask(libc::SIG_SETMASK, previous.as_ptr(), ptr::null_mut());
        result == 0
    }
}
