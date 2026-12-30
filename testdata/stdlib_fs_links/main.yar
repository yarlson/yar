package main

import "std/fs"

fn kind_name(kind fs.EntryKind) str {
    match kind {
    case fs.EntryKind.File {
        return "file"
    }
    case fs.EntryKind.Directory {
        return "directory"
    }
    case fs.EntryKind.Symlink {
        return "symlink"
    }
    case fs.EntryKind.Other {
        return "other"
    }
    }
}

fn kind_of(path str) str {
    kind := fs.lstat(path) or |err| {
        return to_str(err)
    }
    return kind_name(kind)
}

fn target_of(path str) str {
    target := fs.read_link(path) or |err| {
        return to_str(err)
    }
    return target
}

fn main() !i32 {
    root := fs.real_path(fs.temp_dir("yar-fs-links-")?)?
    fs.mkdir_all(root + "/data")?
    fs.write_file(root + "/data/note", "hello\n")?

    // A relative target starts at the directory of the link.
    fs.symlink("data/note", root + "/note")?
    fs.symlink("data", root + "/dir")?
    fs.symlink("missing", root + "/broken")?

    print(fs.read_file(root + "/note")?)
    print("note: ${kind_of(root + "/note")} to ${target_of(root + "/note")}\n")
    print("note leads to a ${kind_name(fs.stat(root + "/note")?)}\n")
    print("dir: ${kind_of(root + "/dir")} to ${target_of(root + "/dir")}\n")
    print("dir leads to a ${kind_name(fs.stat(root + "/dir")?)}\n")
    print("broken: ${kind_of(root + "/broken")}\n")
    print("data: ${kind_of(root + "/data")}\n")
    print("absent: ${kind_of(root + "/absent")}\n")

    print("a file has no target: ${target_of(root + "/data/note")}\n")
    print("no file, no target: ${target_of(root + "/absent")}\n")
    fs.symlink("data", root + "/note") or |err| {
        print("a link never replaces a file: ${err}\n")
    }
    print("real path: ${fs.real_path(root + "/dir/../dir/note")? == root + "/data/note"}\n")
    print("same file: ${fs.file_id(root + "/note")? == fs.file_id(root + "/data/note")?}\n")
    print("same as its directory: ${fs.file_id(root + "/data")? == fs.file_id(root + "/data/note")?}\n")

    // remove_all removes a link and leaves its target.
    fs.remove_all(root + "/broken")?
    fs.remove_all(root + "/dir")?
    print("broken: ${kind_of(root + "/broken")}, dir: ${kind_of(root + "/dir")}\n")
    print(fs.read_file(root + "/data/note")?)
    fs.remove_all(root)?
    return 0
}
