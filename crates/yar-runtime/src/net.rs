use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::ptr;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use crate::{YarNetAddr, YarStr, handle_registry};

const NET_OK: i32 = 0;
const NET_REFUSED: i32 = 1;
const NET_TIMEOUT: i32 = 2;
const NET_ADDR_IN_USE: i32 = 3;
const NET_CONN_RESET: i32 = 4;
const NET_NOT_FOUND: i32 = 5;
const NET_PERMISSION: i32 = 6;
const NET_INVALID_ARG: i32 = 7;
const NET_IO: i32 = 8;
const NET_CLOSED: i32 = 9;
const MAX_READ_BYTES: i32 = 64 * 1024 * 1024;
const SOCKET_POLL_INITIAL: Duration = Duration::from_millis(1);
const SOCKET_POLL_MAX: Duration = Duration::from_millis(64);

pub(crate) fn listen(host: YarStr, port: i32, out: *mut i64) -> i32 {
    write_out_i64(out, 0);

    let Some(host) = host_string(host, true) else {
        return NET_INVALID_ARG;
    };
    let Some(port) = port_u16(port) else {
        return NET_INVALID_ARG;
    };

    let bind_host = if host.is_empty() { "0.0.0.0" } else { &host };
    match TcpListener::bind((bind_host, port)) {
        Ok(listener) => {
            if let Err(err) = listener.set_nonblocking(true) {
                return status_from_io(err);
            }
            write_out_i64(out, handle_registry::register_listener(listener));
            NET_OK
        }
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn accept(raw_listener: i64, out: *mut i64) -> i32 {
    write_out_i64(out, 0);

    let Some(handle) = handle_registry::listener(raw_listener) else {
        return NET_CLOSED;
    };
    let Some(_accept) = lock_operation(&handle.accept) else {
        return NET_CLOSED;
    };
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }

    let mut poll_delay = SOCKET_POLL_INITIAL;
    loop {
        match handle.listener.accept() {
            Ok((stream, _)) => {
                if handle.closed.load(Ordering::Acquire) {
                    return NET_CLOSED;
                }
                if let Err(err) = stream.set_nonblocking(true) {
                    return status_from_io(err);
                }
                write_out_i64(out, handle_registry::register_connection(stream));
                return NET_OK;
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                if handle.closed.load(Ordering::Acquire) || super::concurrency::task_canceled() {
                    return NET_CLOSED;
                }
                sleep_for_socket(None, &mut poll_delay);
            }
            Err(err) => {
                return if handle.closed.load(Ordering::Acquire) {
                    NET_CLOSED
                } else {
                    status_from_io(err)
                };
            }
        }
    }
}

pub(crate) fn listener_addr(raw_listener: i64, out: *mut YarNetAddr) -> i32 {
    write_out_addr(out, empty_addr());

    let Some(handle) = handle_registry::listener(raw_listener) else {
        return NET_CLOSED;
    };
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }

    match handle.listener.local_addr() {
        Ok(addr) => {
            write_out_addr(out, addr_from_socket_addr(addr));
            NET_OK
        }
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn close_listener(raw_listener: i64) -> i32 {
    let Some(handle) = handle_registry::remove_listener(raw_listener) else {
        return NET_CLOSED;
    };
    handle.wait_for_operations();
    NET_OK
}

/// A `timeout_millis` of 0 leaves the limit to the operating system.
pub(crate) fn connect(host: YarStr, port: i32, timeout_millis: i32, out: *mut i64) -> i32 {
    write_out_i64(out, 0);

    let Some(host) = host_string(host, false) else {
        return NET_INVALID_ARG;
    };
    let Some(port) = port_u16(port) else {
        return NET_INVALID_ARG;
    };

    let Ok(timeout_millis) = u64::try_from(timeout_millis) else {
        return NET_INVALID_ARG;
    };
    let deadline =
        (timeout_millis > 0).then(|| Instant::now() + Duration::from_millis(timeout_millis));

    match interruptible(deadline, move || TcpStream::connect((host.as_str(), port))) {
        Some(Ok(stream)) => {
            if let Err(err) = stream.set_nonblocking(true) {
                return status_from_io(err);
            }
            write_out_i64(out, handle_registry::register_connection(stream));
            NET_OK
        }
        Some(Err(err)) => status_from_io(err),
        None => NET_CLOSED,
    }
}

pub(crate) fn read(raw_conn: i64, max_bytes: i32, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let Some(handle) = handle_registry::connection(raw_conn) else {
        return NET_CLOSED;
    };
    if !valid_read_size(max_bytes) {
        return NET_INVALID_ARG;
    }
    let Some(_read) = lock_operation(&handle.read) else {
        return NET_CLOSED;
    };
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }

    let mut buffer = vec![0; max_bytes as usize];
    let deadline = operation_deadline(
        handle.read_timeout_millis.load(Ordering::Acquire),
        fixed_deadline(&handle.read_fixed_deadline),
    );
    let mut poll_delay = SOCKET_POLL_INITIAL;
    loop {
        if let Some(status) = socket_status(&handle, deadline) {
            return status;
        }
        match (&handle.stream).read(&mut buffer) {
            Ok(bytes_read) => {
                if handle.closed.load(Ordering::Acquire) {
                    return NET_CLOSED;
                }
                write_out_str(out, string_from_bytes(&buffer[..bytes_read]));
                return NET_OK;
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                sleep_for_socket(deadline, &mut poll_delay);
            }
            Err(err) => return status_from_connection_io(&handle, err),
        }
    }
}

pub(crate) fn write(raw_conn: i64, data: YarStr, out: *mut i32) -> i32 {
    write_out_i32(out, 0);
    let Some(handle) = handle_registry::connection(raw_conn) else {
        return NET_CLOSED;
    };
    let Some(data) = checked_bytes(data, true) else {
        return NET_INVALID_ARG;
    };
    if data.len() > i32::MAX as usize {
        return NET_INVALID_ARG;
    }

    let Some(_write) = lock_operation(&handle.write) else {
        return NET_CLOSED;
    };
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }
    if data.is_empty() {
        return NET_OK;
    }

    let deadline = operation_deadline(
        handle.write_timeout_millis.load(Ordering::Acquire),
        fixed_deadline(&handle.write_fixed_deadline),
    );
    let mut poll_delay = SOCKET_POLL_INITIAL;
    loop {
        if let Some(status) = socket_status(&handle, deadline) {
            return status;
        }
        match write_once(&mut &handle.stream, data) {
            Ok(bytes_written) => {
                if handle.closed.load(Ordering::Acquire) {
                    return NET_CLOSED;
                }
                write_out_i32(out, bytes_written as i32);
                return NET_OK;
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                sleep_for_socket(deadline, &mut poll_delay);
            }
            Err(err) => return status_from_connection_io(&handle, err),
        }
    }
}

