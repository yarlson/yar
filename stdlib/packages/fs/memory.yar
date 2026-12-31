package fs

import "std/path"
import "std/strings"

// Node is a file, a directory, or a link. An open file keeps its Node when another
// file takes its name.
struct Node {
    kind EntryKind
    // The content of a file, or the target of a link.
    data str
    mode i32
    // The shared file that has the lock, or 0.
    lock i64
}

struct Tree {
    // The place in nodes for each absolute path.
    names map[str]i32
    nodes []Node
    opened i64
}

struct OpenFile {
    file i32
    at i32
    writes bool
    closed bool
    tree chan[Tree]
}

// Memory is a file system without a disk, for tests. It is both a Read and a Write,
// and tasks can share it.
pub struct Memory {
    tree chan[Tree]
}

// memory returns an empty file system. Relative paths start at "/". Creating a file
// also creates the directories above it.
pub fn memory() Memory {
    tree := Tree{names: map[str]i32{}, nodes: []Node{}}
    add_node(&tree, "/", EntryKind.Directory, "", 493)
    out := Memory{tree: chan_new[Tree](1)}
    chan_send(out.tree, tree) or |err| {
        panic("a new channel is full")
    }
    return out
}

fn place(tree *Tree, name str) i32 {
    return tree.names[name] or |err| {
        return -1
    }
}

// resolve follows the links of a path. The result can name nothing.
fn resolve(tree *Tree, name str, follow_last bool) !str {
    if strings.contains(name, chr(0)) {
        return error.InvalidPath
    }
    if name == "" {
        return error.NotFound
    }
    rest := name
    done := "/"
    links := 0
    for rest != "" {
        part := rest
        slash := strings.index(rest, "/")
        rest = ""
        if slash >= 0 {
            rest = part[slash + 1:]
            part = part[:slash]
        }
        if part == "" || part == "." {
            continue
        }
        if part == ".." {
            if place(tree, done) < 0 {
                return error.NotFound
            }
            done = path.dir(done)
            continue
        }
        next := path.join([]str{done, part})
        at := place(tree, next)
        if at < 0 {
            done = next
            continue
        }
        kind := tree.nodes[at].kind
        if kind == EntryKind.File && slash >= 0 {
            return error.IO
        }
        if kind != EntryKind.Symlink || (slash < 0 && !follow_last) {
            done = next
            continue
        }
        links += 1
        if links > 40 {
            return error.IO
        }
        target := tree.nodes[at].data
        if strings.has_prefix(target, "/") {
            done = "/"
        }
        if slash >= 0 {
            target += "/" + rest
        }
        rest = target
    }
    return done
}

fn find(tree *Tree, name str, follow_last bool) !i32 {
    at := place(tree, resolve(tree, name, follow_last)?)
    if at < 0 {
        return error.NotFound
    }
    return at
}

fn find_file(tree *Tree, name str) !i32 {
    at := find(tree, name, true)?
    if tree.nodes[at].kind != EntryKind.File {
        return error.IO
    }
    return at
}

fn add_node(tree *Tree, name str, kind EntryKind, data str, mode i32) i32 {
    tree.nodes = append(tree.nodes, Node{kind: kind, data: data, mode: mode, lock: 0})
    tree.names[name] = len(tree.nodes) - 1
    return len(tree.nodes) - 1
}

// add_dirs creates the directories of a path that has no links.
fn add_dirs(tree *Tree, name str) !void {
    at := place(tree, name)
    if at >= 0 {
        if tree.nodes[at].kind != EntryKind.Directory {
            return error.AlreadyExists
        }
        return
    }
    add_dirs(tree, path.dir(name))?
    add_node(tree, name, EntryKind.Directory, "", 493)
}

// file_to_write returns the file at a path, which it creates if it is missing.
fn file_to_write(tree *Tree, name str) !i32 {
    full := resolve(tree, name, true)?
    at := place(tree, full)
    if at >= 0 {
        if tree.nodes[at].kind != EntryKind.File {
            return error.IO
        }
        return at
    }
    add_dirs(tree, path.dir(full))?
    return add_node(tree, full, EntryKind.File, "", 420)
}

fn is_below(name str, directory str) bool {
    return directory == "/" || strings.has_prefix(name, directory + "/")
}

fn children(tree *Tree, directory str) []DirEntry {
    out := []DirEntry{}
    names := keys(tree.names)
    for i := 0; i < len(names); i += 1 {
        if names[i] != "/" && path.dir(names[i]) == directory {
            kind := tree.nodes[place(tree, names[i])].kind
            out = append(out, DirEntry{name: path.base(names[i]), is_dir: kind == EntryKind.Directory})
        }
    }
    return out
}

fn remove_names(tree *Tree, name str) void {
    names := keys(tree.names)
    for i := 0; i < len(names); i += 1 {
        if names[i] != "/" && (names[i] == name || is_below(names[i], name)) {
            delete(tree.names, names[i])
        }
    }
}

