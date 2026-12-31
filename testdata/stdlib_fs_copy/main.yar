package main

import "std/fs"

fn main() !i32 needs { fs.Read, fs.Write } {
    root := fs.Write.temp_dir("yar-fs-copy-")?
    fs.Write.mkdir_all(root + "/from/sub/deep")?
    fs.Write.write_file(root + "/from/note", "hello\n")?
    fs.Write.write_file(root + "/from/sub/run", "#!/bin/sh\n")?
    fs.Write.set_mode(root + "/from/sub/run", 448)?
    fs.Write.symlink("../note", root + "/from/sub/link")?
    fs.Write.set_mode(root + "/from/sub", 320)?

    fs.copy(root + "/from", root + "/to")?
    print(fs.Read.read_file(root + "/to/note")?)
    print("mode of a file: ${fs.Read.mode(root + "/to/sub/run")?}\n")
    print("mode of a directory: ${fs.Read.mode(root + "/to/sub")?}\n")
    print("the link stays relative: ${fs.Read.read_link(root + "/to/sub/link")?}\n")
    print("the empty directory: ${len(fs.Read.read_dir(root + "/to/sub/deep")?)}\n")

    fs.copy(root + "/from/note", root + "/to/note") or |err| {
        print("copy over a file: ${err}\n")
    }
    fs.copy(root + "/absent", root + "/x") or |err| {
        print("copy of nothing: ${err}\n")
    }
    fs.Write.symlink("from/sub", root + "/inside")?
    fs.copy(root + "/from", root + "/inside/new/copy") or |err| {
        print("copy into itself: ${err}\n")
    }
    fs.copy(root + "/from/sub", root + "/from2")?
    print("copy next to it: ${len(fs.Read.read_dir(root + "/from2")?)}\n")
    fs.Write.set_mode(root + "/from2", 448)?
    fs.Write.set_mode(root + "/to/note", -1) or |err| {
        print("wrong mode: ${err}\n")
    }

    fs.Write.set_mode(root + "/from/sub", 448)?
    fs.Write.set_mode(root + "/to/sub", 448)?
    fs.Write.remove_dir(root + "/to/sub/deep")?
    fs.Write.remove_dir(root + "/to/sub") or |err| {
        print("remove_dir keeps a directory with entries\n")
    }
    print("and it is still there: ${len(fs.Read.read_dir(root + "/to/sub")?)}\n")
    fs.Write.remove_all(root)?
    return 0
}
