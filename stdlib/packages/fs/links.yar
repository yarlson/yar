package fs

fn symlink(target str, path str) !void {
    panic("fs.symlink intrinsic")
}

fn read_link(path str) !str {
    panic("fs.read_link intrinsic")
}

fn lstat(path str) !EntryKind {
    panic("fs.lstat intrinsic")
}

fn real_path(path str) !str {
    panic("fs.real_path intrinsic")
}

fn file_id(path str) !str {
    panic("fs.file_id intrinsic")
}