fn valid_read_size(max_bytes: i32) -> bool {
    (1..=MAX_READ_BYTES).contains(&max_bytes)
}

fn write_once(writer: &mut impl Write, data: &[u8]) -> io::Result<usize> {
    writer.write(data)
}

pub(crate) fn close(raw_conn: i64) -> i32 {
    let Some(handle) = handle_registry::remove_connection(raw_conn) else {
        return NET_CLOSED;
    };
    let _ = handle.stream.shutdown(Shutdown::Both);
    handle.wait_for_operations();
    NET_OK
}

pub(crate) fn shutdown_write(raw_conn: i64) -> i32 {
    let Some(handle) = handle_registry::connection(raw_conn) else {
        return NET_CLOSED;
    };
    let Some(_write) = lock_operation(&handle.write) else {
        return NET_CLOSED;
    };
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }
    handle
        .stream
        .shutdown(Shutdown::Write)
        .map_or_else(status_from_io, |_| NET_OK)
}

pub(crate) fn local_addr(raw_conn: i64, out: *mut YarNetAddr) -> i32 {
    conn_addr(raw_conn, out, TcpStream::local_addr)
}

pub(crate) fn remote_addr(raw_conn: i64, out: *mut YarNetAddr) -> i32 {
    conn_addr(raw_conn, out, TcpStream::peer_addr)
}

