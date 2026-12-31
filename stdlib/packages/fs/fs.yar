package fs

pub error AlreadyExists
pub error CrossDevice
pub error IO
pub error InvalidArgument
pub error InvalidPath
pub error NotFound
pub error PermissionDenied

pub struct DirEntry {
    pub name str
    pub is_dir bool
}

pub enum EntryKind {
    File
    Directory
    Other
    // Only lstat returns this case.
    Symlink
}

// File is an open file with a position. It is for one task.
pub struct File {
    handle i64
    // Only for a file of memory().
    open chan[OpenFile]
}

pub fn (f File) read(max_bytes i32) !str {
    if f.handle == in_memory() {
        return read_open(f, max_bytes)
    }
    return read_handle(f.handle, max_bytes)
}

pub fn (f File) write(data str) !i32 {
    if f.handle == in_memory() {
        return write_open(f, data)
    }
    return write_handle(f.handle, data)
}

pub fn (f File) close() !void {
    if f.handle == in_memory() {
        return close_open(f)
    }
    close_handle(f.handle)?
}

// The handle of a file that is not on a disk.
fn in_memory() i64 {
    return -1
}

fn read_file(path str) !str {
    panic("fs.read_file intrinsic")
}

fn write_file(path str, data str) !void {
    panic("fs.write_file intrinsic")
}

fn read_dir(path str) ![]DirEntry {
    panic("fs.read_dir intrinsic")
}

fn stat(path str) !EntryKind {
    panic("fs.stat intrinsic")
}

fn mkdir_all(path str) !void {
    panic("fs.mkdir_all intrinsic")
}

fn remove_all(path str) !void {
    panic("fs.remove_all intrinsic")
}

fn temp_dir(prefix str) !str {
    panic("fs.temp_dir intrinsic")
}

fn open_read_handle(path str) !i64 {
    panic("fs.open_read_handle intrinsic")
}

fn open_write_handle(path str) !i64 {
    panic("fs.open_write_handle intrinsic")
}

fn read_handle(handle i64, max_bytes i32) !str {
    panic("fs.read_handle intrinsic")
}

fn write_handle(handle i64, data str) !i32 {
    panic("fs.write_handle intrinsic")
}

fn close_handle(handle i64) !void {
    panic("fs.close_handle intrinsic")
}
