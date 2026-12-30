package fs

// symlink creates a link at path. A relative target starts at the directory of
// the link, and the target does not have to exist.
pub fn symlink(target str, path str) !void {
    panic("fs.symlink intrinsic")
}

// read_link returns the target as it is stored in the link.
pub fn read_link(path str) !str {
    panic("fs.read_link intrinsic")
}

// lstat is stat without following a link at the end of path.
pub fn lstat(path str) !EntryKind {
    panic("fs.lstat intrinsic")
}

// real_path returns the absolute path without links.
pub fn real_path(path str) !str {
    panic("fs.real_path intrinsic")
}

// file_id returns the same text for each path that leads to the same file.
pub fn file_id(path str) !str {
    panic("fs.file_id intrinsic")
}
