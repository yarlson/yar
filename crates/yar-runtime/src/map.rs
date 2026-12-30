use std::ptr;

use crate::memory::{self, CloneFn, DropFn};
use crate::{YarSlice, YarStr};

const INIT_CAP: i32 = 8;
const LOAD_NUM: i64 = 3;
const LOAD_DEN: i64 = 4;

const KEY_STR: i32 = 3;
const SLOT_ALIGN: i32 = size_of::<usize>() as i32;

#[repr(C)]
struct RuntimeMap {
    entries: *mut u8,
    count: i32,
    cap: i32,
    key_size: i32,
    value_size: i32,
    value_offset: i32,
    bucket_size: i32,
    key_kind: i32,
    drop_value: DropFn,
    clone_value: CloneFn,
}

pub(crate) fn new(
    key_kind: i32,
    key_size: i32,
    value_size: i32,
    drop_value: DropFn,
    clone_value: CloneFn,
) -> *mut u8 {
    if key_size <= 0 || value_size <= 0 {
        super::runtime_fail(b"runtime failure: invalid map layout\n");
    }

    let Some((value_offset, bucket_size)) = aligned_slot_end(SLOT_ALIGN, key_size)
        .and_then(|value_offset| Some((value_offset, aligned_slot_end(value_offset, value_size)?)))
    else {
        super::runtime_fail(b"runtime failure: invalid map layout\n");
    };

    let map = memory::alloc(size_of::<RuntimeMap>()).cast::<RuntimeMap>();
    // SAFETY: map points to writable runtime-managed memory sized for RuntimeMap.
    unsafe {
        ptr::write(
            map,
            RuntimeMap {
                entries: alloc_entries(INIT_CAP, bucket_size),
                count: 0,
                cap: INIT_CAP,
                key_size,
                value_size,
                value_offset,
                bucket_size,
                key_kind,
                drop_value,
                clone_value,
            },
        );
    }
    map.cast::<u8>()
}

/// Stores the pair and takes ownership of both the key and the value.
pub(crate) fn set(map_ptr: *mut u8, key: *const u8, value: *const u8) {
    let map = checked_map(map_ptr);
    if key.is_null() || value.is_null() {
        super::runtime_fail(b"runtime failure: invalid map access\n");
    }

    // SAFETY: map/key/value are runtime ABI pointers validated above.
    unsafe {
        if i64::from((*map).count + 1) * LOAD_DEN > i64::from((*map).cap) * LOAD_NUM {
            grow(map);
        }
        let (bucket, found) = find_slot(map, key);
        if found {
            drop_value(map, bucket);
        }
        insert_existing(map, key, value);
        if found {
            // The entry keeps the key that it already has.
            drop_key(map, key.cast_mut());
        }
    }
}

/// Frees the map, its keys, and its values. Null is ignored.
///
/// # Safety
///
/// `map_ptr` must be null or a live map that has no other owner.
pub(crate) unsafe fn free(map_ptr: *mut u8) {
    unsafe { memory::drop_box(map_ptr, 1, 0, Some(drop_entries)) };
}

unsafe extern "C" fn drop_entries(map_ptr: *mut u8) {
    let map = map_ptr.cast::<RuntimeMap>();
    unsafe {
        for idx in 0..(*map).cap {
            let bucket = bucket_at(map, idx);
            if *bucket != 0 {
                drop_key(map, bucket.add(SLOT_ALIGN as usize));
                drop_value(map, bucket);
            }
        }
        memory::free((*map).entries);
    }
}

/// Returns an independent copy of the map.
///
/// # Safety
///
/// `map_ptr` must be a live map.
pub(crate) unsafe fn clone(map_ptr: *mut u8) -> *mut u8 {
    let map = checked_map(map_ptr).cast();
    unsafe { memory::clone_box(map, 1, size_of::<RuntimeMap>(), Some(copy_entries)) }
}

/// Gives a bitwise copy of a map its own entries.
unsafe extern "C" fn copy_entries(map_ptr: *mut u8) {
    let map = map_ptr.cast::<RuntimeMap>();
    unsafe {
        let shared = (*map).entries;
        (*map).entries = alloc_entries((*map).cap, (*map).bucket_size);
        ptr::copy_nonoverlapping(
            shared,
            (*map).entries,
            ((*map).cap * (*map).bucket_size) as usize,
        );
        for idx in 0..(*map).cap {
            let bucket = bucket_at(map, idx);
            if *bucket == 0 {
                continue;
            }
            retain_key(map, bucket.add(SLOT_ALIGN as usize));
            if let Some(clone_value) = (*map).clone_value {
                clone_value(bucket.add((*map).value_offset as usize));
            }
        }
    }
}

