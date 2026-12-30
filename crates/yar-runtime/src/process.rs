use std::ffi::OsString;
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
use crate::{YarProcessResult, YarSlice, YarStr};

const HOST_PERMISSION_DENIED: i32 = 2;
const HOST_TIMEOUT: i32 = 5;
const HOST_OUTPUT_LIMIT: i32 = 6;
const HOST_CANCELLED: i32 = 7;

const MAX_PROCESS_TIMEOUT_MILLISECONDS: i64 = 86_400_000;
const MAX_CAPTURE_BYTES: i64 = 67_108_864;

pub(crate) fn process_run(
    argv: *const YarSlice,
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
    let Some(args) = parse_argv(argv) else {
        return HOST_INVALID_ARGUMENT;
    };

    let mut command = Command::new(&args[0]);
    command.args(&args[1..]);
    let scope = super::concurrency::current_scope();
    let task_canceled = || scope.as_ref().is_some_and(|scope| scope.is_canceled());
    let output = {
        output_with_control(command, deadline, capture_limits, || {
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
    argv: *const YarSlice,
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
    let Some(args) = parse_argv(argv) else {
        return HOST_INVALID_ARGUMENT;
    };

    let mut command = Command::new(&args[0]);
    command
        .args(&args[1..])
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
        ProcessError::Start { source, .. }
            if source.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            HOST_PERMISSION_DENIED
        }
        ProcessError::Start { source, .. }
            if matches!(
                source.kind(),
                std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData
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

fn parse_argv(argv: *const YarSlice) -> Option<Vec<OsString>> {
    if argv.is_null() {
        return None;
    }

    // SAFETY: argv is an immutable pointer from generated code.
    let argv = unsafe { *argv };
    if argv.len <= 0 || argv.cap < argv.len || (argv.ptr.is_null() && argv.len != 0) {
        return None;
    }

    // SAFETY: argv.ptr points to argv.len YarStr values by compiler/runtime ABI.
    let values =
        unsafe { std::slice::from_raw_parts(argv.ptr.cast::<YarStr>(), argv.len as usize) };
    let mut result = Vec::with_capacity(values.len());
    for (idx, value) in values.iter().enumerate() {
        let bytes = checked_string_bytes(*value, idx != 0)?;
        result.push(os_string_from_bytes(bytes.to_vec()));
    }
    Some(result)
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
