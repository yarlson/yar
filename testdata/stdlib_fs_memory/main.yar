package main

import "std/fs"
import "std/sort"
import "std/stdio"

fn note(what str, err error) void {
    print("${what}: ${err}\n")
}

fn kind(name str) str {
    found := fs.Read.lstat(name) or |err| {
        return to_str(err)
    }
    match found {
    case fs.EntryKind.File {
        return "file"
    }
    case fs.EntryKind.Directory {
        return "directory"
    }
    case fs.EntryKind.Symlink {
        return "link"
    }
    case fs.EntryKind.Other {
        return "other"
    }
    }
}

fn list(name str) !str {
    entries := fs.Read.read_dir(name)?
    names := []str{}
    for i := 0; i < len(entries); i += 1 {
        text := entries[i].name
        if entries[i].is_dir {
            text += "/"
        }
        names = append(names, text)
    }
    sort.strings(names)
    out := ""
    for i := 0; i < len(names); i += 1 {
        out += " " + names[i]
    }
    return out
}

// The text must be the same on the disk and in memory.
fn story() !void {
    root := fs.Read.real_path(fs.Write.temp_dir("yar-memory-")?)?
    print("empty:${list(root)?}\n")
    fs.Write.mkdir_all(root + "/a/b")?
    fs.Write.mkdir_all(root + "/a/b")?
    fs.Write.write_file(root + "/a/one", "1")?
    fs.Write.write_file(root + "/a/one", "one")?
    fs.Write.write_file(root + "/a/b/two", "two")?
    fs.Write.set_mode(root + "/a/one", 384)?
    fs.Write.symlink("b/two", root + "/a/link")?
    fs.Write.symlink("a", root + "/dir")?
    fs.Write.symlink("loop", root + "/loop")?
    fs.Write.symlink("missing", root + "/broken")?
    print("list:${list(root)?};${list(root + "/dir")?}\n")
    print("${fs.Read.read_file(root + "/dir/link")?} ${fs.Read.mode(root + "/dir/one")?} ${fs.Read.read_link(root + "/a/link")?}\n")
    print("${kind(root + "/dir")} ${kind(root + "/dir/one")} ${kind(root + "/dir/")} ${kind(root + "/none")} ${kind(root + "/broken")}\n")
    print("${fs.Read.real_path(root + "/dir/../dir/link")? == root + "/a/b/two"}\n")
    print("${fs.Read.file_id(root + "/dir/link")? == fs.Read.file_id(root + "/a/b/two")?}\n")

    failures(root)

    file := fs.Write.open_write(root + "/open")?
    print("${file.write("hello ")?} ${file.write("file")?}\n")
    file.close()?
    file.close() or |err| {
        note("close twice", err)
    }
    file = fs.Read.open_read(root + "/open")?
    print("[${file.read(6)?}][${file.read(100)?}][${file.read(100)?}]\n")
    file.close()?

    first := fs.Write.open_shared(root + "/shared")?
    second := fs.Write.open_shared(root + "/shared")?
    first.append("0123456789")?
    print("${first.try_lock()?} ${second.try_lock()?}")
    first.unlock()?
    print(" ${second.try_lock()?} ${first.try_lock()?}")
    second.close()?
    print(" ${first.try_lock()?}\n")
    fs.Write.write_file(root + "/new", "new")?
    fs.Write.rename(root + "/new", root + "/shared")?
    first.truncate(4)?
    print("${first.read_at(1, 100)?} ${fs.Read.read_file(root + "/shared")?}\n")
    first.close()?

    fs.copy(root + "/a", root + "/copy")?
    print("copy:${list(root + "/copy")?} ${fs.Read.read_file(root + "/copy/link")?} ${fs.Read.mode(root + "/copy/one")?}\n")
    fs.Write.rename(root + "/copy", root + "/moved")?
    print("moved:${list(root + "/moved/b")?} ${kind(root + "/copy")}\n")
    fs.Write.remove_all(root + "/dir")?
    print("${kind(root + "/dir")} ${kind(root + "/a/one")}\n")
    fs.Write.remove_all(root + "/a")?
    fs.Write.remove_all(root + "/a")?
    fs.Write.mkdir_all(root + "/gone")?
    fs.Write.remove_dir(root + "/gone")?
    print("left:${list(root)?}\n")
    fs.Write.remove_all(root)?
    print("${kind(root)}\n")
}

fn read(name str) !void {
    print("${name} has ${len(fs.Read.read_file(name)?)} bytes\n")
}

fn read_entries(name str) !void {
    fs.Read.read_dir(name)?
}

fn read_target(name str) !void {
    fs.Read.read_link(name)?
}

fn failures(root str) void {
    read(root + "/none") or |err| {
        note("read missing", err)
    }
    read(root + "/loop") or |err| {
        note("read loop", err)
    }
    read(root + "/a") or |err| {
        note("read directory", err)
    }
    read_entries(root + "/a/one") or |err| {
        note("list file", err)
    }
    read_target(root + "/a/one") or |err| {
        note("link of file", err)
    }
    fs.Write.symlink("x", root + "/a/one") or |err| {
        note("link over file", err)
    }
    fs.Write.mkdir_all(root + "/a/one") or |err| {
        note("directory over file", err)
    }
    fs.Write.remove_dir(root + "/a") or |err| {
        note("remove full", err)
    }
    fs.Write.rename(root + "/none", root + "/other") or |err| {
        note("rename missing", err)
    }
    fs.Write.rename(root + "/a", root + "/a/b/c") or |err| {
        note("rename into itself", err)
    }
    fs.Write.write_file(root + "/a", "x") or |err| {
        note("write directory", err)
    }
    fs.copy(root + "/a", root + "/a/b/c") or |err| {
        note("copy into itself", err)
    }
    fs.Write.set_mode(root + "/none", 420) or |err| {
        note("mode of missing", err)
    }
}

fn told() !str {
    out := stdio.capture()
    provide { stdio.Out = out } {
        story() or |err| {
            print("stopped: ${err}\n")
        }
    }
    return out.out()
}

fn main() !i32 needs { fs.Read, fs.Write } {
    on_disk := told()?
    print(on_disk)
    memory := fs.memory()
    provide { fs.Read = memory, fs.Write = memory } {
        in_memory := told()?
        if in_memory != on_disk {
            print("-- but in memory:\n${in_memory}")
            return 1
        }
    }
    return 0
}
