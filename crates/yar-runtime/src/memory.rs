//! Explicit heap memory for generated code.
//!
//! Every allocation has a header in front of the returned pointer. `str` data
//! and channels are shared through its count; every other allocation has one
//! owner that frees it. String literals are static and carry `STATIC_COUNT`.

use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::cell::{Cell, RefCell};
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering, fence};

const ALIGN: usize = 16;
const STATIC_COUNT: i64 = -1;
const FREED_COUNT: i64 = i64::MIN;

#[repr(C, align(16))]
struct Header {
    count: AtomicI64,
    size: usize,
}

/// Allocations that are not freed yet, counted only by the memory check.
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// Drops one value in place. Null means that the type owns no memory.
pub(crate) type DropFn = Option<Glue>;
/// Replaces a bitwise copy in place with an independent value.
pub(crate) type CloneFn = Option<Glue>;

/// `YAR_MEMORY_CHECK=1` keeps freed blocks so that a second free or a use of a
/// freed count is detected, and makes `check_exit` report leaks.
fn checking() -> bool {
    static CHECKING: OnceLock<bool> = OnceLock::new();
    *CHECKING.get_or_init(|| std::env::var_os("YAR_MEMORY_CHECK").is_some_and(|value| value == "1"))
}

fn layout(size: usize) -> Layout {
    size.checked_add(size_of::<Header>())
        .and_then(|total| Layout::from_size_align(total, ALIGN).ok())
        .unwrap_or_else(|| super::runtime_fail(b"runtime failure: invalid allocation size\n"))
}

pub(crate) fn alloc(size: usize) -> *mut u8 {
    // SAFETY: the layout always includes the header, so its size is not zero.
    let block = unsafe { alloc_zeroed(layout(size)) }.cast::<Header>();
    if block.is_null() {
        super::yar_trap_oom();
    }
    // SAFETY: block is a fresh, aligned allocation that starts with a header.
    unsafe {
        block.write(Header {
            count: AtomicI64::new(1),
            size,
        });
        if checking() {
            LIVE.fetch_add(1, Ordering::Relaxed);
        }
        block.add(1).cast()
    }
}

/// # Safety
///
/// `data` must come from `alloc` or be string literal data.
unsafe fn header(data: *mut u8) -> *mut Header {
    unsafe { data.cast::<Header>().sub(1) }
}

/// Frees an allocation that has one owner. Null is ignored.
///
/// # Safety
///
/// `data` must be null or a live pointer from `alloc`.
pub(crate) unsafe fn free(data: *mut u8) {
    if data.is_null() {
        return;
    }
    unsafe {
        let block = header(data);
        if checking() {
            let count = (*block).count.swap(FREED_COUNT, Ordering::AcqRel);
            if count == FREED_COUNT {
                super::runtime_fail(b"runtime failure: memory check: double free\n");
            }
            LIVE.fetch_sub(1, Ordering::Relaxed);
            ptr::write_bytes(data, 0xdd, (*block).size);
            return;
        }
        dealloc(block.cast(), layout((*block).size));
    }
}

/// Adds an owner to shared data. Null and static data are ignored.
///
/// # Safety
///
/// `data` must be null, string literal data, or a live pointer from `alloc`.
pub(crate) unsafe fn retain(data: *mut u8) {
    if data.is_null() {
        return;
    }
    let count = unsafe { &(*header(data)).count };
    if count.load(Ordering::Relaxed) == STATIC_COUNT {
        return;
    }
    if count.fetch_add(1, Ordering::Relaxed) <= 0 {
        super::runtime_fail(b"runtime failure: memory check: use after free\n");
    }
}

/// Removes an owner and returns true when it was the last. The caller then
/// drops the contents and calls `free`.
///
/// # Safety
///
/// `data` must be null, string literal data, or a live pointer from `alloc`.
pub(crate) unsafe fn release(data: *mut u8) -> bool {
    if data.is_null() {
        return false;
    }
    let count = unsafe { &(*header(data)).count };
    if count.load(Ordering::Relaxed) == STATIC_COUNT {
        return false;
    }
    let previous = count.fetch_sub(1, Ordering::Release);
    if previous <= 0 {
        super::runtime_fail(b"runtime failure: memory check: double free\n");
    }
    if previous > 1 {
        return false;
    }
    fence(Ordering::Acquire);
    true
}

type Glue = unsafe extern "C" fn(*mut u8);

/// The values of a box that one glue function handles.
#[derive(Clone, Copy)]
struct Work {
    data: *mut u8,
    count: usize,
    size: usize,
    glue: Glue,
}

/// Work that nested glue calls leave for the outermost one, so that a long chain
/// of boxes needs no recursion.
struct Pending {
    running: Cell<bool>,
    work: RefCell<Vec<Work>>,
}

impl Pending {
    const fn new() -> Self {
        Self {
            running: Cell::new(false),
            work: RefCell::new(Vec::new()),
        }
    }

