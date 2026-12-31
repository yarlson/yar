package fs

// Read looks at files and cannot change them. `main` and tests that list it get the
// disk, and memory() makes one for tests.
pub interface Read {
    read_file(path str) !str
    read_dir(path str) ![]DirEntry
    stat(path str) !EntryKind
    // lstat is stat without following a link at the end of path.
    lstat(path str) !EntryKind
    // read_link returns the target as it is stored in the link.
    read_link(path str) !str
    // real_path returns the absolute path without links.
    real_path(path str) !str
    // file_id returns the same text for each path that leads to the same file.
    file_id(path str) !str
    // mode returns the Unix permissions, such as 420 for rw-r--r--.
    mode(path str) !i32
    open_read(path str) !File
}

// Write changes files. `main` and tests that list it get the disk, and memory()
// makes one for tests.
pub interface Write {
    write_file(path str, data str) !void
    // mkdir_all creates the directory and the ones above it that are missing.
    mkdir_all(path str) !void
    // remove_all removes a file, or a directory with everything in it. It succeeds when
    // there is nothing at the path.
    remove_all(path str) !void
    // remove_dir removes an empty directory.
    remove_dir(path str) !void
    // rename replaces the file at the new path if there is one.
    rename(from str, to str) !void
    // copy_file copies one file or link. Use copy for a directory.
    copy_file(from str, to str) !void
    // symlink creates a link at path. A relative target starts at the directory of
    // the link, and the target does not have to exist.
    symlink(target str, path str) !void
    set_mode(path str, mode i32) !void
    // temp_dir creates a new directory with a name that starts with prefix.
    temp_dir(prefix str) !str
    open_write(path str) !File
    // open_shared creates the file if it does not exist. The file can also be read.
    open_shared(path str) !SharedFile
}

struct DiskRead {}

pub fn system_read() Read {
    return DiskRead{}
}

fn (d DiskRead) read_file(path str) !str {
    return read_file(path)
}

fn (d DiskRead) read_dir(path str) ![]DirEntry {
    return read_dir(path)
}

fn (d DiskRead) stat(path str) !EntryKind {
    return stat(path)
}

fn (d DiskRead) lstat(path str) !EntryKind {
    return lstat(path)
}

fn (d DiskRead) read_link(path str) !str {
    return read_link(path)
}

fn (d DiskRead) real_path(path str) !str {
    return real_path(path)
}

fn (d DiskRead) file_id(path str) !str {
    return file_id(path)
}

fn (d DiskRead) mode(path str) !i32 {
    return mode(path)
}

fn (d DiskRead) open_read(path str) !File {
    return File{handle: open_read_handle(path)?}
}

struct DiskWrite {}

pub fn system_write() Write {
    return DiskWrite{}
}

fn (d DiskWrite) write_file(path str, data str) !void {
    return write_file(path, data)
}

fn (d DiskWrite) mkdir_all(path str) !void {
    return mkdir_all(path)
}

fn (d DiskWrite) remove_all(path str) !void {
    return remove_all(path)
}

fn (d DiskWrite) remove_dir(path str) !void {
    return remove_dir(path)
}

fn (d DiskWrite) rename(from str, to str) !void {
    return rename(from, to)
}

fn (d DiskWrite) copy_file(from str, to str) !void {
    return copy_file(from, to)
}

fn (d DiskWrite) symlink(target str, path str) !void {
    return symlink(target, path)
}

fn (d DiskWrite) set_mode(path str, mode i32) !void {
    return set_mode(path, mode)
}

fn (d DiskWrite) temp_dir(prefix str) !str {
    return temp_dir(prefix)
}

fn (d DiskWrite) open_write(path str) !File {
    return File{handle: open_write_handle(path)?}
}

fn (d DiskWrite) open_shared(path str) !SharedFile {
    return SharedFile{handle: open_shared_handle(path)?}
}