fn move_names(tree *Tree, from str, to str) !void {
    at := place(tree, from)
    if at < 0 {
        return error.NotFound
    }
    if from == to {
        return
    }
    if is_below(to, from) {
        return error.InvalidPath
    }
    is_dir := tree.nodes[at].kind == EntryKind.Directory
    old := place(tree, to)
    if old >= 0 {
        if (tree.nodes[old].kind == EntryKind.Directory) != is_dir || (is_dir && len(children(tree, to)) > 0) {
            return error.IO
        }
    }
    add_dirs(tree, path.dir(to))?
    names := keys(tree.names)
    for i := 0; i < len(names); i += 1 {
        if names[i] == from || is_below(names[i], from) {
            moved := place(tree, names[i])
            delete(tree.names, names[i])
            tree.names[to + names[i][len(from):]] = moved
        }
    }
}

fn add_link(tree *Tree, target str, name str) !void {
    full := resolve(tree, name, false)?
    if place(tree, full) >= 0 {
        return error.AlreadyExists
    }
    add_dirs(tree, path.dir(full))?
    add_node(tree, full, EntryKind.Symlink, target, 511)
}

fn copy_node(tree *Tree, from str, to str) !void {
    source := clone(tree.nodes[find(tree, from, false)?])
    if source.kind == EntryKind.Directory {
        return error.InvalidPath
    }
    if source.kind == EntryKind.Symlink {
        return add_link(tree, source.data, to)
    }
    at := file_to_write(tree, to)?
    tree.nodes[at].data = source.data
    tree.nodes[at].mode = source.mode
}

fn remove_empty(tree *Tree, name str) !void {
    full := resolve(tree, name, false)?
    at := find(tree, full, false)?
    if tree.nodes[at].kind != EntryKind.Directory || len(children(tree, full)) > 0 {
        return error.IO
    }
    remove_names(tree, full)
}

// look returns a copy of what is at a path.
fn (m Memory) look(name str, follow_last bool) !Node {
    tree := chan_recv(m.tree)?
    at := find(&tree, name, follow_last) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    node := clone(tree.nodes[at])
    chan_send(m.tree, tree)?
    return node
}

pub fn (m Memory) read_file(path str) !str {
    node := m.look(path, true)?
    if node.kind != EntryKind.File {
        return error.IO
    }
    return node.data
}

pub fn (m Memory) read_dir(path str) ![]DirEntry {
    if m.stat(path)? != EntryKind.Directory {
        return error.IO
    }
    tree := chan_recv(m.tree)?
    full := resolve(&tree, path, true) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    out := children(&tree, full)
    chan_send(m.tree, tree)?
    return out
}

pub fn (m Memory) stat(path str) !EntryKind {
    return m.look(path, true)?.kind
}

pub fn (m Memory) lstat(path str) !EntryKind {
    return m.look(path, false)?.kind
}

pub fn (m Memory) read_link(path str) !str {
    node := m.look(path, false)?
    if node.kind != EntryKind.Symlink {
        return error.InvalidArgument
    }
    return node.data
}

pub fn (m Memory) real_path(path str) !str {
    m.look(path, true)?
    tree := chan_recv(m.tree)?
    full := resolve(&tree, path, true) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
    return full
}

pub fn (m Memory) file_id(path str) !str {
    tree := chan_recv(m.tree)?
    at := find(&tree, path, true) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
    return "memory:${at}"
}

pub fn (m Memory) mode(path str) !i32 {
    return m.look(path, true)?.mode
}

pub fn (m Memory) open_read(path str) !File {
    tree := chan_recv(m.tree)?
    at := find_file(&tree, path) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
    return m.opened(at, false)
}

fn (m Memory) opened(file i32, writes bool) !File {
    open := chan_new[OpenFile](1)
    chan_send(open, OpenFile{file: file, at: 0, writes: writes, closed: false, tree: m.tree})?
    return File{handle: in_memory(), open: open}
}

pub fn (m Memory) write_file(path str, data str) !void {
    tree := chan_recv(m.tree)?
    at := file_to_write(&tree, path) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    tree.nodes[at].data = data
    chan_send(m.tree, tree)?
}

fn make_dirs(tree *Tree, name str) !void {
    if name == "" {
        return error.InvalidPath
    }
    full := resolve(tree, name, true)?
    if full != resolve(tree, name, false)? && place(tree, full) < 0 {
        return error.AlreadyExists
    }
    return add_dirs(tree, full)
}

pub fn (m Memory) mkdir_all(path str) !void {
    tree := chan_recv(m.tree)?
    make_dirs(&tree, path) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
}

pub fn (m Memory) remove_all(path str) !void {
    tree := chan_recv(m.tree)?
    full := resolve(&tree, path, false) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    remove_names(&tree, full)
    chan_send(m.tree, tree)?
}

pub fn (m Memory) remove_dir(path str) !void {
    tree := chan_recv(m.tree)?
    remove_empty(&tree, path) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
}

fn rename_node(tree *Tree, from str, to str) !void {
    old := resolve(tree, from, false)?
    move_names(tree, old, resolve(tree, to, false)?)?
}