pub(crate) fn set_read_deadline(raw_conn: i64, millis: i32) -> i32 {
    set_deadline(raw_conn, millis, |handle| &handle.read_timeout_millis)
}

pub(crate) fn set_write_deadline(raw_conn: i64, millis: i32) -> i32 {
    set_deadline(raw_conn, millis, |handle| &handle.write_timeout_millis)
}

pub(crate) fn set_read_deadline_after(raw_conn: i64, millis: i32) -> i32 {
    set_fixed_deadline(raw_conn, millis, |handle| &handle.read_fixed_deadline)
}

pub(crate) fn set_write_deadline_after(raw_conn: i64, millis: i32) -> i32 {
    set_fixed_deadline(raw_conn, millis, |handle| &handle.write_fixed_deadline)
}

pub(crate) fn resolve(host: YarStr, port: i32, out: *mut YarNetAddr) -> i32 {
    write_out_addr(out, empty_addr());

    let Some(host) = host_string(host, false) else {
        return NET_INVALID_ARG;
    };
    let Some(port) = port_u16(port) else {
        return NET_INVALID_ARG;
    };

    match interruptible(None, move || (host.as_str(), port).to_socket_addrs()) {
        Some(Ok(mut addrs)) => match addrs.next() {
            Some(addr) => {
                write_out_addr(out, addr_from_socket_addr(addr));
                NET_OK
            }
            None => NET_NOT_FOUND,
        },
        Some(Err(_)) => NET_NOT_FOUND,
        None => NET_CLOSED,
    }
}

fn conn_addr(
    raw_conn: i64,
    out: *mut YarNetAddr,
    addr_fn: fn(&TcpStream) -> io::Result<SocketAddr>,
) -> i32 {
    write_out_addr(out, empty_addr());

    let Some(handle) = handle_registry::connection(raw_conn) else {
        return NET_CLOSED;
    };
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }

    match addr_fn(&handle.stream) {
        Ok(addr) => {
            write_out_addr(out, addr_from_socket_addr(addr));
            NET_OK
        }
        Err(err) => status_from_io(err),
    }
}

fn set_deadline(
    raw_conn: i64,
    millis: i32,
    timeout_field: fn(&handle_registry::ConnectionState) -> &std::sync::atomic::AtomicU64,
) -> i32 {
    let Some(handle) = handle_registry::connection(raw_conn) else {
        return NET_CLOSED;
    };
    if millis < 0 {
        return NET_INVALID_ARG;
    }
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }

    timeout_field(&handle).store(millis as u64, Ordering::Release);
    if handle.closed.load(Ordering::Acquire) {
        NET_CLOSED
    } else {
        NET_OK
    }
}

fn set_fixed_deadline(
    raw_conn: i64,
    millis: i32,
    deadline_field: fn(&handle_registry::ConnectionState) -> &std::sync::Mutex<Option<Instant>>,
) -> i32 {
    let Some(handle) = handle_registry::connection(raw_conn) else {
        return NET_CLOSED;
    };
    if millis < 0 {
        return NET_INVALID_ARG;
    }
    if handle.closed.load(Ordering::Acquire) {
        return NET_CLOSED;
    }

    let deadline = (millis != 0).then(|| Instant::now() + Duration::from_millis(millis as u64));
    *deadline_field(&handle)
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = deadline;
    if handle.closed.load(Ordering::Acquire) {
        NET_CLOSED
    } else {
        NET_OK
    }
}

fn fixed_deadline(deadline: &std::sync::Mutex<Option<Instant>>) -> Option<Instant> {
    *deadline.lock().unwrap_or_else(|err| err.into_inner())
}