unsafe fn retain_key(map: *const RuntimeMap, key: *const u8) {
    unsafe {
        if (*map).key_kind == KEY_STR {
            memory::retain(ptr::read_unaligned(key.cast::<YarStr>()).ptr);
        }
    }
}

unsafe fn drop_key(map: *const RuntimeMap, key: *mut u8) {
    unsafe {
        if (*map).key_kind == KEY_STR {
            crate::string::release(ptr::read_unaligned(key.cast::<YarStr>()));
        }
    }
}

unsafe fn drop_value(map: *const RuntimeMap, bucket: *mut u8) {
    unsafe {
        if let Some(drop_value) = (*map).drop_value {
            drop_value(bucket.add((*map).value_offset as usize));
        }
    }
}

/// Returns the memory of the value, or null for a missing key. The map keeps
/// ownership.
pub(crate) fn find(map_ptr: *mut u8, key: *const u8) -> *mut u8 {
    let map = checked_map(map_ptr);
    if key.is_null() {
        super::runtime_fail(b"runtime failure: invalid map access\n");
    }

    // SAFETY: map/key are runtime ABI pointers validated above.
    unsafe {
        let (bucket, found) = find_slot(map, key);
        if found {
            bucket.add((*map).value_offset as usize)
        } else {
            ptr::null_mut()
        }
    }
}

pub(crate) fn has(map_ptr: *mut u8, key: *const u8) -> i32 {
    let map = checked_map(map_ptr);
    if key.is_null() {
        super::runtime_fail(b"runtime failure: invalid map access\n");
    }

    // SAFETY: map/key are runtime ABI pointers validated above.
    let found = unsafe {
        let (_, found) = find_slot(map, key);
        found
    };
    i32::from(found)
}

pub(crate) fn delete(map_ptr: *mut u8, key: *const u8) {
    let map = checked_map(map_ptr);
    if key.is_null() {
        super::runtime_fail(b"runtime failure: invalid map access\n");
    }

    // SAFETY: map/key are runtime ABI pointers validated above.
    unsafe {
        let (bucket, found) = find_slot(map, key);
        if !found {
            return;
        }

        drop_key(map, bucket.add(SLOT_ALIGN as usize));
        drop_value(map, bucket);
        ptr::write_bytes(bucket, 0, (*map).bucket_size as usize);
        (*map).count -= 1;

        let mask = (*map).cap - 1;
        let mut idx = (bucket_index(map, bucket) + 1) & mask;
        loop {
            let next = bucket_at(map, idx);
            if *next == 0 {
                break;
            }

            let saved = std::slice::from_raw_parts(next, (*map).bucket_size as usize).to_vec();
            ptr::write_bytes(next, 0, (*map).bucket_size as usize);
            (*map).count -= 1;
            insert_existing(
                map,
                saved.as_ptr().add(SLOT_ALIGN as usize),
                saved.as_ptr().add((*map).value_offset as usize),
            );
            idx = (idx + 1) & mask;
        }
    }
}

pub(crate) fn len(map_ptr: *mut u8) -> i32 {
    let map = checked_map(map_ptr);
    // SAFETY: checked_map returns a non-null RuntimeMap pointer.
    unsafe { (*map).count }
}

pub(crate) fn keys(map_ptr: *mut u8) -> YarSlice {
    let map = checked_map(map_ptr);
    // SAFETY: checked_map returns a non-null RuntimeMap pointer.
    unsafe {
        if (*map).count == 0 {
            return YarSlice {
                ptr: ptr::null_mut(),
                len: 0,
                cap: 0,
            };
        }

        let total_size = i64::from((*map).count) * i64::from((*map).key_size);
        let out = memory::alloc(total_size as usize);
        let mut copied = 0_i32;
        for idx in 0..(*map).cap {
            let bucket = bucket_at(map, idx);
            if *bucket == 0 {
                continue;
            }
            ptr::copy_nonoverlapping(
                bucket.add(SLOT_ALIGN as usize),
                out.add((copied * (*map).key_size) as usize),
                (*map).key_size as usize,
            );
            retain_key(map, bucket.add(SLOT_ALIGN as usize));
            copied += 1;
        }

        YarSlice {
            ptr: out,
            len: copied,
            cap: copied,
        }
    }
}

fn checked_map(map_ptr: *mut u8) -> *mut RuntimeMap {
    if map_ptr.is_null() {
        super::runtime_fail(b"runtime failure: invalid map access\n");
    }
    map_ptr.cast::<RuntimeMap>()
}

fn alloc_entries(cap: i32, bucket_size: i32) -> *mut u8 {
    let total_size = i64::from(cap) * i64::from(bucket_size);
    memory::alloc(total_size as usize)
}

