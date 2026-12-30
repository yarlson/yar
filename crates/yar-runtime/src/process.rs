use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};
use std::process::{Command, Stdio};
use std::ptr;
use std::time::Duration;

use yar_process_control::{
    CaptureLimits, Deadline, ProcessError, output_with_control, status_with_control,
};

use crate::host::{
    HOST_INVALID_ARGUMENT, HOST_IO, HOST_NOT_FOUND, HOST_OK, checked_string_bytes,
    empty_process_result, string_from_bytes, write_process_result,
};
use crate::{YarCommand, YarProcessResult, YarSlice, YarStr};

const HOST_PERMISSION_DENIED: i32 = 2;
const HOST_TIMEOUT: i32 = 5;
const HOST_OUTPUT_LIMIT: i32 = 6;
const HOST_CANCELLED: i32 = 7;

const MAX_PROCESS_TIMEOUT_MILLISECONDS: i64 = 86_400_000;
/// `len` returns an `i32`.
const MAX_CAPTURE_BYTES: i64 = i32::MAX as i64;

pub(crate) fn process_run(
    command: *const YarCommand,
    timeout_milliseconds: i64,
    max_stdout_bytes: i64,
    max_stderr_bytes: i64,
    cancel: *mut u8,
    out: *mut YarProcessResult,
) -> i32 {
    write_process_result(out, empty_process_result());

    let Some((deadline, capture_limits)) =
        process_limits(timeout_milliseconds, max_stdout_bytes, max_stderr_bytes)
    else {
        return HOST_INVALID_ARGUMENT;
    };
    if super::concurrency::cancellation_requested(cancel).is_none() {
        return HOST_INVALID_ARGUMENT;
    }
    let Some((command, use_terminal)) = parse_command(command) else {
        return HOST_INVALID_ARGUMENT;
    };
    let scope = super::concurrency::current_scope();
    let task_canceled = || scope.as_ref().is_some_and(|scope| scope.is_canceled());
    let output = {
        output_with_control(command, deadline, capture_limits, use_terminal, || {
            // A live call keeps the managed channel token rooted. If the registry
            // invariant is nevertheless lost, fail closed and cancel the child.
            task_canceled() || super::concurrency::cancellation_requested(cancel).unwrap_or(true)
        })
    };
    match output {
        Ok(output) => {
            let std::process::Output {
                status,
                stdout,
                stderr,
            } = output;
            write_process_result(
                out,
                YarProcessResult {
                    exit_code: exit_code(status),
                    stdout: string_from_bytes(&stdout),
                    stderr: string_from_bytes(&stderr),
                },
            );
            HOST_OK
        }
        Err(error) => status_from_process_error(error),
    }
}

pub(crate) fn process_run_inherit(
    command: *const YarCommand,
    timeout_milliseconds: i64,
    cancel: *mut u8,
    out: *mut i32,
) -> i32 {
    if out.is_null() {
        return HOST_IO;
    }
    // SAFETY: out is an out-pointer from generated code.
    unsafe {
        ptr::write(out, 0);
    }

    let Some(deadline) = process_deadline(timeout_milliseconds) else {
        return HOST_INVALID_ARGUMENT;
    };
    if super::concurrency::cancellation_requested(cancel).is_none() {
        return HOST_INVALID_ARGUMENT;
    }
    let Some((mut command, _)) = parse_command(command) else {
        return HOST_INVALID_ARGUMENT;
    };
    command
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let scope = super::concurrency::current_scope();
    let task_canceled = || scope.as_ref().is_some_and(|scope| scope.is_canceled());
    let status = {
        status_with_control(command, deadline, || {
            task_canceled() || super::concurrency::cancellation_requested(cancel).unwrap_or(true)
        })
    };
    match status {
        Ok(status) => {
            // SAFETY: out is an out-pointer from generated code.
            unsafe {
                ptr::write(out, exit_code(status));
            }
            HOST_OK
        }
        Err(error) => status_from_process_error(error),
    }
}

/// Returns only if the program could not start.
pub(crate) fn process_exec(command: *const YarCommand) -> i32 {
    let Some((mut command, _)) = parse_command(command) else {
        return HOST_INVALID_ARGUMENT;
    };
    let _ = io::stdout().flush();
    match replace_process(&mut command).kind() {
        ErrorKind::NotFound => HOST_NOT_FOUND,
        ErrorKind::PermissionDenied => HOST_PERMISSION_DENIED,
        ErrorKind::InvalidInput => HOST_INVALID_ARGUMENT,
        _ => HOST_IO,
    }
}

#[cfg(unix)]
fn replace_process(command: &mut Command) -> io::Error {
    use std::os::unix::process::CommandExt;

    // exec changes the directory and the action for SIGPIPE before it can fail.
    let directory = std::env::current_dir();
    // SAFETY: SIG_DFL runs no code of this program, and the action is restored.
    let pipe_action = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let error = command.exec();
    // SAFETY: this restores the action that signal returned above.
    unsafe { libc::signal(libc::SIGPIPE, pipe_action) };
    if let Ok(directory) = directory {
        let _ = std::env::set_current_dir(directory);
    }
    error
}