fn operation_deadline(timeout_millis: u64, fixed: Option<Instant>) -> Option<Instant> {
    match (socket_deadline(timeout_millis), fixed) {
        (Some(timeout), Some(fixed)) => Some(timeout.min(fixed)),
        (Some(timeout), None) => Some(timeout),
        (None, fixed) => fixed,
    }
}

fn socket_deadline(millis: u64) -> Option<Instant> {
    (millis != 0).then(|| Instant::now() + Duration::from_millis(millis))
}

fn socket_status(
    handle: &handle_registry::ConnectionLease,
    deadline: Option<Instant>,
) -> Option<i32> {
    if handle.closed.load(Ordering::Acquire) || super::concurrency::task_canceled() {
        return Some(NET_CLOSED);
    }
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Some(NET_TIMEOUT);
    }
    None
}

/// Takes an operation lock, or returns `None` if the task is canceled first.
fn lock_operation(lock: &Mutex<()>) -> Option<MutexGuard<'_, ()>> {
    if super::concurrency::current_scope().is_none() {
        return Some(lock.lock().unwrap_or_else(|err| err.into_inner()));
    }
    let mut poll_delay = SOCKET_POLL_INITIAL;
    loop {
        match lock.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(err)) => return Some(err.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
        if super::concurrency::task_canceled() {
            return None;
        }
        sleep_for_socket(None, &mut poll_delay);
    }
}

