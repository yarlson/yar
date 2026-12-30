use std::ptr;

use crate::YarStr;

pub(crate) fn equal(a_ptr: *const u8, a_len: i64, b_ptr: *const u8, b_len: i64) -> i32 {
    if a_len != b_len {
        return 0;
    }

    let Some(a) = (unsafe { bytes(a_ptr, a_len) }) else {
        return 0;
    };
    let Some(b) = (unsafe { bytes(b_ptr, b_len) }) else {
        return 0;
    };

    i32::from(a == b)
}

pub(crate) fn concat(a_ptr: *const u8, a_len: i64, b_ptr: *const u8, b_len: i64) -> YarStr {
    let Some(a) = (unsafe { bytes(a_ptr, a_len) }) else {
        super::runtime_fail(b"runtime failure: invalid string length\n");
    };
    let Some(b) = (unsafe { bytes(b_ptr, b_len) }) else {
        super::runtime_fail(b"runtime failure: invalid string length\n");
    };

    let Some(len) = a.len().checked_add(b.len()) else {
        super::runtime_fail(b"runtime failure: invalid string length\n");
    };

    if len == 0 {
        return YarStr {
            ptr: ptr::null_mut(),
            len: 0,
        };
    }

    let ptr = super::memory::alloc(len);
    // SAFETY: ptr points to len writable bytes allocated above. The source
    // slices are live for the duration of this call.
    unsafe {
        ptr::copy_nonoverlapping(a.as_ptr(), ptr, a.len());
        ptr::copy_nonoverlapping(b.as_ptr(), ptr.add(a.len()), b.len());
    }

    YarStr {
        ptr,
        len: len as i64,
    }
}

/// Copies a byte range into a string with its own storage.
pub(crate) fn substring(data: *const u8, len: i64) -> YarStr {
    concat(data, len, ptr::null(), 0)
}

/// # Safety
///
/// The caller must own one count of `value`.
pub(crate) unsafe fn release(value: YarStr) {
    unsafe {
        if super::memory::release(value.ptr) {
            super::memory::free(value.ptr);
        }
    }
}

pub(crate) fn from_owned(value: String) -> YarStr {
    from_bytes(value.as_bytes())
}

pub(crate) fn from_bytes(bytes: &[u8]) -> YarStr {
    if bytes.is_empty() {
        return YarStr {
            ptr: ptr::null_mut(),
            len: 0,
        };
    }

    let ptr = super::memory::alloc(bytes.len());
    // SAFETY: ptr points to bytes.len() writable bytes allocated above.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    }
    YarStr {
        ptr,
        len: bytes.len() as i64,
    }
}

pub(crate) unsafe fn bytes<'a>(ptr: *const u8, len: i64) -> Option<&'a [u8]> {
    if len < 0 {
        return None;
    }

    if len == 0 {
        return Some(&[]);
    }

    if ptr.is_null() {
        return None;
    }

    let len = usize::try_from(len).ok()?;
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}