fn aligned_slot_end(offset: i32, size: i32) -> Option<i32> {
    offset
        .checked_add(size)?
        .checked_add(SLOT_ALIGN - 1)
        .map(|end| end / SLOT_ALIGN * SLOT_ALIGN)
}

unsafe fn grow(map: *mut RuntimeMap) {
    let old_cap = unsafe { (*map).cap };
    let old_entries = unsafe { (*map).entries };
    let new_cap = old_cap * 2;

    unsafe {
        (*map).cap = new_cap;
        (*map).entries = alloc_entries(new_cap, (*map).bucket_size);
        (*map).count = 0;

        for idx in 0..old_cap {
            let bucket = old_entries.add((idx * (*map).bucket_size) as usize);
            if *bucket == 0 {
                continue;
            }
            insert_existing(
                map,
                bucket.add(SLOT_ALIGN as usize),
                bucket.add((*map).value_offset as usize),
            );
        }
        memory::free(old_entries);
    }
}

unsafe fn insert_existing(map: *mut RuntimeMap, key: *const u8, value: *const u8) {
    let (bucket, found) = unsafe { find_slot(map, key) };
    unsafe {
        if !found {
            *bucket = 1;
            ptr::copy_nonoverlapping(
                key,
                bucket.add(SLOT_ALIGN as usize),
                (*map).key_size as usize,
            );
            (*map).count += 1;
        }
        ptr::copy_nonoverlapping(
            value,
            bucket.add((*map).value_offset as usize),
            (*map).value_size as usize,
        );
    }
}

unsafe fn find_slot(map: *mut RuntimeMap, key: *const u8) -> (*mut u8, bool) {
    let hash = unsafe { hash_key(map, key) };
    let mask = unsafe { (*map).cap - 1 };
    let mut idx = (hash & mask as u64) as i32;

    loop {
        let bucket = unsafe { bucket_at(map, idx) };
        unsafe {
            if *bucket == 0 {
                return (bucket, false);
            }
            if keys_equal(map, bucket.add(SLOT_ALIGN as usize), key) {
                return (bucket, true);
            }
        }
        idx = (idx + 1) & mask;
    }
}

unsafe fn bucket_at(map: *const RuntimeMap, idx: i32) -> *mut u8 {
    unsafe { (*map).entries.add((idx * (*map).bucket_size) as usize) }
}

unsafe fn bucket_index(map: *const RuntimeMap, bucket: *const u8) -> i32 {
    unsafe { (bucket.offset_from((*map).entries) / (*map).bucket_size as isize) as i32 }
}

unsafe fn hash_key(map: *const RuntimeMap, key: *const u8) -> u64 {
    let mut hash = 14_695_981_039_346_656_037_u64;
    let bytes = unsafe {
        if (*map).key_kind == KEY_STR {
            let key = ptr::read_unaligned(key.cast::<YarStr>());
            raw_bytes(key.ptr.cast_const(), key.len)
        } else {
            raw_bytes(key, i64::from((*map).key_size))
        }
    };

    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash
}

unsafe fn keys_equal(map: *const RuntimeMap, a: *const u8, b: *const u8) -> bool {
    unsafe {
        if (*map).key_kind == KEY_STR {
            let a = ptr::read_unaligned(a.cast::<YarStr>());
            let b = ptr::read_unaligned(b.cast::<YarStr>());
            return a.len == b.len
                && raw_bytes(a.ptr.cast_const(), a.len) == raw_bytes(b.ptr.cast_const(), b.len);
        }

        raw_bytes(a, i64::from((*map).key_size)) == raw_bytes(b, i64::from((*map).key_size))
    }
}

unsafe fn raw_bytes<'a>(ptr: *const u8, len: i64) -> &'a [u8] {
    if len <= 0 {
        return &[];
    }
    if ptr.is_null() {
        super::runtime_fail(b"runtime failure: invalid map key\n");
    }
    unsafe { std::slice::from_raw_parts(ptr, len as usize) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_clears_pointer_bytes_from_live_entry_storage() {
        let map = new(
            1,
            size_of::<i32>() as i32,
            size_of::<usize>() as i32,
            None,
            None,
        );
        let key = 7_i32;
        let value = Box::into_raw(Box::new(11_u8)) as usize;
        set(
            map,
            (&key as *const i32).cast::<u8>(),
            (&value as *const usize).cast::<u8>(),
        );
        delete(map, (&key as *const i32).cast::<u8>());

        let map = map.cast::<RuntimeMap>();
        let storage = unsafe {
            std::slice::from_raw_parts((*map).entries, ((*map).cap * (*map).bucket_size) as usize)
        };
        assert!(storage.iter().all(|&byte| byte == 0));

        // SAFETY: value came from Box::into_raw and is reclaimed once.
        unsafe { drop(Box::from_raw(value as *mut u8)) };
    }
}