/// Runs a system call that cannot be interrupted, or returns `None` if the task
/// is canceled first. At the deadline, the result is `TimedOut`. An abandoned
/// call ends on its own thread, and its result is dropped.
fn interruptible<T: Send + 'static>(
    deadline: Option<Instant>,
    operation: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Option<io::Result<T>> {
    if cfg!(target_family = "wasm")
        || deadline.is_none() && super::concurrency::current_scope().is_none()
    {
        return Some(operation());
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    let worker = thread::Builder::new().spawn(move || {
        let _ = sender.send(operation());
    });
    if let Err(err) = worker {
        return Some(Err(err));
    }
    let mut poll_delay = SOCKET_POLL_INITIAL;
    loop {
        match receiver.recv_timeout(poll_delay) {
            Ok(result) => return Some(result),
            Err(RecvTimeoutError::Disconnected) => {
                return Some(Err(io::ErrorKind::BrokenPipe.into()));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if super::concurrency::task_canceled() {
            return None;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Some(Err(io::ErrorKind::TimedOut.into()));
        }
        poll_delay = poll_delay.saturating_mul(2).min(SOCKET_POLL_MAX);
    }
}

fn sleep_for_socket(deadline: Option<Instant>, poll_delay: &mut Duration) {
    let delay = deadline.map_or(*poll_delay, |deadline| {
        (*poll_delay).min(deadline.saturating_duration_since(Instant::now()))
    });
    if !delay.is_zero() {
        thread::sleep(delay);
    }
    *poll_delay = poll_delay.saturating_mul(2).min(SOCKET_POLL_MAX);
}

fn status_from_connection_io(handle: &handle_registry::ConnectionLease, err: io::Error) -> i32 {
    if handle.closed.load(Ordering::Acquire) {
        NET_CLOSED
    } else {
        status_from_io(err)
    }
}

fn host_string(value: YarStr, allow_empty: bool) -> Option<String> {
    let bytes = checked_bytes(value, allow_empty)?;
    if bytes.contains(&0) {
        return None;
    }
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn checked_bytes(value: YarStr, allow_empty: bool) -> Option<&'static [u8]> {
    if value.len < 0 || (value.ptr.is_null() && value.len != 0) {
        return None;
    }
    if !allow_empty && value.len == 0 {
        return None;
    }
    Some(unsafe { string_bytes(value) })
}

unsafe fn string_bytes<'a>(value: YarStr) -> &'a [u8] {
    if value.len == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(value.ptr.cast_const(), value.len as usize) }
}

fn port_u16(port: i32) -> Option<u16> {
    u16::try_from(port).ok()
}

fn addr_from_socket_addr(addr: SocketAddr) -> YarNetAddr {
    YarNetAddr {
        host: string_from_bytes(addr_host_bytes(addr.ip()).as_bytes()),
        port: i32::from(addr.port()),
    }
}

fn addr_host_bytes(addr: IpAddr) -> String {
    match addr {
        IpAddr::V4(addr) => addr.to_string(),
        IpAddr::V6(addr) => addr.to_string(),
    }
}

fn string_from_bytes(value: &[u8]) -> YarStr {
    if value.is_empty() {
        return empty_str();
    }

    let ptr = super::memory::alloc(value.len());
    // SAFETY: ptr points to value.len() writable bytes allocated above.
    unsafe {
        ptr::copy_nonoverlapping(value.as_ptr(), ptr, value.len());
    }
    YarStr {
        ptr,
        len: value.len() as i64,
    }
}

fn empty_str() -> YarStr {
    YarStr {
        ptr: ptr::null_mut(),
        len: 0,
    }
}

fn empty_addr() -> YarNetAddr {
    YarNetAddr {
        host: empty_str(),
        port: 0,
    }
}

fn write_out_str(out: *mut YarStr, value: YarStr) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn write_out_addr(out: *mut YarNetAddr, value: YarNetAddr) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn write_out_i32(out: *mut i32, value: i32) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn write_out_i64(out: *mut i64, value: i64) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn status_from_io(err: io::Error) -> i32 {
    match err.kind() {
        // WASI has no sockets, whatever the arguments are.
        io::ErrorKind::Unsupported if cfg!(target_family = "wasm") => NET_IO,
        io::ErrorKind::ConnectionRefused => NET_REFUSED,
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => NET_TIMEOUT,
        io::ErrorKind::AddrInUse => NET_ADDR_IN_USE,
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => NET_CONN_RESET,
        io::ErrorKind::NotFound | io::ErrorKind::AddrNotAvailable => NET_NOT_FOUND,
        io::ErrorKind::PermissionDenied => NET_PERMISSION,
        io::ErrorKind::InvalidInput
        | io::ErrorKind::InvalidData
        | io::ErrorKind::NotConnected
        | io::ErrorKind::Unsupported => NET_INVALID_ARG,
        _ => NET_IO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct PartialWriter;

    impl Write for PartialWriter {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            Ok(buffer.len().min(3))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn networking_write_once_reports_partial_progress() {
        assert_eq!(write_once(&mut PartialWriter, b"abcdef").unwrap(), 3);
    }

    extern "C" fn finish_now(_ctx: *mut u8, _result: *mut u8) {}

    extern "C" fn blocked_call(_ctx: *mut u8, _result: *mut u8) {
        let result = interruptible(None, || {
            thread::sleep(Duration::from_secs(30));
            Ok(())
        });
        assert!(result.is_none());
    }

    #[test]
    fn race_cancellation_ends_an_uninterruptible_call() {
        use crate::concurrency::{race_wait, taskgroup_new, taskgroup_spawn};

        let start = Instant::now();
        let group = taskgroup_new(0, None);
        taskgroup_spawn(group, blocked_call as *mut u8, ptr::null_mut());
        taskgroup_spawn(group, finish_now as *mut u8, ptr::null_mut());
        race_wait(group);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_deadline_ends_an_uninterruptible_call() {
        let start = Instant::now();
        let result = interruptible(Some(start + Duration::from_millis(50)), || {
            thread::sleep(Duration::from_secs(30));
            Ok(())
        });
        assert_eq!(result.unwrap().unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn networking_read_limit_includes_the_exact_maximum() {
        assert!(!valid_read_size(0));
        assert!(valid_read_size(MAX_READ_BYTES));
        assert!(!valid_read_size(MAX_READ_BYTES + 1));
    }
}