pub fn (m Memory) rename(from str, to str) !void {
    tree := chan_recv(m.tree)?
    rename_node(&tree, from, to) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
}

pub fn (m Memory) copy_file(from str, to str) !void {
    tree := chan_recv(m.tree)?
    copy_node(&tree, from, to) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
}

pub fn (m Memory) symlink(target str, path str) !void {
    tree := chan_recv(m.tree)?
    add_link(&tree, target, path) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
}

pub fn (m Memory) set_mode(path str, mode i32) !void {
    if mode < 0 || mode > 4095 {
        return error.InvalidArgument
    }
    tree := chan_recv(m.tree)?
    at := find(&tree, path, true) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    tree.nodes[at].mode = mode
    chan_send(m.tree, tree)?
}

pub fn (m Memory) temp_dir(prefix str) !str {
    tree := chan_recv(m.tree)?
    name := ""
    for name == "" || place(&tree, name) >= 0 {
        tree.opened += 1
        name = "/tmp/${prefix}${tree.opened}"
    }
    add_dirs(&tree, name) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    chan_send(m.tree, tree)?
    return name
}

pub fn (m Memory) open_write(path str) !File {
    tree := chan_recv(m.tree)?
    at := file_to_write(&tree, path) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    tree.nodes[at].data = ""
    chan_send(m.tree, tree)?
    return m.opened(at, true)
}

pub fn (m Memory) open_shared(path str) !SharedFile {
    tree := chan_recv(m.tree)?
    at := file_to_write(&tree, path) or |err| {
        chan_send(m.tree, tree)?
        return err
    }
    tree.opened += 1
    opened := tree.opened
    chan_send(m.tree, tree)?
    return SharedFile{handle: in_memory(), tree: m.tree, file: at, opened: opened}
}

fn read_open(f File, max_bytes i32) !str {
    open := chan_recv(f.open)?
    if open.closed || open.writes || max_bytes <= 0 {
        failure := error.InvalidArgument
        if open.closed {
            failure = error.Closed
        }
        chan_send(f.open, open)?
        return failure
    }
    tree := chan_recv(open.tree)?
    data := tree.nodes[open.file].data
    start := smaller(open.at, len(data))
    chunk := data[start:start + smaller(max_bytes, len(data) - start)]
    chan_send(open.tree, tree)?
    open.at = start + len(chunk)
    chan_send(f.open, open)?
    return chunk
}

fn write_open(f File, data str) !i32 {
    open := chan_recv(f.open)?
    if open.closed || !open.writes {
        failure := error.InvalidArgument
        if open.closed {
            failure = error.Closed
        }
        chan_send(f.open, open)?
        return failure
    }
    tree := chan_recv(open.tree)?
    old := tree.nodes[open.file].data
    if open.at > len(old) {
        old += strings.repeat(chr(0), open.at - len(old))
    }
    end := open.at + len(data)
    tree.nodes[open.file].data = old[:open.at] + data + old[smaller(end, len(old)):]
    open.at = end
    chan_send(open.tree, tree)?
    chan_send(f.open, open)?
    return len(data)
}

fn close_open(f File) !void {
    open := chan_recv(f.open)?
    was_closed := open.closed
    open.closed = true
    chan_send(f.open, open)?
    if was_closed {
        return error.Closed
    }
}

fn smaller(a i32, b i32) i32 {
    if a < b {
        return a
    }
    return b
}

fn read_shared(f SharedFile, offset i64, max_bytes i32) !str {
    if offset < 0 || max_bytes < 0 {
        return error.InvalidArgument
    }
    tree := chan_recv(f.tree)?
    data := tree.nodes[f.file].data
    chunk := ""
    if offset < i32_to_i64(len(data)) {
        start := i64_to_i32(offset)
        chunk = data[start:start + smaller(max_bytes, len(data) - start)]
    }
    chan_send(f.tree, tree)?
    return chunk
}

fn append_shared(f SharedFile, data str) !void {
    tree := chan_recv(f.tree)?
    tree.nodes[f.file].data += data
    chan_send(f.tree, tree)?
}

fn truncate_shared(f SharedFile, size i64) !void {
    if size < 0 || size > 1073741824 {
        return error.InvalidArgument
    }
    tree := chan_recv(f.tree)?
    data := tree.nodes[f.file].data
    if size <= i32_to_i64(len(data)) {
        data = data[:i64_to_i32(size)]
    } else {
        data += strings.repeat(chr(0), i64_to_i32(size) - len(data))
    }
    tree.nodes[f.file].data = data
    chan_send(f.tree, tree)?
}

fn lock_shared(f SharedFile) !bool {
    tree := chan_recv(f.tree)?
    node := &tree.nodes[f.file]
    if node.lock == 0 {
        node.lock = f.opened
    }
    has_lock := node.lock == f.opened
    chan_send(f.tree, tree)?
    return has_lock
}

fn unlock_shared(f SharedFile) !void {
    tree := chan_recv(f.tree)?
    if tree.nodes[f.file].lock == f.opened {
        tree.nodes[f.file].lock = 0
    }
    chan_send(f.tree, tree)?
}
