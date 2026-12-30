use std::ffi::{CStr, c_char};
use std::ptr;
use std::sync::{Mutex, OnceLock};

use crate::{YarProcessResult, YarSlice, YarStr};

pub(crate) const HOST_OK: i32 = 0;
pub(crate) const HOST_NOT_FOUND: i32 = 1;
pub(crate) const HOST_INVALID_ARGUMENT: i32 = 3;
pub(crate) const HOST_IO: i32 = 4;

static ARGS: OnceLock<Mutex<Vec<Vec<u8>>>> = OnceLock::new();

pub(crate) fn set_args(argc: i32, argv: *mut *mut c_char) {
    let args = ARGS.get_or_init(|| Mutex::new(Vec::new()));
    let mut values = args.lock().unwrap_or_else(|err| err.into_inner());
    values.clear();

    if argc <= 0 || argv.is_null() {
        return;
    }

    for idx in 0..argc {
        // SAFETY: argv is provided by the native process entry point. A null
        // element is treated like the previous runtime contract: an empty string.
        let arg = unsafe { *argv.add(idx as usize) };
        if arg.is_null() {
            values.push(Vec::new());
            continue;
        }

        // SAFETY: process argv entries are null-terminated C strings.
        values.push(unsafe { CStr::from_ptr(arg) }.to_bytes().to_vec());
    }
}

pub(crate) fn process_args(out: *mut YarSlice) {
    if out.is_null() {
        return;
    }

    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, empty_slice());
    }

    let Some(args) = ARGS.get() else {
        return;
    };
    let values = args.lock().unwrap_or_else(|err| err.into_inner()).clone();
    if values.is_empty() {
        return;
    }

    let total = values
        .len()
        .checked_mul(size_of::<YarStr>())
        .and_then(|size| i64::try_from(size).ok())
        .unwrap_or_else(|| super::runtime_fail(b"runtime failure: invalid argv size\n"));
    let ptr = super::memory::alloc(total as usize).cast::<YarStr>();

    for (idx, value) in values.iter().enumerate() {
        // SAFETY: ptr points to values.len() YarStr slots allocated above.
        unsafe {
            ptr::write(ptr.add(idx), string_from_bytes(value));
        }
    }

    let len = i32::try_from(values.len())
        .unwrap_or_else(|_| super::runtime_fail(b"runtime failure: invalid argv size\n"));
    // SAFETY: out is an out-pointer from generated code and ptr is runtime-managed.
    unsafe {
        ptr::write(
            out,
            YarSlice {
                ptr: ptr.cast::<u8>(),
                len,
                cap: len,
            },
        );
    }
}

pub(crate) fn env_lookup(name: YarStr, out: *mut YarStr) -> i32 {
    if out.is_null() {
        return HOST_IO;
    }
    // SAFETY: out is an out-pointer from generated code.
    unsafe {
        ptr::write(out, empty_str());
    }

    let Some(name) = checked_string_bytes(name, true) else {
        return HOST_INVALID_ARGUMENT;
    };
    let Ok(name) = std::str::from_utf8(name) else {
        return HOST_INVALID_ARGUMENT;
    };

    let Some(value) = std::env::var_os(name) else {
        return HOST_NOT_FOUND;
    };
    let value = os_string_bytes(value);
    // SAFETY: out is an out-pointer from generated code.
    unsafe {
        ptr::write(out, string_from_bytes(&value));
    }
    HOST_OK
}

pub(crate) fn checked_string_bytes(value: YarStr, allow_empty: bool) -> Option<&'static [u8]> {
    if value.len < 0 || (value.ptr.is_null() && value.len != 0) {
        return None;
    }
    if !allow_empty && value.len == 0 {
        return None;
    }
    let bytes = unsafe { string_bytes(value) };
    if bytes.contains(&0) {
        return None;
    }
    Some(bytes)
}

unsafe fn string_bytes<'a>(value: YarStr) -> &'a [u8] {
    if value.len == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(value.ptr.cast_const(), value.len as usize) }
}

pub(crate) fn string_from_bytes(value: &[u8]) -> YarStr {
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

pub(crate) fn empty_process_result() -> YarProcessResult {
    YarProcessResult {
        exit_code: 0,
        stdout: empty_str(),
        stderr: empty_str(),
    }
}

pub(crate) fn write_process_result(out: *mut YarProcessResult, value: YarProcessResult) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn empty_slice() -> YarSlice {
    YarSlice {
        ptr: ptr::null_mut(),
        len: 0,
        cap: 0,
    }
}

#[cfg(unix)]
fn os_string_bytes(value: std::ffi::OsString) -> Vec<u8> {
    use std::os::unix::ffi::OsStringExt;

    value.into_vec()
}

#[cfg(not(unix))]
fn os_string_bytes(value: std::ffi::OsString) -> Vec<u8> {
    value.to_string_lossy().into_owned().into_bytes()
}
