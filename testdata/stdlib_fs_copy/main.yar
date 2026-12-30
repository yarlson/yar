package main

import "std/fs"

fn main() !i32 {
    root := fs.temp_dir("yar-fs-copy-")?
    fs.mkdir_all(root + "/from/sub/deep")?
    fs.write_file(root + "/from/note", "hello\n")?
    fs.write_file(root + "/from/sub/run", "#!/bin/sh\n")?
    fs.set_mode(root + "/from/sub/run", 448)?
    fs.symlink("../note", root + "/from/sub/link")?
    fs.set_mode(root + "/from/sub", 320)?

    fs.copy(root + "/from", root + "/to")?
    print(fs.read_file(root + "/to/note")?)
    print("mode of a file: ${fs.mode(root + "/to/sub/run")?}\n")
    print("mode of a directory: ${fs.mode(root + "/to/sub")?}\n")
    print("the link stays relative: ${fs.read_link(root + "/to/sub/link")?}\n")
    print("the empty directory: ${len(fs.read_dir(root + "/to/sub/deep")?)}\n")

    fs.copy(root + "/from/note", root + "/to/note") or |err| {
        print("copy over a file: ${err}\n")
    }
    fs.copy(root + "/absent", root + "/x") or |err| {
        print("copy of nothing: ${err}\n")
    }
    fs.symlink("from/sub", root + "/inside")?
    fs.copy(root + "/from", root + "/inside/new/copy") or |err| {
        print("copy into itself: ${err}\n")
    }
    fs.copy(root + "/from/sub", root + "/from2")?
    print("copy next to it: ${len(fs.read_dir(root + "/from2")?)}\n")
    fs.set_mode(root + "/from2", 448)?
    fs.set_mode(root + "/to/note", -1) or |err| {
        print("wrong mode: ${err}\n")
    }

    fs.set_mode(root + "/from/sub", 448)?
    fs.set_mode(root + "/to/sub", 448)?
    fs.remove_dir(root + "/to/sub/deep")?
    fs.remove_dir(root + "/to/sub") or |err| {
        print("remove_dir keeps a directory with entries\n")
    }
    print("and it is still there: ${len(fs.read_dir(root + "/to/sub")?)}\n")
    fs.remove_all(root)?
    return 0
}