    /// # Safety
    ///
    /// The box must stay valid for the glue until the outermost call returns.
    unsafe fn run(&self, work: Work, finish: unsafe fn(*mut u8)) {
        if self.running.replace(true) {
            self.work.borrow_mut().push(work);
            return;
        }
        let mut next = Some(work);
        while let Some(work) = next {
            for index in 0..work.count {
                unsafe { (work.glue)(work.data.add(index * work.size)) };
            }
            unsafe { finish(work.data) };
            next = self.work.borrow_mut().pop();
        }
        self.running.set(false);
    }
}

thread_local! {
    static PENDING_DROPS: Pending = const { Pending::new() };
    static PENDING_COPIES: Pending = const { Pending::new() };
}

/// Drops the values in a box, then frees the box. Null is ignored.
///
/// # Safety
///
/// `data` must be null or a live, solely owned pointer from `alloc` that holds
/// `count` values of `size` bytes for `drop_value`.
pub(crate) unsafe fn drop_box(data: *mut u8, count: usize, size: usize, drop_value: DropFn) {
    if data.is_null() {
        return;
    }
    let Some(glue) = drop_value else {
        unsafe { free(data) };
        return;
    };
    let work = Work {
        data,
        count,
        size,
        glue,
    };
    // SAFETY: the box has one owner, which gave it to this call.
    PENDING_DROPS.with(|pending| unsafe { pending.run(work, free) });
}

/// Copies `count` values of `size` bytes into a new box and makes them
/// independent. Null data gives null. The outermost call finishes the copies
/// that nested calls start.
///
/// # Safety
///
/// `data` must be null or hold the values for `clone_value`.
pub(crate) unsafe fn clone_box(
    data: *mut u8,
    count: usize,
    size: usize,
    clone_value: CloneFn,
) -> *mut u8 {
    if data.is_null() {
        return ptr::null_mut();
    }
    let Some(bytes) = count.checked_mul(size) else {
        super::runtime_fail(b"runtime failure: invalid allocation size\n");
    };
    let copy = alloc(bytes);
    unsafe {
        ptr::copy_nonoverlapping(data, copy, bytes);
    }
    if let Some(glue) = clone_value {
        let work = Work {
            data: copy,
            count,
            size,
            glue,
        };
        // SAFETY: the copy is live and no one else uses it yet.
        PENDING_COPIES.with(|pending| unsafe { pending.run(work, |_| {}) });
    }
    copy
}

/// Reports allocations that are still live when `main` returns.
pub(crate) fn check_exit() {
    let live = LIVE.load(Ordering::SeqCst);
    if checking() && live != 0 {
        super::runtime_fail(
            format!("runtime failure: memory check: {live} allocations leaked\n").as_bytes(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_data_is_released_by_its_last_owner() {
        let data = alloc(8);
        // SAFETY: data is live until the last release, then freed once.
        unsafe {
            retain(data);
            assert!(!release(data));
            assert!(release(data));
            free(data);
        }
    }

    #[test]
    fn long_box_chains_clone_and_drop_without_recursion() {
        unsafe extern "C" fn drop_link(value: *mut u8) {
            unsafe { drop_box(*value.cast::<*mut u8>(), 1, 0, Some(drop_link)) };
        }

        unsafe extern "C" fn clone_link(value: *mut u8) {
            unsafe {
                let link = value.cast::<*mut u8>();
                *link = clone_box(*link, 1, size_of::<*mut u8>(), Some(clone_link));
            }
        }

        let mut head = ptr::null_mut::<u8>();
        for _ in 0..1_000_000 {
            let link = alloc(size_of::<*mut u8>());
            // SAFETY: the box holds one pointer.
            unsafe { link.cast::<*mut u8>().write(head) };
            head = link;
        }
        // SAFETY: head and copy each own a whole chain.
        unsafe {
            let copy = clone_box(head, 1, size_of::<*mut u8>(), Some(clone_link));
            drop_box(head, 1, 0, Some(drop_link));
            let mut links = 0;
            let mut link = copy;
            while !link.is_null() {
                links += 1;
                link = *link.cast::<*mut u8>();
            }
            assert_eq!(links, 1_000_000);
            drop_box(copy, 1, 0, Some(drop_link));
        }
    }

    #[test]
    fn static_data_is_never_released() {
        #[repr(C, align(16))]
        struct Literal {
            header: Header,
            text: [u8; 2],
        }
        let mut literal = Literal {
            header: Header {
                count: AtomicI64::new(STATIC_COUNT),
                size: 0,
            },
            text: *b"ok",
        };
        let data = literal.text.as_mut_ptr();
        // SAFETY: data follows a static header, as in generated literals.
        unsafe {
            retain(data);
            assert!(!release(data));
            assert!(!release(data));
        }
    }

    #[test]
    fn allocations_are_zeroed_and_aligned() {
        let data = alloc(24);
        assert_eq!(data as usize % ALIGN, 0);
        // SAFETY: data holds 24 initialized bytes and is freed once.
        unsafe {
            assert_eq!(std::slice::from_raw_parts(data, 24), [0; 24]);
            free(data);
        }
    }
}
