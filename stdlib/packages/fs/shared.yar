package fs

// SharedFile is an open file that tasks can share. Each read names its position,
// and each write goes to the end, so there is no common position.
pub struct SharedFile {
    handle i64
}

fn open_shared_handle(path str) !i64 {
    panic("fs.open_shared_handle intrinsic")
}

fn read_at_handle(handle i64, offset i64, max_bytes i32) !str {
    panic("fs.read_at_handle intrinsic")
}

fn append_handle(handle i64, data str) !void {
    panic("fs.append_handle intrinsic")
}

fn truncate_handle(handle i64, size i64) !void {
    panic("fs.truncate_handle intrinsic")
}

fn sync_handle(handle i64) !void {
    panic("fs.sync_handle intrinsic")
}

fn try_lock_handle(handle i64) !i32 {
    panic("fs.try_lock_handle intrinsic")
}

fn unlock_handle(handle i64) !void {
    panic("fs.unlock_handle intrinsic")
}

// rename replaces the file at the new path if there is one.
pub fn rename(from str, to str) !void {
    panic("fs.rename intrinsic")
}

// open_shared creates the file if it does not exist.
pub fn open_shared(path str) !SharedFile {
    return SharedFile{handle: open_shared_handle(path)?}
}

// read_at returns fewer bytes than max_bytes only at the end of the file.
pub fn (f SharedFile) read_at(offset i64, max_bytes i32) !str {
    return read_at_handle(f.handle, offset, max_bytes)
}

pub fn (f SharedFile) append(data str) !void {
    append_handle(f.handle, data)?
}

pub fn (f SharedFile) truncate(size i64) !void {
    truncate_handle(f.handle, size)?
}

// sync returns when the data is on the disk.
pub fn (f SharedFile) sync() !void {
    sync_handle(f.handle)?
}

// try_lock tells if this open file now has the lock. The lock keeps out other
// open files of the same path, also in other processes, that call try_lock too.
pub fn (f SharedFile) try_lock() !bool {
    return try_lock_handle(f.handle)? == 1
}

pub fn (f SharedFile) unlock() !void {
    unlock_handle(f.handle)?
}

pub fn (f SharedFile) close() !void {
    close_handle(f.handle)?
}