/// Windows cannot replace a process, so this one waits and exits like the child.
#[cfg(windows)]
fn replace_process(command: &mut Command) -> io::Error {
    unsafe extern "system" fn leave_to_child(event: u32) -> i32 {
        const CTRL_C_EVENT: u32 = 0;
        const CTRL_BREAK_EVENT: u32 = 1;
        i32::from(matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT))
    }
    // Rust always links kernel32, and a second time would change the library list.
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    // SAFETY: the handler has the type that Windows expects and uses no state.
    unsafe { SetConsoleCtrlHandler(Some(leave_to_child), 1) };
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            // SAFETY: this removes the handler from above.
            unsafe { SetConsoleCtrlHandler(Some(leave_to_child), 0) };
            error
        }
    }
}

fn process_limits(
    timeout_milliseconds: i64,
    max_stdout_bytes: i64,
    max_stderr_bytes: i64,
) -> Option<(Deadline, CaptureLimits)> {
    if !(0..=MAX_CAPTURE_BYTES).contains(&max_stdout_bytes)
        || !(0..=MAX_CAPTURE_BYTES).contains(&max_stderr_bytes)
    {
        return None;
    }
    let deadline = process_deadline(timeout_milliseconds)?;
    let stdout = usize::try_from(max_stdout_bytes).ok()?;
    let stderr = usize::try_from(max_stderr_bytes).ok()?;
    Some((deadline, CaptureLimits::new(stdout, stderr)))
}

fn process_deadline(timeout_milliseconds: i64) -> Option<Deadline> {
    if !(1..=MAX_PROCESS_TIMEOUT_MILLISECONDS).contains(&timeout_milliseconds) {
        return None;
    }
    let timeout = Duration::from_millis(u64::try_from(timeout_milliseconds).ok()?);
    Deadline::after(timeout).ok()
}

fn status_from_process_error(error: ProcessError) -> i32 {
    match error {
        ProcessError::MissingExecutable { .. } => HOST_NOT_FOUND,
        ProcessError::Start { source, .. } if source.kind() == ErrorKind::PermissionDenied => {
            HOST_PERMISSION_DENIED
        }
        ProcessError::Start { source, .. }
            if matches!(
                source.kind(),
                ErrorKind::InvalidInput | ErrorKind::InvalidData
            ) =>
        {
            HOST_INVALID_ARGUMENT
        }
        ProcessError::TimedOut { .. } => HOST_TIMEOUT,
        ProcessError::OutputLimitExceeded { .. } => HOST_OUTPUT_LIMIT,
        ProcessError::Cancelled { .. } => HOST_CANCELLED,
        _ => HOST_IO,
    }
}

/// Returns the command, and whether it can use the terminal.
fn parse_command(command: *const YarCommand) -> Option<(Command, bool)> {
    if command.is_null() {
        return None;
    }
    // SAFETY: command is an immutable pointer from generated code.
    let YarCommand {
        argv,
        dir,
        env,
        terminal,
    } = unsafe { *command };

    let argv = parse_strings(argv)?;
    let (program, args) = argv.split_first()?;
    if program.is_empty() {
        return None;
    }
    let mut command = Command::new(os_string_from_bytes(program.clone()));
    command.args(args.iter().cloned().map(os_string_from_bytes));

    let dir = checked_string_bytes(dir, true)?;
    if !dir.is_empty() {
        command.current_dir(os_string_from_bytes(dir.to_vec()));
    }
    for change in parse_strings(env)? {
        let equals = change.iter().position(|byte| *byte == b'=');
        let name = &change[..equals.unwrap_or(change.len())];
        if name.is_empty() {
            return None;
        }
        let name = os_string_from_bytes(name.to_vec());
        match equals {
            Some(at) => command.env(name, os_string_from_bytes(change[at + 1..].to_vec())),
            None => command.env_remove(name),
        };
    }
    Some((command, terminal != 0))
}

fn parse_strings(values: YarSlice) -> Option<Vec<Vec<u8>>> {
    if values.len == 0 {
        return Some(Vec::new());
    }
    if values.len < 0 || values.cap < values.len || values.ptr.is_null() {
        return None;
    }
    // SAFETY: the compiler/runtime ABI puts values.len YarStr values at values.ptr.
    let values =
        unsafe { std::slice::from_raw_parts(values.ptr.cast::<YarStr>(), values.len as usize) };
    values
        .iter()
        .map(|value| checked_string_bytes(*value, true).map(<[u8]>::to_vec))
        .collect()
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }

    exit_code_from_signal(status)
}

#[cfg(unix)]
fn exit_code_from_signal(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;

    status.signal().map_or(HOST_IO, |signal| 128 + signal)
}

#[cfg(not(unix))]
fn exit_code_from_signal(_status: std::process::ExitStatus) -> i32 {
    HOST_IO
}

#[cfg(unix)]
fn os_string_from_bytes(value: Vec<u8>) -> OsString {
    use std::os::unix::ffi::OsStringExt;

    OsString::from_vec(value)
}

#[cfg(not(unix))]
fn os_string_from_bytes(value: Vec<u8>) -> OsString {
    OsString::from(String::from_utf8_lossy(&value).into_owned())
}
