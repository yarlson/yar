mod concurrency;
mod filesystem;
mod handle_registry;
mod host;
mod map;
mod memory;
mod net;
#[cfg(not(target_family = "wasm"))]
mod process;
mod simulation;
mod string;
mod string_builder;
mod tasks;
mod time;
#[cfg(target_family = "wasm")]
mod wasm;

use std::io::{self, IsTerminal, Write};
use std::ptr;
use std::sync::{Mutex, TryLockError};

static STDOUT_WRITE: Mutex<()> = Mutex::new(());
static STDERR_WRITE: Mutex<()> = Mutex::new(());

#[cfg(target_family = "wasm")]
use wasm as process;
#[cfg(target_family = "wasm")]
use wasm::yar_runtime_exit_immediately;

#[cfg(not(target_family = "wasm"))]
unsafe extern "C" {
    fn yar_runtime_exit_immediately(status: i32) -> !;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct YarStr {
    pub ptr: *mut u8,
    pub len: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct YarSlice {
    pub ptr: *mut u8,
    pub len: i32,
    pub cap: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct YarDirEntry {
    pub name: YarStr,
    pub is_dir: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct YarCommand {
    pub argv: YarSlice,
    pub dir: YarStr,
    /// `NAME=value` sets a variable, and `NAME` removes it.
    pub env: YarSlice,
    pub terminal: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct YarProcessResult {
    pub exit_code: i32,
    pub stdout: YarStr,
    pub stderr: YarStr,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct YarNetAddr {
    pub host: YarStr,
    pub port: i32,
}

fn write_all_locked(lock: &Mutex<()>, mut out: impl Write, data: *const u8, len: i64, flush: bool) {
    if data.is_null() || len <= 0 {
        return;
    }

    let Ok(len) = usize::try_from(len) else {
        runtime_fail(b"runtime failure: invalid write length\n");
    };

    // SAFETY: The generated program passes a pointer/length pair for a live Yar
    // string. Invalid pairs are a compiler/runtime ABI violation.
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    let _guard = lock.lock().unwrap_or_else(|err| err.into_inner());
    let _ = out.write_all(bytes);
    if flush {
        let _ = out.flush();
    }
}

fn runtime_fail(message: &[u8]) -> ! {
    write_fatal_message(message);
    // SAFETY: the C11 shim terminates the complete process without running
    // shutdown handlers while other runtime threads may still be active.
    unsafe { yar_runtime_exit_immediately(1) }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_print(data: *const u8, len: i64) {
    write_all_locked(&STDOUT_WRITE, io::stdout(), data, len, false);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_eprint(data: *const u8, len: i64) {
    write_all_locked(&STDERR_WRITE, io::stderr(), data, len, true);
}

/// Like `yar_print`, but writes at once and returns 1 if that failed.
#[unsafe(no_mangle)]
pub extern "C" fn yar_stdio_write(data: *const YarStr) -> i32 {
    let data = read_abi_in(data);
    let bytes = match usize::try_from(data.len) {
        Ok(0) => &[],
        // SAFETY: the generated program passes a live Yar string.
        Ok(len) if !data.ptr.is_null() => unsafe { std::slice::from_raw_parts(data.ptr, len) },
        _ => runtime_fail(b"runtime failure: invalid write length\n"),
    };
    let _guard = STDOUT_WRITE.lock().unwrap_or_else(|err| err.into_inner());
    let mut out = io::stdout();
    let written = without_pipe_signal(|| out.write_all(bytes).and_then(|()| out.flush()));
    i32::from(written.is_err())
}

#[cfg(not(unix))]
fn without_pipe_signal(write: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    write()
}

/// Runs `write` so that a closed pipe is an error and does not end the program.
/// The signal is ignored and not blocked, because macOS can give it to any thread.
#[cfg(unix)]
fn without_pipe_signal(write: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    // SAFETY: SIG_IGN runs no code of this program.
    let previous = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let written = write();
    // After this error, the flush at the exit must not end the program either.
    if !matches!(&written, Err(err) if err.kind() == io::ErrorKind::BrokenPipe) {
        // SAFETY: this restores the action that signal returned above.
        unsafe { libc::signal(libc::SIGPIPE, previous) };
    }
    written
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_stdio_is_terminal(stream: i32) -> u8 {
    u8::from(match stream {
        0 => io::stdin().is_terminal(),
        1 => io::stdout().is_terminal(),
        2 => io::stderr().is_terminal(),
        _ => false,
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_panic(data: *const u8, len: i64) -> ! {
    panic_immediately(data, len)
}

fn panic_immediately(data: *const u8, len: i64) -> ! {
    if !data.is_null()
        && len > 0
        && let Ok(len) = usize::try_from(len)
    {
        // SAFETY: The generated program passes a live Yar string pair.
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        write_fatal_message(bytes);
    }
    // SAFETY: the C11 shim terminates the complete process without running
    // shutdown handlers while other runtime threads may still be active.
    unsafe { yar_runtime_exit_immediately(1) }
}

fn write_fatal_message(message: &[u8]) {
    // A fatal path reached while tasks are active must not perform potentially
    // blocking OS output before whole-process termination. Single-threaded
    // failures preserve the ordinary diagnostic contract.
    if !cfg!(target_family = "wasm") && concurrency::unjoined_tasks() != 0 {
        return;
    }
    let _guard = match STDERR_WRITE.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(err)) => err.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    let mut stderr = io::stderr();
    let _ = stderr.write_all(message);
    let _ = stderr.flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_trap_oom() -> ! {
    runtime_fail(b"runtime failure: out of memory\n");
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_pointer_check(pointer: *const u8) {
    if pointer.is_null() {
        runtime_fail(b"runtime failure: nil pointer dereference\n");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_alloc(size: i64) -> *mut u8 {
    let Ok(size) = usize::try_from(size) else {
        runtime_fail(b"runtime failure: invalid allocation size\n");
    };
    memory::alloc(size)
}

/// Frees a block that has one owner. The caller drops its contents first.
///
/// # Safety
///
/// `data` must be null or a live block from `yar_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_free(data: *mut u8) {
    unsafe { memory::free(data) };
}

/// # Safety
///
/// `data` must be null, string literal data, or live string data or a live
/// channel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_retain(data: *mut u8) {
    unsafe { memory::retain(data) };
}

/// # Safety
///
/// `data` must be null, string literal data, or live string data that the
/// caller owns a count of.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_str_release(data: *mut u8) {
    unsafe { string::release(YarStr { ptr: data, len: 0 }) };
}

/// # Safety
///
/// `handle` must be null or a live channel that the caller owns a count of.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_chan_release(handle: *mut u8) {
    unsafe { concurrency::chan_release(handle) };
}

/// # Safety
///
/// `map_ptr` must be null or a live map.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_map_free(map_ptr: *mut u8) {
    unsafe { map::free(map_ptr) };
}

/// # Safety
///
/// `map_ptr` must be a live map.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_map_clone(map_ptr: *mut u8) -> *mut u8 {
    unsafe { map::clone(map_ptr) }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_str_slice(data: *const u8, len: i64, out: *mut YarStr) {
    require_abi_out(out);
    write_abi_out(out, string::substring(data, len));
}

/// # Safety
///
/// `data` must be null or a solely owned box that holds `count` values of
/// `size` bytes for `drop_value`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_box_drop(
    data: *mut u8,
    count: i64,
    size: i64,
    drop_value: memory::DropFn,
) {
    unsafe { memory::drop_box(data, abi_size(count), abi_size(size), drop_value) };
}

/// # Safety
///
/// `data` must be null or hold `count` values of `size` bytes for `clone_value`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yar_box_clone(
    data: *mut u8,
    count: i64,
    size: i64,
    clone_value: memory::CloneFn,
) -> *mut u8 {
    unsafe { memory::clone_box(data, abi_size(count), abi_size(size), clone_value) }
}

fn abi_size(size: i64) -> usize {
    usize::try_from(size)
        .unwrap_or_else(|_| runtime_fail(b"runtime failure: invalid allocation size\n"))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_main_exit() {
    let _guard = STDOUT_WRITE.lock().unwrap_or_else(|err| err.into_inner());
    let _ = io::stdout().flush();
    memory::check_exit();
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_taskgroup_new(elem_size: i64, drop_result: memory::DropFn) -> *mut u8 {
    concurrency::taskgroup_new(elem_size, drop_result)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_taskgroup_spawn(group: *mut u8, entry: *mut u8, ctx: *mut u8) {
    concurrency::taskgroup_spawn(group, entry, ctx);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_task_start(entry: *mut u8, ctx: *mut u8) -> *mut u8 {
    concurrency::task_start(entry, ctx)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_task_release(task: *mut u8) {
    concurrency::task_release(task);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_taskgroup_wait(group: *mut u8, out: *mut YarSlice) {
    require_abi_out(out);
    write_abi_out(out, concurrency::taskgroup_wait(group));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_race_wait(group: *mut u8, out: *mut YarSlice) {
    require_abi_out(out);
    write_abi_out(out, concurrency::race_wait(group));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_chan_new(
    elem_size: i64,
    capacity: i32,
    drop_value: memory::DropFn,
) -> *mut u8 {
    concurrency::chan_new(elem_size, capacity, drop_value)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_chan_send(handle: *mut u8, value: *const u8) -> i32 {
    concurrency::chan_send(handle, value)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_chan_recv(handle: *mut u8, out: *mut u8) -> i32 {
    require_abi_out(out);
    concurrency::chan_recv(handle, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_chan_close(handle: *mut u8) {
    concurrency::chan_close(handle);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_set_args(argc: i32, argv: *mut *mut std::ffi::c_char) {
    host::set_args(argc, argv);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_shift_fail(count: i64, width: i32) {
    runtime_fail(
        format!(
            "runtime failure: shift count {count} is not from 0 to {}\n",
            width - 1
        )
        .as_bytes(),
    )
}

fn check_integer_divrem(dividend: i64, divisor: i64, min: i64) {
    if divisor == 0 {
        runtime_fail(b"runtime failure: integer division or remainder by zero\n");
    }
    if dividend == min && divisor == -1 {
        runtime_fail(b"runtime failure: integer division or remainder overflow\n");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_i32_divrem_check(dividend: i32, divisor: i32) {
    check_integer_divrem(i64::from(dividend), i64::from(divisor), i64::from(i32::MIN));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_i64_divrem_check(dividend: i64, divisor: i64) {
    check_integer_divrem(dividend, divisor, i64::MIN);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_array_index_check(index: i64, len: i64) {
    if index < 0 || index >= len {
        runtime_fail(b"runtime failure: array index out of range\n");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_slice_index_check(index: i64, len: i64) {
    if index < 0 || index >= len {
        runtime_fail(b"runtime failure: slice index out of range\n");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_slice_range_check(start: i64, end: i64, len: i64) {
    if start < 0 || end < start || end > len {
        runtime_fail(b"runtime failure: slice range out of bounds\n");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_str_index_check(index: i64, len: i64) {
    if index < 0 || index >= len {
        runtime_fail(b"runtime failure: string index out of range\n");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_str_equal(a_ptr: *const u8, a_len: i64, b_ptr: *const u8, b_len: i64) -> i32 {
    string::equal(a_ptr, a_len, b_ptr, b_len)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_str_concat(
    a_ptr: *const u8,
    a_len: i64,
    b_ptr: *const u8,
    b_len: i64,
    out: *mut YarStr,
) {
    require_abi_out(out);
    write_abi_out(out, string::concat(a_ptr, a_len, b_ptr, b_len));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_str_from_byte(value: i32, out: *mut YarStr) {
    require_abi_out(out);
    if !(0..=255).contains(&value) {
        runtime_fail(b"runtime failure: byte value out of range\n");
    }

    let ptr = memory::alloc(1);
    // SAFETY: alloc_bytes returned one writable byte or terminated.
    unsafe {
        ptr::write(ptr, value as u8);
    }
    write_abi_out(out, YarStr { ptr, len: 1 });
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_to_str_i32(value: i32, out: *mut YarStr) {
    require_abi_out(out);
    write_abi_out(out, string::from_owned(value.to_string()));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_to_str_i64(value: i64, out: *mut YarStr) {
    require_abi_out(out);
    write_abi_out(out, string::from_owned(value.to_string()));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_map_new(
    key_kind: i32,
    key_size: i32,
    value_size: i32,
    drop_value: memory::DropFn,
    clone_value: memory::CloneFn,
) -> *mut u8 {
    map::new(key_kind, key_size, value_size, drop_value, clone_value)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_map_set(map_ptr: *mut u8, key: *const u8, value: *const u8) {
    map::set(map_ptr, key, value);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_map_find(map_ptr: *mut u8, key: *const u8) -> *mut u8 {
    map::find(map_ptr, key)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_map_has(map_ptr: *mut u8, key: *const u8) -> i32 {
    map::has(map_ptr, key)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_map_delete(map_ptr: *mut u8, key: *const u8) {
    map::delete(map_ptr, key);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_map_len(map_ptr: *mut u8) -> i32 {
    map::len(map_ptr)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_map_keys(map_ptr: *mut u8, out: *mut YarSlice) {
    require_abi_out(out);
    write_abi_out(out, map::keys(map_ptr));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_sb_new() -> i64 {
    string_builder::new()
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_sb_write(handle: i64, data: *const u8, data_len: i64) {
    string_builder::write(handle, data, data_len);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_sb_string(handle: i64, out: *mut YarStr) {
    require_abi_out(out);
    write_abi_out(out, string_builder::string(handle));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_sb_finish(handle: i64, out: *mut YarStr) {
    require_abi_out(out);
    write_abi_out(out, string_builder::finish(handle));
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_sb_discard(handle: i64) {
    string_builder::discard(handle);
}

fn require_abi_out<T>(out: *mut T) {
    if out.is_null() {
        runtime_fail(b"runtime failure: invalid ABI output pointer\n");
    }
}

fn write_abi_out<T>(out: *mut T, value: T) {
    require_abi_out(out);
    // SAFETY: generated code provides writable storage for the exact repr(C)
    // result type declared by the runtime ABI.
    unsafe { ptr::write(out, value) };
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_process_args(out: *mut YarSlice) {
    require_abi_out(out);
    host::process_args(out);
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_env_lookup(name: *const YarStr, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    host::env_lookup(read_abi_in(name), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_process_run(
    command: *const YarCommand,
    timeout_milliseconds: i64,
    max_stdout_bytes: i64,
    max_stderr_bytes: i64,
    cancel: *mut u8,
    out: *mut YarProcessResult,
) -> i32 {
    require_abi_out(out);
    process::process_run(
        command,
        timeout_milliseconds,
        max_stdout_bytes,
        max_stderr_bytes,
        cancel,
        out,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_process_run_inherit(
    command: *const YarCommand,
    timeout_milliseconds: i64,
    cancel: *mut u8,
    out: *mut i32,
) -> i32 {
    require_abi_out(out);
    process::process_run_inherit(command, timeout_milliseconds, cancel, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_process_exec(command: *const YarCommand) -> i32 {
    process::process_exec(command)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_read_file(path: *const YarStr, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    filesystem::read_file(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_write_file(path: *const YarStr, data: *const YarStr) -> i32 {
    filesystem::write_file(read_abi_in(path), read_abi_in(data))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_read_dir(path: *const YarStr, out: *mut YarSlice) -> i32 {
    require_abi_out(out);
    filesystem::read_dir(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_stat(path: *const YarStr, kind_out: *mut i32) -> i32 {
    require_abi_out(kind_out);
    filesystem::stat(read_abi_in(path), kind_out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_lstat(path: *const YarStr, kind_out: *mut i32) -> i32 {
    require_abi_out(kind_out);
    filesystem::lstat(read_abi_in(path), kind_out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_symlink(target: *const YarStr, path: *const YarStr) -> i32 {
    filesystem::symlink(read_abi_in(target), read_abi_in(path))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_read_link(path: *const YarStr, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    filesystem::read_link(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_real_path(path: *const YarStr, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    filesystem::real_path(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_file_id(path: *const YarStr, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    filesystem::file_id(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_mkdir_all(path: *const YarStr) -> i32 {
    filesystem::mkdir_all(read_abi_in(path))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_remove_all(path: *const YarStr) -> i32 {
    filesystem::remove_all(read_abi_in(path))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_temp_dir(prefix: *const YarStr, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    filesystem::temp_dir(read_abi_in(prefix), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_open_read(path: *const YarStr, out: *mut i64) -> i32 {
    require_abi_out(out);
    filesystem::open_read(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_open_write(path: *const YarStr, out: *mut i64) -> i32 {
    require_abi_out(out);
    filesystem::open_write(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_read_handle(handle: i64, max_bytes: i32, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    filesystem::read_handle(handle, max_bytes, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_write_handle(handle: i64, data: *const YarStr, out: *mut i32) -> i32 {
    require_abi_out(out);
    filesystem::write_handle(handle, read_abi_in(data), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_close_handle(handle: i64) -> i32 {
    filesystem::close_handle(handle)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_open_shared(path: *const YarStr, out: *mut i64) -> i32 {
    require_abi_out(out);
    filesystem::open_shared(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_read_at(
    handle: i64,
    offset: i64,
    max_bytes: i32,
    out: *mut YarStr,
) -> i32 {
    require_abi_out(out);
    filesystem::read_at(handle, offset, max_bytes, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_append(handle: i64, data: *const YarStr) -> i32 {
    filesystem::append(handle, read_abi_bytes(data))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_truncate(handle: i64, size: i64) -> i32 {
    filesystem::truncate(handle, size)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_sync(handle: i64) -> i32 {
    filesystem::sync(handle)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_try_lock(handle: i64, out: *mut i32) -> i32 {
    require_abi_out(out);
    filesystem::try_lock(handle, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_unlock(handle: i64) -> i32 {
    filesystem::unlock(handle)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_rename(from: *const YarStr, to: *const YarStr) -> i32 {
    filesystem::rename(read_abi_in(from), read_abi_in(to))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_copy_file(from: *const YarStr, to: *const YarStr) -> i32 {
    filesystem::copy_file(read_abi_in(from), read_abi_in(to))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_remove_dir(path: *const YarStr) -> i32 {
    filesystem::remove_dir(read_abi_in(path))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_mode(path: *const YarStr, out: *mut i32) -> i32 {
    require_abi_out(out);
    filesystem::mode(read_abi_in(path), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_fs_set_mode(path: *const YarStr, mode: i32) -> i32 {
    filesystem::set_mode(read_abi_in(path), mode)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_listen(host: *const YarStr, port: i32, out: *mut i64) -> i32 {
    require_abi_out(out);
    net::listen(read_abi_in(host), port, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_accept(listener: i64, out: *mut i64) -> i32 {
    require_abi_out(out);
    net::accept(listener, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_listener_addr(listener: i64, out: *mut YarNetAddr) -> i32 {
    require_abi_out(out);
    net::listener_addr(listener, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_close_listener(listener: i64) -> i32 {
    net::close_listener(listener)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_connect(
    host: *const YarStr,
    port: i32,
    timeout_millis: i32,
    out: *mut i64,
) -> i32 {
    require_abi_out(out);
    net::connect(read_abi_in(host), port, timeout_millis, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_read(conn: i64, max_bytes: i32, out: *mut YarStr) -> i32 {
    require_abi_out(out);
    net::read(conn, max_bytes, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_write(conn: i64, data: *const YarStr, out: *mut i32) -> i32 {
    require_abi_out(out);
    net::write(conn, read_abi_in(data), out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_close(conn: i64) -> i32 {
    net::close(conn)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_shutdown_write(conn: i64) -> i32 {
    net::shutdown_write(conn)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_local_addr(conn: i64, out: *mut YarNetAddr) -> i32 {
    require_abi_out(out);
    net::local_addr(conn, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_remote_addr(conn: i64, out: *mut YarNetAddr) -> i32 {
    require_abi_out(out);
    net::remote_addr(conn, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_set_read_deadline(conn: i64, millis: i32) -> i32 {
    net::set_read_deadline(conn, millis)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_set_write_deadline(conn: i64, millis: i32) -> i32 {
    net::set_write_deadline(conn, millis)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_set_read_deadline_after(conn: i64, millis: i32) -> i32 {
    net::set_read_deadline_after(conn, millis)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_set_write_deadline_after(conn: i64, millis: i32) -> i32 {
    net::set_write_deadline_after(conn, millis)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_time_now_unix_nanoseconds(out: *mut i64) -> i32 {
    require_abi_out(out);
    match time::now_unix_nanoseconds() {
        Some(value) => {
            write_abi_out(out, value);
            time::STATUS_OK
        }
        None => time::STATUS_OVERFLOW,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_time_instant_nanoseconds() -> i64 {
    time::instant_nanoseconds()
        .unwrap_or_else(|| runtime_fail(b"runtime failure: monotonic clock range exhausted\n"))
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_time_simulated_nanoseconds() -> i64 {
    simulation::now()
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_time_simulated_sleep(nanoseconds: i64) -> i32 {
    time::simulated_sleep(nanoseconds)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_time_sleep_nanoseconds(nanoseconds: i64) -> i32 {
    time::sleep_nanoseconds(nanoseconds)
}

#[unsafe(no_mangle)]
pub extern "C" fn yar_net_resolve(host: *const YarStr, port: i32, out: *mut YarNetAddr) -> i32 {
    require_abi_out(out);
    net::resolve(read_abi_in(host), port, out)
}

fn read_abi_bytes<'a>(input: *const YarStr) -> &'a [u8] {
    let value = read_abi_in(input);
    // SAFETY: generated code owns the string until the runtime call returns.
    unsafe { string::bytes(value.ptr, value.len) }
        .unwrap_or_else(|| runtime_fail(b"runtime failure: invalid ABI string\n"))
}

fn read_abi_in<T: Copy>(input: *const T) -> T {
    if input.is_null() {
        runtime_fail(b"runtime failure: invalid ABI input pointer\n");
    }
    // SAFETY: generated code provides initialized storage for the exact repr(C)
    // input type declared by the runtime ABI.
    unsafe { ptr::read(input) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::process::{Command, Output, Stdio};
    use std::sync::{Arc, Barrier, Mutex, TryLockError, mpsc};
    use std::time::{Duration, Instant};

    fn abi_out<T>(call: impl FnOnce(*mut T)) -> T {
        let mut out = std::mem::MaybeUninit::<T>::uninit();
        call(out.as_mut_ptr());
        // SAFETY: runtime out-parameter functions initialize the exact result
        // type or terminate before returning.
        unsafe { out.assume_init() }
    }

    // Keep unit tests expressed in source-level values while exercising the
    // exported pointer-based aggregate ABI at the boundary.
    fn yar_env_lookup(name: YarStr, out: *mut YarStr) -> i32 {
        super::yar_env_lookup(&name, out)
    }

    fn yar_fs_read_file(path: YarStr, out: *mut YarStr) -> i32 {
        super::yar_fs_read_file(&path, out)
    }

    fn yar_fs_write_file(path: YarStr, data: YarStr) -> i32 {
        super::yar_fs_write_file(&path, &data)
    }

    fn yar_fs_read_dir(path: YarStr, out: *mut YarSlice) -> i32 {
        super::yar_fs_read_dir(&path, out)
    }

    fn yar_fs_stat(path: YarStr, out: *mut i32) -> i32 {
        super::yar_fs_stat(&path, out)
    }

    fn yar_fs_mkdir_all(path: YarStr) -> i32 {
        super::yar_fs_mkdir_all(&path)
    }

    fn yar_fs_remove_all(path: YarStr) -> i32 {
        super::yar_fs_remove_all(&path)
    }

    fn yar_fs_temp_dir(prefix: YarStr, out: *mut YarStr) -> i32 {
        super::yar_fs_temp_dir(&prefix, out)
    }

    fn yar_fs_open_read(path: YarStr, out: *mut i64) -> i32 {
        super::yar_fs_open_read(&path, out)
    }

    fn yar_fs_open_write(path: YarStr, out: *mut i64) -> i32 {
        super::yar_fs_open_write(&path, out)
    }

    fn yar_fs_write_handle(handle: i64, data: YarStr, out: *mut i32) -> i32 {
        super::yar_fs_write_handle(handle, &data, out)
    }

    fn yar_net_listen(host: YarStr, port: i32, out: *mut i64) -> i32 {
        super::yar_net_listen(&host, port, out)
    }

    fn yar_net_connect(host: YarStr, port: i32, out: *mut i64) -> i32 {
        super::yar_net_connect(&host, port, 0, out)
    }

    fn yar_net_write(conn: i64, data: YarStr, out: *mut i32) -> i32 {
        super::yar_net_write(conn, &data, out)
    }

    fn yar_net_resolve(host: YarStr, port: i32, out: *mut YarNetAddr) -> i32 {
        super::yar_net_resolve(&host, port, out)
    }

    #[derive(Clone)]
    struct ChunkedWriter {
        output: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for ChunkedWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let written = bytes.len().min(3);
            self.output
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .extend_from_slice(&bytes[..written]);
            std::thread::yield_now();
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn output_lock_keeps_each_complete_write_contiguous() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let output_lock = Arc::new(Mutex::new(()));
        let barrier = Arc::new(Barrier::new(3));
        let mut tasks = Vec::new();
        for byte in *b"ab" {
            let writer = ChunkedWriter {
                output: Arc::clone(&output),
            };
            let output_lock = Arc::clone(&output_lock);
            let barrier = Arc::clone(&barrier);
            tasks.push(std::thread::spawn(move || {
                let message = vec![byte; 3_000];
                barrier.wait();
                write_all_locked(
                    &output_lock,
                    writer,
                    message.as_ptr(),
                    message.len() as i64,
                    true,
                );
            }));
        }
        barrier.wait();
        for task in tasks {
            task.join().unwrap();
        }

        let output = output.lock().unwrap_or_else(|err| err.into_inner());
        let first = output[0];
        let split = output.iter().position(|&byte| byte != first).unwrap();
        assert_eq!(split, 3_000);
        assert!(output[..split].iter().all(|&byte| byte == first));
        assert!(output[split..].iter().all(|&byte| byte != first));
    }

    extern "C" fn parked_task(_ctx: *mut u8, _result: *mut u8) {
        loop {
            std::thread::park();
        }
    }

    extern "C" fn fatal_task(_ctx: *mut u8, _result: *mut u8) {
        runtime_fail(b"worker failure\n");
    }

    #[test]
    fn fatal_worker_terminates_the_process_without_waiting_for_other_tasks() {
        const CHILD_ENV: &str = "YAR_TEST_FATAL_WORKER";
        if std::env::var_os(CHILD_ENV).is_some() {
            let group = yar_taskgroup_new(0, None);
            yar_taskgroup_spawn(group, parked_task as *mut u8, ptr::null_mut());
            yar_taskgroup_spawn(group, fatal_task as *mut u8, ptr::null_mut());
            let _: YarSlice = abi_out(|out| yar_taskgroup_wait(group, out));
            panic!("fatal worker returned");
        }

        let output = run_test_child(
            "tests::fatal_worker_terminates_the_process_without_waiting_for_other_tasks",
            CHILD_ENV,
        );

        assert_eq!(output.status.code(), Some(1));
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn fatal_worker_never_waits_for_the_stderr_output_lock() {
        const CHILD_ENV: &str = "YAR_TEST_FATAL_STDERR_CONTENTION";
        if std::env::var_os(CHILD_ENV).is_some() {
            let _stderr_guard = STDERR_WRITE.lock().unwrap_or_else(|err| err.into_inner());
            let group = yar_taskgroup_new(0, None);
            yar_taskgroup_spawn(group, fatal_task as *mut u8, ptr::null_mut());
            loop {
                std::thread::park();
            }
        }

        let output = run_test_child(
            "tests::fatal_worker_never_waits_for_the_stderr_output_lock",
            CHILD_ENV,
        );

        assert_eq!(output.status.code(), Some(1));
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn process_args_rejects_a_null_abi_output_before_returning() {
        const CHILD_ENV: &str = "YAR_TEST_NULL_PROCESS_ARGS_OUT";
        if std::env::var_os(CHILD_ENV).is_some() {
            super::yar_process_args(ptr::null_mut());
            panic!("null ABI output returned");
        }

        assert_invalid_abi_output(run_test_child(
            "tests::process_args_rejects_a_null_abi_output_before_returning",
            CHILD_ENV,
        ));
    }

    #[test]
    fn fs_read_rejects_a_null_abi_output_before_io() {
        const CHILD_ENV: &str = "YAR_TEST_NULL_FS_READ_OUT";
        if std::env::var_os(CHILD_ENV).is_some() {
            let path = string::from_owned("unused".to_owned());
            super::yar_fs_read_file(&path, ptr::null_mut());
            panic!("null ABI output returned");
        }

        assert_invalid_abi_output(run_test_child(
            "tests::fs_read_rejects_a_null_abi_output_before_io",
            CHILD_ENV,
        ));
    }

    #[test]
    fn process_run_rejects_a_null_abi_output_before_launch() {
        const CHILD_ENV: &str = "YAR_TEST_NULL_PROCESS_RUN_OUT";
        if std::env::var_os(CHILD_ENV).is_some() {
            let argv = YarSlice {
                ptr: ptr::null_mut(),
                len: 0,
                cap: 0,
            };
            super::yar_process_run(&command(argv), 1, 0, 0, ptr::null_mut(), ptr::null_mut());
            panic!("null ABI output returned");
        }

        assert_invalid_abi_output(run_test_child(
            "tests::process_run_rejects_a_null_abi_output_before_launch",
            CHILD_ENV,
        ));
    }

    fn assert_invalid_abi_output(output: Output) {
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            output.stderr,
            b"runtime failure: invalid ABI output pointer\n"
        );
    }

    fn run_test_child(test_name: &str, child_env: &str) -> Output {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg(test_name)
            .arg("--exact")
            .arg("--nocapture")
            .env(child_env, "1")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if child.try_wait().unwrap().is_some() {
                return child.wait_with_output().unwrap();
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("child test {test_name} did not terminate");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn str_from_runtime(value: YarStr) -> String {
        if value.len == 0 {
            return String::new();
        }
        assert!(!value.ptr.is_null());
        let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len as usize) };
        String::from_utf8(bytes.to_vec()).expect("runtime string should be valid UTF-8")
    }

    fn runtime_slice(values: &[&str]) -> YarSlice {
        let total = values
            .len()
            .checked_mul(size_of::<YarStr>())
            .and_then(|size| i64::try_from(size).ok())
            .expect("test slice size should fit");
        let ptr = memory::alloc(total as usize).cast::<YarStr>();
        for (idx, value) in values.iter().enumerate() {
            unsafe {
                ptr::write(ptr.add(idx), string::from_owned((*value).to_owned()));
            }
        }
        YarSlice {
            ptr: ptr.cast::<u8>(),
            len: values.len() as i32,
            cap: values.len() as i32,
        }
    }

    #[test]
    fn zeroed_allocation_returns_writable_zeroed_memory() {
        let ptr = yar_alloc(8);
        assert!(!ptr.is_null());

        let bytes = unsafe { std::slice::from_raw_parts_mut(ptr, 8) };
        assert_eq!(bytes, &[0; 8]);
        bytes[0] = 42;
        assert_eq!(bytes[0], 42);
    }

    #[test]
    fn string_helpers_match_generated_code_runtime_contract() {
        let a = b"yar";
        let b = b"lang";

        assert_eq!(
            yar_str_equal(a.as_ptr(), a.len() as i64, a.as_ptr(), a.len() as i64),
            1
        );
        assert_eq!(
            yar_str_equal(a.as_ptr(), a.len() as i64, b.as_ptr(), b.len() as i64),
            0
        );

        let combined = abi_out(|out| {
            yar_str_concat(a.as_ptr(), a.len() as i64, b.as_ptr(), b.len() as i64, out)
        });
        assert_eq!(str_from_runtime(combined), "yarlang");
    }

    #[test]
    fn conversion_helpers_return_runtime_strings() {
        assert_eq!(
            str_from_runtime(abi_out(|out| yar_to_str_i32(-32, out))),
            "-32"
        );
        assert_eq!(
            str_from_runtime(abi_out(|out| yar_to_str_i64(9_000_000_000, out))),
            "9000000000"
        );
        assert_eq!(
            str_from_runtime(abi_out(|out| yar_str_from_byte(65, out))),
            "A"
        );
    }

    #[test]
    fn string_builder_returns_accumulated_string_and_resets() {
        let handle = yar_sb_new();
        assert_ne!(handle, 0);

        yar_sb_write(handle, b"hello".as_ptr(), 5);
        yar_sb_write(handle, b", yar".as_ptr(), 5);

        assert_eq!(
            str_from_runtime(abi_out(|out| yar_sb_string(handle, out))),
            "hello, yar"
        );
        assert_eq!(
            str_from_runtime(abi_out(|out| yar_sb_string(handle, out))),
            ""
        );
    }

    #[test]
    fn string_builder_finish_and_discard_release_their_handles() {
        let finished = yar_sb_new();
        yar_sb_write(finished, b"done".as_ptr(), 4);
        assert_eq!(
            str_from_runtime(abi_out(|out| yar_sb_finish(finished, out))),
            "done"
        );
        assert!(handle_registry::string_builder(finished).is_none());

        let discarded = yar_sb_new();
        yar_sb_write(discarded, b"unused".as_ptr(), 6);
        yar_sb_discard(discarded);
        assert!(handle_registry::string_builder(discarded).is_none());
    }

    #[test]
    fn string_builder_serializes_concurrent_writes() {
        let handle = yar_sb_new();
        let writers = (0..8)
            .map(|_| {
                std::thread::spawn(move || {
                    for _ in 0..128 {
                        yar_sb_write(handle, b"x".as_ptr(), 1);
                    }
                })
            })
            .collect::<Vec<_>>();

        for writer in writers {
            writer.join().expect("string builder writer should finish");
        }

        let value = str_from_runtime(abi_out(|out| yar_sb_string(handle, out)));
        assert_eq!(value.len(), 1024);
        assert!(value.bytes().all(|byte| byte == b'x'));
    }

    #[test]
    fn map_helpers_support_i32_keys() {
        let handle = yar_map_new(1, 4, 4, None, None);
        assert!(!handle.is_null());

        let key = 7_i32;
        let value = 42_i32;
        yar_map_set(
            handle,
            (&key as *const i32).cast::<u8>(),
            (&value as *const i32).cast::<u8>(),
        );

        let found = yar_map_find(handle, (&key as *const i32).cast::<u8>());
        assert!(!found.is_null());
        // SAFETY: the entry holds an i32.
        assert_eq!(unsafe { *found.cast::<i32>() }, 42);
        let missing = key + 1;
        assert!(yar_map_find(handle, (&missing as *const i32).cast::<u8>()).is_null());
        assert_eq!(yar_map_has(handle, (&key as *const i32).cast::<u8>()), 1);
        assert_eq!(yar_map_len(handle), 1);

        let keys = abi_out(|out| yar_map_keys(handle, out));
        assert_eq!(keys.len, 1);
        assert_eq!(keys.cap, 1);
        let copied_key = unsafe { *(keys.ptr.cast::<i32>()) };
        assert_eq!(copied_key, key);

        yar_map_delete(handle, (&key as *const i32).cast::<u8>());
        assert_eq!(yar_map_len(handle), 0);
        assert_eq!(yar_map_has(handle, (&key as *const i32).cast::<u8>()), 0);
    }

    #[test]
    fn map_helpers_support_string_keys_and_growth() {
        let handle = yar_map_new(3, 16, 4, None, None);
        assert!(!handle.is_null());

        let mut keys = Vec::new();
        for i in 0..12_i32 {
            let text = format!("key-{i}");
            let yar_key = string::from_owned(text);
            yar_map_set(
                handle,
                (&yar_key as *const YarStr).cast::<u8>(),
                (&i as *const i32).cast::<u8>(),
            );
            keys.push((yar_key, i));
        }

        assert_eq!(yar_map_len(handle), 12);
        for (key, value) in keys {
            let found = yar_map_find(handle, (&key as *const YarStr).cast::<u8>());
            assert!(!found.is_null());
            // SAFETY: the entry holds an i32.
            assert_eq!(unsafe { *found.cast::<i32>() }, value);
        }
    }

    #[test]
    fn process_args_returns_runtime_string_slice() {
        let first = CString::new("yar").expect("valid c string");
        let second = CString::new("run").expect("valid c string");
        let mut argv = [first.as_ptr().cast_mut(), second.as_ptr().cast_mut()];

        yar_set_args(argv.len() as i32, argv.as_mut_ptr());

        let mut out = YarSlice {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        };
        yar_process_args(&mut out);

        assert_eq!(out.len, 2);
        assert_eq!(out.cap, 2);
        let args =
            unsafe { std::slice::from_raw_parts(out.ptr.cast::<YarStr>(), out.len as usize) };
        assert_eq!(str_from_runtime(args[0]), "yar");
        assert_eq!(str_from_runtime(args[1]), "run");
    }

    #[test]
    fn env_lookup_returns_runtime_string() {
        unsafe {
            std::env::set_var("YAR_RUNTIME_TEST_ENV", "ok");
        }

        let name = string::from_owned("YAR_RUNTIME_TEST_ENV".to_owned());
        let mut out = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };

        assert_eq!(yar_env_lookup(name, &mut out), 0);
        assert_eq!(str_from_runtime(out), "ok");

        let missing = string::from_owned("YAR_RUNTIME_TEST_ENV_MISSING".to_owned());
        assert_eq!(yar_env_lookup(missing, &mut out), 1);
    }

    #[test]
    fn filesystem_file_directory_and_stat_helpers_work() {
        let mut temp_dir = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            yar_fs_temp_dir(string::from_owned("yar-runtime-".to_owned()), &mut temp_dir),
            0
        );

        let root = str_from_runtime(temp_dir);
        let nested = format!("{root}/nested");
        assert_eq!(yar_fs_mkdir_all(string::from_owned(nested.clone())), 0);

        let file_path = format!("{nested}/data.txt");
        assert_eq!(
            yar_fs_write_file(
                string::from_owned(file_path.clone()),
                string::from_owned("hello fs".to_owned()),
            ),
            0
        );

        let mut file_text = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            yar_fs_read_file(string::from_owned(file_path.clone()), &mut file_text),
            0
        );
        assert_eq!(str_from_runtime(file_text), "hello fs");

        let mut kind = -1;
        assert_eq!(yar_fs_stat(string::from_owned(file_path), &mut kind), 0);
        assert_eq!(kind, 0);
        assert_eq!(
            yar_fs_stat(string::from_owned(nested.clone()), &mut kind),
            0
        );
        assert_eq!(kind, 1);

        let mut entries = YarSlice {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        };
        assert_eq!(yar_fs_read_dir(string::from_owned(nested), &mut entries), 0);
        assert_eq!(entries.len, 1);
        let entries = unsafe {
            std::slice::from_raw_parts(entries.ptr.cast::<YarDirEntry>(), entries.len as usize)
        };
        assert_eq!(str_from_runtime(entries[0].name), "data.txt");
        assert_eq!(entries[0].is_dir, 0);

        assert_eq!(yar_fs_remove_all(string::from_owned(root)), 0);
    }

    #[test]
    fn filesystem_stream_handles_work_and_report_closed() {
        let mut temp_dir = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            yar_fs_temp_dir(string::from_owned("yar-stream-".to_owned()), &mut temp_dir),
            0
        );

        let root = str_from_runtime(temp_dir);
        let file_path = format!("{root}/stream.txt");
        let mut handle = 0_i64;
        assert_eq!(
            yar_fs_open_write(string::from_owned(file_path.clone()), &mut handle),
            0
        );
        assert_ne!(handle, 0);

        let mut written = 0_i32;
        let invalid_data = YarStr {
            ptr: std::ptr::null_mut(),
            len: 1,
        };
        assert_eq!(yar_fs_write_handle(handle, invalid_data, &mut written), 6);
        assert_eq!(written, 0);
        assert_eq!(
            yar_fs_write_handle(
                handle,
                string::from_owned("abcdef".to_owned()),
                &mut written
            ),
            0
        );
        assert_eq!(written, 6);
        assert_eq!(yar_fs_close_handle(handle), 0);
        assert_eq!(yar_fs_close_handle(handle), 7);
        let closed_handle = handle;

        assert_eq!(
            yar_fs_open_read(string::from_owned(file_path), &mut handle),
            0
        );
        assert_ne!(handle, closed_handle);
        let mut chunk = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_fs_read_handle(closed_handle, 3, &mut chunk), 7);
        assert_eq!(yar_fs_read_handle(handle, 0, &mut chunk), 6);
        assert_eq!(yar_fs_read_handle(handle, 3, &mut chunk), 0);
        assert_eq!(str_from_runtime(chunk), "abc");
        assert_eq!(yar_fs_close_handle(handle), 0);

        assert_eq!(yar_fs_remove_all(string::from_owned(root)), 0);
    }

    #[test]
    fn filesystem_stream_handle_serializes_concurrent_writes() {
        let mut temp_dir = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            yar_fs_temp_dir(
                string::from_owned("yar-stream-concurrent-".to_owned()),
                &mut temp_dir
            ),
            0
        );

        let root = str_from_runtime(temp_dir);
        let file_path = format!("{root}/stream.txt");
        let mut handle = 0_i64;
        assert_eq!(
            yar_fs_open_write(string::from_owned(file_path.clone()), &mut handle),
            0
        );

        let writers = (0..8)
            .map(|_| {
                std::thread::spawn(move || {
                    let byte = YarStr {
                        ptr: b"x".as_ptr().cast_mut(),
                        len: 1,
                    };
                    for _ in 0..128 {
                        let mut written = 0_i32;
                        assert_eq!(yar_fs_write_handle(handle, byte, &mut written), 0);
                        assert_eq!(written, 1);
                    }
                })
            })
            .collect::<Vec<_>>();

        for writer in writers {
            writer.join().expect("filesystem writer should finish");
        }
        assert_eq!(yar_fs_close_handle(handle), 0);

        let contents = std::fs::read(&file_path).expect("stream file should be readable");
        assert_eq!(contents.len(), 1024);
        assert!(contents.iter().all(|byte| *byte == b'x'));
        assert_eq!(yar_fs_remove_all(string::from_owned(root)), 0);
    }

    #[test]
    fn networking_helpers_support_loopback_tcp_flow() {
        let mut listener = 0_i64;
        assert_eq!(
            yar_net_listen(string::from_owned("127.0.0.1".to_owned()), 0, &mut listener),
            0
        );
        assert_ne!(listener, 0);

        let mut listener_addr = YarNetAddr {
            host: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
            port: 0,
        };
        assert_eq!(yar_net_listener_addr(listener, &mut listener_addr), 0);
        assert_eq!(str_from_runtime(listener_addr.host), "127.0.0.1");
        assert!(listener_addr.port > 0);

        let mut client = 0_i64;
        assert_eq!(
            yar_net_connect(
                string::from_owned("127.0.0.1".to_owned()),
                listener_addr.port,
                &mut client,
            ),
            0
        );
        assert_ne!(client, 0);

        let mut server = 0_i64;
        assert_eq!(yar_net_accept(listener, &mut server), 0);
        assert_ne!(server, 0);

        let mut written = 0_i32;
        let invalid_data = YarStr {
            ptr: std::ptr::null_mut(),
            len: 1,
        };
        let empty_data = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        let mut invalid_read = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(server, 0, &mut invalid_read), 7);
        assert_eq!(
            yar_net_read(server, 64 * 1024 * 1024 + 1, &mut invalid_read),
            7
        );
        assert_eq!(yar_net_write(client, invalid_data, &mut written), 7);
        assert_eq!(written, 0);
        assert_eq!(yar_net_write(client, empty_data, &mut written), 0);
        assert_eq!(written, 0);
        assert_eq!(yar_net_set_read_deadline(client, -1), 7);
        assert_eq!(yar_net_set_read_deadline_after(client, -1), 7);
        assert_eq!(yar_net_set_write_deadline_after(client, -1), 7);
        assert_eq!(
            yar_net_write(client, string::from_owned("hello".to_owned()), &mut written),
            0
        );
        assert_eq!(written, 5);

        let mut received = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(server, 4096, &mut received), 0);
        assert_eq!(str_from_runtime(received), "hello");

        let binary = [b'a', 0, b'b'];
        assert_eq!(
            yar_net_write(
                client,
                YarStr {
                    ptr: binary.as_ptr().cast_mut(),
                    len: binary.len() as i64,
                },
                &mut written,
            ),
            0
        );
        assert_eq!(written, 3);
        assert_eq!(yar_net_read(server, 4096, &mut received), 0);
        assert_eq!(str_from_runtime(received).as_bytes(), binary);

        assert_eq!(
            yar_net_write(server, string::from_owned("world".to_owned()), &mut written),
            0
        );
        assert_eq!(written, 5);

        assert_eq!(yar_net_read(client, 4096, &mut received), 0);
        assert_eq!(str_from_runtime(received), "world");

        let mut remote_addr = YarNetAddr {
            host: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
            port: 0,
        };
        let mut local_addr = remote_addr;
        assert_eq!(yar_net_remote_addr(server, &mut remote_addr), 0);
        assert_eq!(yar_net_local_addr(client, &mut local_addr), 0);
        assert_eq!(remote_addr.port, local_addr.port);

        assert_eq!(yar_net_set_read_deadline(client, 50), 0);
        assert_eq!(yar_net_set_write_deadline(client, 50), 0);
        assert_eq!(yar_net_set_read_deadline_after(client, 50), 0);
        assert_eq!(yar_net_set_write_deadline_after(client, 50), 0);
        assert_eq!(yar_net_set_read_deadline(client, 0), 0);
        assert_eq!(yar_net_set_write_deadline(client, 0), 0);
        assert_eq!(yar_net_set_read_deadline_after(client, 0), 0);
        assert_eq!(yar_net_set_write_deadline_after(client, 0), 0);

        let mut resolved = YarNetAddr {
            host: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
            port: 0,
        };
        assert_eq!(
            yar_net_resolve(
                string::from_owned("127.0.0.1".to_owned()),
                80,
                &mut resolved
            ),
            0
        );
        assert_eq!(str_from_runtime(resolved.host), "127.0.0.1");
        assert_eq!(resolved.port, 80);

        assert_eq!(
            yar_net_resolve(string::from_owned("::1".to_owned()), 80, &mut resolved),
            0
        );
        assert_eq!(str_from_runtime(resolved.host), "::1");
        assert_eq!(resolved.port, 80);

        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(client), 9);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
        assert_eq!(yar_net_close_listener(listener), 9);
    }

    #[test]
    fn networking_close_wakes_blocked_read() {
        let (listener, client, server) = loopback_connection_handles();
        let state = handle_registry::connection(client).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (read_tx, read_rx) = mpsc::channel();
        std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let mut out = YarStr {
                ptr: ptr::null_mut(),
                len: 0,
            };
            read_tx.send(yar_net_read(client, 1, &mut out)).unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        wait_for_locked(&state.read);
        drop(state);

        let (close_tx, close_rx) = mpsc::channel();
        std::thread::spawn(move || close_tx.send(yar_net_close(client)).unwrap());
        assert_eq!(close_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 0);
        assert_eq!(read_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 9);

        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    #[test]
    fn networking_close_wakes_blocked_accept() {
        let mut listener = 0_i64;
        assert_eq!(
            yar_net_listen(string::from_owned("127.0.0.1".to_owned()), 0, &mut listener),
            0
        );
        let state = handle_registry::listener(listener).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (accept_tx, accept_rx) = mpsc::channel();
        std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let mut conn = 0_i64;
            accept_tx.send(yar_net_accept(listener, &mut conn)).unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        wait_for_locked(&state.accept);
        drop(state);

        let (close_tx, close_rx) = mpsc::channel();
        std::thread::spawn(move || close_tx.send(yar_net_close_listener(listener)).unwrap());
        assert_eq!(close_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 0);
        assert_eq!(accept_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 9);
    }

    #[test]
    fn networking_close_waits_for_preexisting_operation_lease() {
        let mut listener = 0_i64;
        assert_eq!(
            yar_net_listen(string::from_owned("127.0.0.1".to_owned()), 0, &mut listener),
            0
        );
        let lease = handle_registry::listener(listener).unwrap();
        let addr = lease.listener.local_addr().unwrap();

        let (close_tx, close_rx) = mpsc::channel();
        std::thread::spawn(move || close_tx.send(yar_net_close_listener(listener)).unwrap());
        assert!(
            close_rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "close returned before its preexisting operation lease ended"
        );

        drop(lease);
        assert_eq!(close_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 0);
        let rebound = std::net::TcpListener::bind(addr).unwrap();
        drop(rebound);
    }

    #[test]
    fn networking_connection_is_full_duplex() {
        let (listener, client, server) = loopback_connection_handles();
        let state = handle_registry::connection(client).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (client_read_tx, client_read_rx) = mpsc::channel();
        std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let mut out = YarStr {
                ptr: ptr::null_mut(),
                len: 0,
            };
            let status = yar_net_read(client, 4, &mut out);
            client_read_tx
                .send((status, (status == 0).then(|| str_from_runtime(out))))
                .unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        wait_for_locked(&state.read);
        drop(state);

        let (write_tx, write_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let data = YarStr {
                ptr: b"ping".as_ptr().cast_mut(),
                len: 4,
            };
            let mut written = 0;
            write_tx
                .send((yar_net_write(client, data, &mut written), written))
                .unwrap();
        });
        assert_eq!(
            write_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            (0, 4)
        );

        let mut request = YarStr {
            ptr: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(server, 4, &mut request), 0);
        assert_eq!(str_from_runtime(request), "ping");
        let mut written = 0;
        assert_eq!(
            yar_net_write(
                server,
                YarStr {
                    ptr: b"pong".as_ptr().cast_mut(),
                    len: 4,
                },
                &mut written,
            ),
            0
        );
        assert_eq!(written, 4);
        assert_eq!(
            client_read_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            (0, Some("pong".to_owned()))
        );

        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    #[test]
    fn networking_read_deadline_returns_timeout() {
        let (listener, client, server) = loopback_connection_handles();
        assert_eq!(yar_net_set_read_deadline(server, 50), 0);

        let mut out = YarStr {
            ptr: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(server, 1, &mut out), 2);

        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    #[test]
    fn networking_read_does_not_succeed_after_its_deadline() {
        let (listener, client, server) = loopback_connection_handles();
        assert_eq!(yar_net_set_read_deadline(server, 5), 0);

        let (write_tx, write_rx) = mpsc::channel();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            let mut written = 0;
            write_tx
                .send(yar_net_write(
                    client,
                    YarStr {
                        ptr: b"late".as_ptr().cast_mut(),
                        len: 4,
                    },
                    &mut written,
                ))
                .unwrap();
        });

        let mut out = YarStr {
            ptr: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(server, 4, &mut out), 2);
        assert_eq!(write_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 0);

        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    #[test]
    fn networking_fixed_read_deadline_spans_multiple_reads() {
        let (listener, client, server) = loopback_connection_handles();
        assert_eq!(yar_net_set_read_deadline_after(server, 200), 0);

        let mut written = 0;
        assert_eq!(
            yar_net_write(
                client,
                YarStr {
                    ptr: b"a".as_ptr().cast_mut(),
                    len: 1,
                },
                &mut written,
            ),
            0
        );
        let mut out = YarStr {
            ptr: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(server, 1, &mut out), 0);
        assert_eq!(str_from_runtime(out), "a");

        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(
            yar_net_write(
                client,
                YarStr {
                    ptr: b"b".as_ptr().cast_mut(),
                    len: 1,
                },
                &mut written,
            ),
            0
        );
        assert_eq!(yar_net_read(server, 1, &mut out), 2);

        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    #[test]
    fn networking_fixed_write_deadline_spans_multiple_writes() {
        let (listener, client, server) = loopback_connection_handles();
        assert_eq!(yar_net_set_write_deadline_after(server, 200), 0);

        let mut written = 0;
        assert_eq!(
            yar_net_write(
                server,
                YarStr {
                    ptr: b"a".as_ptr().cast_mut(),
                    len: 1,
                },
                &mut written,
            ),
            0
        );
        assert_eq!(written, 1);

        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(
            yar_net_write(
                server,
                YarStr {
                    ptr: b"b".as_ptr().cast_mut(),
                    len: 1,
                },
                &mut written,
            ),
            2
        );
        assert_eq!(written, 0);

        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    #[test]
    fn networking_write_shutdown_preserves_the_read_half() {
        let (listener, client, server) = loopback_connection_handles();
        let mut written = 0;
        assert_eq!(
            yar_net_write(
                server,
                YarStr {
                    ptr: b"done".as_ptr().cast_mut(),
                    len: 4,
                },
                &mut written,
            ),
            0
        );
        assert_eq!(yar_net_shutdown_write(server), 0);

        let mut out = YarStr {
            ptr: ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(client, 4, &mut out), 0);
        assert_eq!(str_from_runtime(out), "done");
        assert_eq!(yar_net_read(client, 1, &mut out), 0);
        assert_eq!(out.len, 0);

        assert_eq!(
            yar_net_write(
                client,
                YarStr {
                    ptr: b"ack".as_ptr().cast_mut(),
                    len: 3,
                },
                &mut written,
            ),
            0
        );
        assert_eq!(yar_net_read(server, 3, &mut out), 0);
        assert_eq!(str_from_runtime(out), "ack");

        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    #[test]
    fn networking_close_wakes_a_backpressured_write() {
        let (listener, client, server) = loopback_connection_handles();
        assert_eq!(yar_net_set_write_deadline(client, 20), 0);
        let payload = vec![b'x'; 1024 * 1024];
        let data = YarStr {
            ptr: payload.as_ptr().cast_mut(),
            len: payload.len() as i64,
        };
        let mut filled = false;
        for _ in 0..256 {
            let mut written = 0;
            let status = yar_net_write(client, data, &mut written);
            if status == 2 {
                filled = true;
                break;
            }
            assert_eq!(status, 0);
            assert!(written > 0);
        }
        assert!(filled, "socket send buffer did not become backpressured");
        assert_eq!(yar_net_set_write_deadline(client, 0), 0);

        let state = handle_registry::connection(client).unwrap();
        let (write_tx, write_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let payload = vec![b'y'; 1024 * 1024];
            let data = YarStr {
                ptr: payload.as_ptr().cast_mut(),
                len: payload.len() as i64,
            };
            let mut written = 0;
            write_tx
                .send(yar_net_write(client, data, &mut written))
                .unwrap();
        });
        wait_for_locked(&state.write);
        drop(state);

        let (close_tx, close_rx) = mpsc::channel();
        std::thread::spawn(move || close_tx.send(yar_net_close(client)).unwrap());
        assert_eq!(close_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 0);
        assert_eq!(write_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 9);

        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
    }

    fn loopback_connection_handles() -> (i64, i64, i64) {
        let mut listener = 0_i64;
        assert_eq!(
            yar_net_listen(string::from_owned("127.0.0.1".to_owned()), 0, &mut listener),
            0
        );
        let mut addr = YarNetAddr {
            host: YarStr {
                ptr: ptr::null_mut(),
                len: 0,
            },
            port: 0,
        };
        assert_eq!(yar_net_listener_addr(listener, &mut addr), 0);
        let mut client = 0_i64;
        assert_eq!(
            yar_net_connect(
                string::from_owned("127.0.0.1".to_owned()),
                addr.port,
                &mut client,
            ),
            0
        );
        let mut server = 0_i64;
        assert_eq!(yar_net_accept(listener, &mut server), 0);
        (listener, client, server)
    }

    fn wait_for_locked(lock: &Mutex<()>) {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match lock.try_lock() {
                Err(TryLockError::WouldBlock) => return,
                Err(TryLockError::Poisoned(_)) => panic!("network operation lock was poisoned"),
                Ok(guard) => drop(guard),
            }
            assert!(
                Instant::now() < deadline,
                "network operation did not reach its blocking syscall"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn networking_helpers_reject_invalid_arguments() {
        let mut handle = -1_i64;
        assert_eq!(
            yar_net_listen(string::from_owned("127.0.0.1".to_owned()), -1, &mut handle),
            7
        );
        assert_eq!(handle, 0);

        assert_eq!(
            yar_net_connect(
                YarStr {
                    ptr: std::ptr::null_mut(),
                    len: 0,
                },
                80,
                &mut handle,
            ),
            7
        );

        let mut out = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(yar_net_read(0, 1, &mut out), 9);
        assert_eq!(yar_net_read(handle, 0, &mut out), 9);
        assert_eq!(yar_net_set_read_deadline(handle, -1), 9);
    }

    #[test]
    fn opaque_handle_abis_reject_unissued_ids() {
        let data = YarStr {
            ptr: b"x".as_ptr().cast_mut(),
            len: 1,
        };
        let invalid_data = YarStr {
            ptr: std::ptr::null_mut(),
            len: 1,
        };
        let empty_data = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };

        for handle in [0, -1, i64::MAX] {
            let mut text = YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            };
            let mut written = -1_i32;
            let mut addr = YarNetAddr {
                host: YarStr {
                    ptr: std::ptr::null_mut(),
                    len: 0,
                },
                port: 0,
            };

            assert_eq!(yar_fs_read_handle(handle, 1, &mut text), 7);
            assert_eq!(yar_fs_read_handle(handle, 0, &mut text), 7);
            assert_eq!(yar_fs_write_handle(handle, data, &mut written), 7);
            assert_eq!(yar_fs_write_handle(handle, invalid_data, &mut written), 7);
            assert_eq!(written, 0);
            assert_eq!(yar_fs_close_handle(handle), 7);

            assert_eq!(yar_net_listener_addr(handle, &mut addr), 9);
            assert_eq!(yar_net_close_listener(handle), 9);
            assert_eq!(yar_net_read(handle, 1, &mut text), 9);
            assert_eq!(yar_net_read(handle, 0, &mut text), 9);
            assert_eq!(yar_net_write(handle, data, &mut written), 9);
            assert_eq!(yar_net_write(handle, invalid_data, &mut written), 9);
            assert_eq!(yar_net_write(handle, empty_data, &mut written), 9);
            assert_eq!(written, 0);
            assert_eq!(yar_net_set_read_deadline(handle, -1), 9);
            assert_eq!(yar_net_set_write_deadline(handle, -1), 9);
            assert_eq!(yar_net_close(handle), 9);
        }
    }

    #[test]
    fn wrong_kind_lookups_do_not_consume_live_resources() {
        let mut temp_dir = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        assert_eq!(
            yar_fs_temp_dir(
                string::from_owned("yar-handle-kinds-".to_owned()),
                &mut temp_dir
            ),
            0
        );
        let root = str_from_runtime(temp_dir);
        let file_path = format!("{root}/data.txt");
        let mut file = 0_i64;
        assert_eq!(
            yar_fs_open_write(string::from_owned(file_path), &mut file),
            0
        );

        let builder = yar_sb_new();
        let mut listener = 0_i64;
        assert_eq!(
            yar_net_listen(string::from_owned("127.0.0.1".to_owned()), 0, &mut listener),
            0
        );
        let mut addr = YarNetAddr {
            host: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
            port: 0,
        };
        assert_eq!(yar_net_listener_addr(listener, &mut addr), 0);

        let mut client = 0_i64;
        assert_eq!(
            yar_net_connect(
                string::from_owned("127.0.0.1".to_owned()),
                addr.port,
                &mut client,
            ),
            0
        );
        let mut server = 0_i64;
        assert_eq!(yar_net_accept(listener, &mut server), 0);

        let data = YarStr {
            ptr: b"ok".as_ptr().cast_mut(),
            len: 2,
        };
        let mut text = YarStr {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        let mut written = 0_i32;

        assert_eq!(yar_fs_close_handle(listener), 7);
        assert_eq!(yar_fs_close_handle(builder), 7);
        assert_eq!(yar_net_close(file), 9);
        assert_eq!(yar_net_close(builder), 9);
        assert_eq!(yar_net_close_listener(client), 9);
        assert_eq!(yar_net_read(listener, 1, &mut text), 9);
        assert_eq!(yar_net_listener_addr(client, &mut addr), 9);

        assert_eq!(yar_fs_write_handle(file, data, &mut written), 0);
        assert_eq!(written, 2);
        yar_sb_write(builder, b"builder".as_ptr(), 7);
        assert_eq!(
            str_from_runtime(abi_out(|out| yar_sb_string(builder, out))),
            "builder"
        );
        assert_eq!(yar_net_listener_addr(listener, &mut addr), 0);
        assert_eq!(yar_net_write(client, data, &mut written), 0);
        assert_eq!(written, 2);
        assert_eq!(yar_net_read(server, 2, &mut text), 0);
        assert_eq!(str_from_runtime(text), "ok");

        assert_eq!(yar_fs_close_handle(file), 0);
        assert_eq!(yar_net_close(client), 0);
        assert_eq!(yar_net_close(server), 0);
        assert_eq!(yar_net_close_listener(listener), 0);
        assert_eq!(yar_fs_remove_all(string::from_owned(root)), 0);
    }

    extern "C" fn task_square(ctx: *mut u8, result: *mut u8) {
        let value = unsafe { *(ctx.cast::<i32>()) };
        unsafe {
            ptr::write(result.cast::<i32>(), value * value);
        }
    }

    fn task_context<T>(value: T) -> *mut u8 {
        let context = yar_alloc(size_of::<T>() as i64);
        // SAFETY: context is a fresh block that holds one T.
        unsafe { context.cast::<T>().write(value) };
        context
    }

    extern "C" fn task_void_count(ctx: *mut u8, _result: *mut u8) {
        // SAFETY: the context holds a pointer to a counter that outlives the group.
        let counter = unsafe { &**(ctx.cast::<*const std::sync::atomic::AtomicI32>()) };
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn taskgroup_helpers_run_tasks_and_preserve_spawn_order() {
        let group = yar_taskgroup_new(size_of::<i32>() as i64, None);
        assert!(!group.is_null());

        yar_taskgroup_spawn(group, task_square as *mut u8, task_context(2_i32));
        yar_taskgroup_spawn(group, task_square as *mut u8, task_context(3_i32));

        let out = abi_out(|out| yar_taskgroup_wait(group, out));
        assert_eq!(out.len, 2);
        assert_eq!(out.cap, 2);
        assert!(!out.ptr.is_null());
        let values = unsafe { std::slice::from_raw_parts(out.ptr.cast::<i32>(), out.len as usize) };
        assert_eq!(values, &[4, 9]);
    }

    #[test]
    fn taskgroup_helpers_support_void_results() {
        let group = yar_taskgroup_new(0, None);
        let counter = std::sync::atomic::AtomicI32::new(0);

        yar_taskgroup_spawn(
            group,
            task_void_count as *mut u8,
            task_context(&counter as *const std::sync::atomic::AtomicI32),
        );
        yar_taskgroup_spawn(
            group,
            task_void_count as *mut u8,
            task_context(&counter as *const std::sync::atomic::AtomicI32),
        );

        let out = abi_out(|out| yar_taskgroup_wait(group, out));
        assert!(out.ptr.is_null());
        assert_eq!(out.len, 2);
        assert_eq!(out.cap, 2);
        assert_eq!(counter.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn channel_helpers_are_fifo_and_report_closed() {
        let handle = yar_chan_new(size_of::<i32>() as i64, 2, None);
        assert!(!handle.is_null());

        let first = 7_i32;
        let second = 11_i32;
        assert_eq!(
            yar_chan_send(handle, (&first as *const i32).cast::<u8>()),
            0
        );
        assert_eq!(
            yar_chan_send(handle, (&second as *const i32).cast::<u8>()),
            0
        );

        let mut out = 0_i32;
        assert_eq!(
            yar_chan_recv(handle, (&mut out as *mut i32).cast::<u8>()),
            0
        );
        assert_eq!(out, first);
        assert_eq!(
            yar_chan_recv(handle, (&mut out as *mut i32).cast::<u8>()),
            0
        );
        assert_eq!(out, second);

        yar_chan_close(handle);
        assert_eq!(
            yar_chan_send(handle, (&first as *const i32).cast::<u8>()),
            1
        );
        assert_eq!(
            yar_chan_recv(handle, (&mut out as *mut i32).cast::<u8>()),
            1
        );
        assert_eq!(
            yar_chan_send(std::ptr::null_mut(), (&first as *const i32).cast::<u8>()),
            1
        );
        assert_eq!(
            yar_chan_recv(std::ptr::null_mut(), (&mut out as *mut i32).cast::<u8>()),
            1
        );

        let handle = yar_chan_new(size_of::<i32>() as i64, 1, None);
        assert_eq!(
            yar_chan_send(handle, (&first as *const i32).cast::<u8>()),
            0
        );
        yar_chan_close(handle);
        assert_eq!(
            yar_chan_recv(handle, (&mut out as *mut i32).cast::<u8>()),
            0
        );
        assert_eq!(out, first);
        assert_eq!(
            yar_chan_recv(handle, (&mut out as *mut i32).cast::<u8>()),
            1
        );
    }

    fn command(argv: YarSlice) -> super::YarCommand {
        super::YarCommand {
            argv,
            dir: YarStr {
                ptr: ptr::null_mut(),
                len: 0,
            },
            env: YarSlice {
                ptr: ptr::null_mut(),
                len: 0,
                cap: 0,
            },
            terminal: 0,
        }
    }

    #[cfg(unix)]
    #[test]
    fn process_run_captures_output_and_status() {
        let argv = runtime_slice(&[
            "/bin/sh",
            "-c",
            "printf 'captured stdout\\n'; printf 'captured stderr\\n' >&2; exit 7",
        ]);
        let mut out = YarProcessResult {
            exit_code: 0,
            stdout: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
            stderr: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
        };

        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);
        assert_eq!(
            yar_process_run(&command(argv), 5_000, 1024, 1024, cancel, &mut out),
            0
        );
        assert_eq!(out.exit_code, 7);
        assert_eq!(str_from_runtime(out.stdout), "captured stdout\n");
        assert_eq!(str_from_runtime(out.stderr), "captured stderr\n");
    }

    #[cfg(unix)]
    #[test]
    fn process_run_inherit_reports_exit_status() {
        let argv = runtime_slice(&["/bin/sh", "-c", "exit 3"]);
        let mut exit_code = 0_i32;

        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);
        assert_eq!(
            yar_process_run_inherit(&command(argv), 5_000, cancel, &mut exit_code),
            0
        );
        assert_eq!(exit_code, 3);
    }

    #[test]
    fn process_run_inherit_honors_preclosed_cancellation_before_launch() {
        let argv = runtime_slice(&["yar-command-that-must-not-launch"]);
        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);
        yar_chan_close(cancel);
        let mut exit_code = 9_i32;

        assert_eq!(
            yar_process_run_inherit(&command(argv), 5_000, cancel, &mut exit_code),
            7
        );
        assert_eq!(exit_code, 0);
    }

    #[cfg(unix)]
    #[test]
    fn process_run_inherit_honors_timeout() {
        let argv = runtime_slice(&["/bin/sh", "-c", "sleep 30"]);
        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);
        let mut exit_code = 9_i32;

        assert_eq!(
            yar_process_run_inherit(&command(argv), 20, cancel, &mut exit_code),
            5
        );
        assert_eq!(exit_code, 0);
    }

    #[test]
    fn process_run_rejects_empty_argv() {
        let argv = runtime_slice(&[]);
        let mut out = YarProcessResult {
            exit_code: 0,
            stdout: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
            stderr: YarStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            },
        };

        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);
        assert_eq!(
            yar_process_run(&command(argv), 5_000, 1024, 1024, cancel, &mut out),
            3
        );
    }

    #[test]
    fn process_run_validates_limits_and_cancellation_before_launch() {
        let argv = runtime_slice(&["yar-command-that-must-not-launch"]);
        let mut out = YarProcessResult {
            exit_code: 9,
            stdout: string::from_owned("stale stdout".to_owned()),
            stderr: string::from_owned("stale stderr".to_owned()),
        };
        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);

        for (timeout, stdout, stderr) in [
            (0, 0, 0),
            (86_400_001, 0, 0),
            (1, -1, 0),
            (1, 0, -1),
            (1, 2_147_483_648, 0),
            (1, 0, 2_147_483_648),
        ] {
            assert_eq!(
                yar_process_run(&command(argv), timeout, stdout, stderr, cancel, &mut out),
                3
            );
            assert_eq!(
                out,
                YarProcessResult {
                    exit_code: 0,
                    stdout: YarStr {
                        ptr: ptr::null_mut(),
                        len: 0
                    },
                    stderr: YarStr {
                        ptr: ptr::null_mut(),
                        len: 0
                    },
                }
            );
        }

        assert_eq!(
            yar_process_run(&command(argv), 1, 0, 0, ptr::null_mut(), &mut out),
            3
        );
        let wrong_channel = yar_chan_new(size_of::<i64>() as i64, 1, None);
        assert_eq!(
            yar_process_run(&command(argv), 1, 0, 0, wrong_channel, &mut out),
            3
        );
    }

    #[test]
    fn process_run_maps_a_preclosed_cancellation() {
        let argv = runtime_slice(&["yar-command-that-must-not-launch"]);
        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);
        yar_chan_close(cancel);
        let mut out = YarProcessResult {
            exit_code: 9,
            stdout: string::from_owned("stale stdout".to_owned()),
            stderr: string::from_owned("stale stderr".to_owned()),
        };

        assert_eq!(
            yar_process_run(&command(argv), 5_000, 1024, 1024, cancel, &mut out),
            7
        );
        assert_eq!(out.exit_code, 0);
        assert_eq!(out.stdout.len, 0);
        assert_eq!(out.stderr.len, 0);
    }

    #[cfg(unix)]
    #[test]
    fn process_run_maps_timeout_and_output_limit() {
        let cancel = yar_chan_new(size_of::<bool>() as i64, 1, None);
        let mut out = YarProcessResult {
            exit_code: 0,
            stdout: YarStr {
                ptr: ptr::null_mut(),
                len: 0,
            },
            stderr: YarStr {
                ptr: ptr::null_mut(),
                len: 0,
            },
        };

        let timeout_argv = runtime_slice(&["/bin/sh", "-c", "sleep 30"]);
        assert_eq!(
            yar_process_run(&command(timeout_argv), 20, 1024, 1024, cancel, &mut out),
            5
        );

        let output_argv = runtime_slice(&["/bin/sh", "-c", "while :; do printf x; done"]);
        assert_eq!(
            yar_process_run(&command(output_argv), 5_000, 1, 1024, cancel, &mut out),
            6
        );
    }
}
