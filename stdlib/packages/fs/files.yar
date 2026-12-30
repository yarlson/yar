package fs

import "std/strings"

// Files is the file system as a service. Functions that declare
// `needs { fs.Files }` run on disk() in programs and on memory() in tests.
pub interface Files {
    read_file(path str) !str
    write_file(path str, data str) !void
    remove_all(path str) !void
}

struct Disk {}

pub fn disk() Files {
    return Disk{}
}

fn (d Disk) read_file(path str) !str {
    return read_file(path)
}

fn (d Disk) write_file(path str, data str) !void {
    return write_file(path, data)
}

fn (d Disk) remove_all(path str) !void {
    return remove_all(path)
}

struct Memory {
    entries map[str]str
}

// Returns an empty in-memory file system. Paths are plain keys: there are no
// directories to create, and paths are not normalized.
pub fn memory() Files {
    return &Memory{entries: map[str]str{}}
}

fn (m *Memory) read_file(path str) !str {
    content := (*m).entries[path] or |err| {
        return error.NotFound
    }
    return content
}

fn (m *Memory) write_file(path str, data str) !void {
    entries := (*m).entries
    entries[path] = data
    return
}

fn (m *Memory) remove_all(path str) !void {
    entries := (*m).entries
    paths := keys(entries)
    i := 0
    for i < len(paths) {
        if paths[i] == path || strings.has_prefix(paths[i], path + "/") {
            delete(entries, paths[i])
        }
        i += 1
    }
    return
}
