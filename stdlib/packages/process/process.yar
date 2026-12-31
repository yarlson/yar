package process

pub error Cancelled
pub error IO
pub error InvalidArgument
pub error LimitExceeded
pub error NotFound
pub error PermissionDenied
pub error Timeout

// Command says what to run. The first element of argv is the program. An empty dir
// is the current directory. Each element of env sets a variable, as in
// "NAME=value", or removes one, as in "NAME".
pub struct Command {
    pub argv []str
    pub dir str
    pub env []str
    // Lets a program that run starts ask a question at the terminal.
    pub terminal bool
}

pub struct Result {
    pub exit_code i32
    pub stdout str
    pub stderr str
}

pub struct Limits {
    timeout_milliseconds i64
    max_stdout_bytes i64
    max_stderr_bytes i64
}

pub struct Cancellation {
    signal chan[bool]
}

// Run starts other programs. `main` and tests that list it get the real one.
pub interface Run {
    // run waits for the command and returns what it wrote.
    run(command Command, limits Limits, cancellation Cancellation) !Result
    // run_inherit gives the command the terminal of this program and returns its
    // exit code.
    run_inherit(command Command, timeout_milliseconds i64, cancellation Cancellation) !i32
    // exec replaces this program with the command, so it returns only an error.
    exec(command Command) !void
}

struct SystemRun {}

pub fn system_run() Run {
    return SystemRun{}
}

fn (r SystemRun) run(command Command, limits Limits, cancellation Cancellation) !Result {
    return run(command, limits, cancellation)
}

fn (r SystemRun) run_inherit(command Command, timeout_milliseconds i64, cancellation Cancellation) !i32 {
    return run_inherit(command, timeout_milliseconds, cancellation)
}

fn (r SystemRun) exec(command Command) !void {
    return exec(command)
}

pub fn args() []str {
    panic("process.args intrinsic")
}

pub fn limits(timeout_milliseconds i64, max_stdout_bytes i64, max_stderr_bytes i64) !Limits {
    if timeout_milliseconds <= 0 || timeout_milliseconds > 86400000 ||
        max_stdout_bytes < 0 || max_stdout_bytes > 2147483647 ||
        max_stderr_bytes < 0 || max_stderr_bytes > 2147483647 {
        return error.InvalidArgument
    }
    return Limits{
        timeout_milliseconds: timeout_milliseconds,
        max_stdout_bytes: max_stdout_bytes,
        max_stderr_bytes: max_stderr_bytes,
    }
}

pub fn cancellation() Cancellation {
    return Cancellation{signal: chan_new[bool](1)}
}

pub fn cancel(value Cancellation) void {
    chan_close(value.signal)
}

fn run(command Command, limits Limits, cancellation Cancellation) !Result {
    panic("process.run intrinsic")
}

fn exec(command Command) !void {
    panic("process.exec intrinsic")
}

fn run_inherit(command Command, timeout_milliseconds i64, cancellation Cancellation) !i32 {
    panic("process.run_inherit intrinsic")
}
