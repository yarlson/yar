package fs

import "std/path"

// copy_file copies a file or a link.
fn copy_file(from str, to str) !void {
    panic("fs.copy_file intrinsic")
}

// remove_dir removes an empty directory.
pub fn remove_dir(path str) !void {
    panic("fs.remove_dir intrinsic")
}

// mode returns the Unix permissions, such as 420 for rw-r--r--.
pub fn mode(path str) !i32 {
    panic("fs.mode intrinsic")
}

pub fn set_mode(path str, mode i32) !void {
    panic("fs.set_mode intrinsic")
}

// copy copies a file, a link, or a directory with everything in it, and keeps the
// permissions. It cannot copy a directory into itself. After an error, a part of the copy can remain.
pub fn copy(from str, to str) !void {
    kind := lstat(from)?
    if is_there(to)? {
        return error.AlreadyExists
    }
    if kind == EntryKind.Directory && is_inside(to, from)? {
        return error.InvalidArgument
    }
    return copy_entry(from, to, kind)
}

fn is_there(path str) !bool {
    lstat(path) or |err| {
        if err == error.NotFound {
            return false
        }
        return err
    }
    return true
}

// is_inside also works for a name that does not exist yet, and through links.
fn is_inside(name str, directory str) !bool {
    wanted := file_id(directory)?
    place := path.dir(name)
    for !is_there(place)? {
        place = path.dir(place)
    }
    place = real_path(place)?
    for file_id(place)? != wanted {
        above := path.dir(place)
        if above == place {
            return false
        }
        place = above
    }
    return true
}

fn copy_entry(from str, to str, kind EntryKind) !void {
    match kind {
    case EntryKind.File {
        return copy_file(from, to)
    }
    case EntryKind.Symlink {
        return copy_file(from, to)
    }
    case EntryKind.Other {
        return error.InvalidArgument
    }
    case EntryKind.Directory {
        permissions := mode(from)?
        mkdir_all(to)?
        // Nobody else can read the copy before it has its own permissions.
        set_mode(to, 448)?
        entries := read_dir(from)?
        for i := 0; i < len(entries); i += 1 {
            source := from + "/" + entries[i].name
            copy_entry(source, to + "/" + entries[i].name, lstat(source)?)?
        }
        return set_mode(to, permissions)
    }
    }
}
