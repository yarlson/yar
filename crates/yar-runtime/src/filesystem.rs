use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{YarDirEntry, YarSlice, YarStr, handle_registry};

const FS_OK: i32 = 0;
const FS_NOT_FOUND: i32 = 1;
const FS_PERMISSION_DENIED: i32 = 2;
const FS_ALREADY_EXISTS: i32 = 3;
const FS_INVALID_PATH: i32 = 4;
const FS_IO: i32 = 5;
const FS_INVALID_ARGUMENT: i32 = 6;
const FS_CLOSED: i32 = 7;
const FS_CROSS_DEVICE: i32 = 8;

const KIND_FILE: i32 = 0;
const KIND_DIRECTORY: i32 = 1;
const KIND_OTHER: i32 = 2;
const KIND_SYMLINK: i32 = 3;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn read_file(path: YarStr, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };

    match fs::read(path) {
        Ok(bytes) => {
            write_out_str(out, string_from_bytes(&bytes));
            FS_OK
        }
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn write_file(path: YarStr, data: YarStr) -> i32 {
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    let Some(data) = checked_str(data) else {
        return FS_INVALID_ARGUMENT;
    };

    match fs::write(path, data) {
        Ok(()) => FS_OK,
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn read_dir(path: YarStr, out: *mut YarSlice) -> i32 {
    write_out_slice(out, empty_slice());
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };

    let listed = match list_dir(path) {
        Ok(listed) => listed,
        Err(err) => return status_from_io(err),
    };

    if listed.is_empty() {
        return FS_OK;
    }

    let len = i32::try_from(listed.len())
        .unwrap_or_else(|_| super::runtime_fail(b"runtime failure: invalid directory size\n"));
    let total = listed
        .len()
        .checked_mul(size_of::<YarDirEntry>())
        .and_then(|size| i64::try_from(size).ok())
        .unwrap_or_else(|| super::runtime_fail(b"runtime failure: invalid directory size\n"));
    let ptr = super::memory::alloc(total as usize).cast::<YarDirEntry>();
    for (idx, (name, is_dir)) in listed.iter().enumerate() {
        let name = string_from_bytes(name);
        // SAFETY: ptr points to listed.len() YarDirEntry slots allocated above
        // and stays rooted by this frame while names are allocated.
        unsafe {
            ptr::write(
                ptr.add(idx),
                YarDirEntry {
                    name,
                    is_dir: u8::from(*is_dir),
                },
            );
        }
    }
    write_out_slice(
        out,
        YarSlice {
            ptr: ptr.cast::<u8>(),
            len,
            cap: len,
        },
    );
    FS_OK
}

pub(crate) fn stat(path: YarStr, kind_out: *mut i32) -> i32 {
    classify(path, kind_out, |path| fs::metadata(path))
}

pub(crate) fn lstat(path: YarStr, kind_out: *mut i32) -> i32 {
    classify(path, kind_out, |path| fs::symlink_metadata(path))
}

fn classify(
    path: YarStr,
    kind_out: *mut i32,
    metadata: impl Fn(&Path) -> io::Result<fs::Metadata>,
) -> i32 {
    write_out_i32(kind_out, KIND_OTHER);
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };

    match metadata(&path) {
        Ok(metadata) => {
            let kind = if metadata.is_symlink() {
                KIND_SYMLINK
            } else if metadata.is_file() {
                KIND_FILE
            } else if metadata.is_dir() {
                KIND_DIRECTORY
            } else {
                KIND_OTHER
            };
            write_out_i32(kind_out, kind);
            FS_OK
        }
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn symlink(target: YarStr, path: YarStr) -> i32 {
    let (Ok(target), Ok(path)) = (path_from_yar(target), path_from_yar(path)) else {
        return FS_INVALID_PATH;
    };
    create_symlink(&target, &path).map_or_else(status_from_io, |()| FS_OK)
}

#[cfg(unix)]
fn create_symlink(target: &Path, path: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

/// Windows has two kinds of links, and follows only `\` in a relative target.
#[cfg(windows)]
fn create_symlink(target: &Path, path: &Path) -> io::Result<()> {
    let target: PathBuf = target.components().collect();
    let leads_to_directory = path
        .parent()
        .is_some_and(|parent| parent.join(&target).is_dir());
    if leads_to_directory {
        std::os::windows::fs::symlink_dir(target, path)
    } else {
        std::os::windows::fs::symlink_file(target, path)
    }
}

#[cfg(not(any(unix, windows)))]
fn create_symlink(_target: &Path, _path: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(crate) fn read_link(path: YarStr, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.is_symlink() => return FS_INVALID_ARGUMENT,
        Ok(_) => {}
        Err(err) => return status_from_io(err),
    }
    write_path(fs::read_link(path), out)
}

pub(crate) fn real_path(path: YarStr, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    write_path(fs::canonicalize(path).map(without_verbatim_prefix), out)
}

fn write_path(path: io::Result<PathBuf>, out: *mut YarStr) -> i32 {
    match path {
        Ok(path) => {
            write_out_str(out, string_from_path(path));
            FS_OK
        }
        Err(err) => status_from_io(err),
    }
}

#[cfg(not(windows))]
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}

/// Windows returns `\\?\C:\dir`, which does not compare with `C:\dir`.
#[cfg(windows)]
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

pub(crate) fn file_id(path: YarStr, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    match identity(&path) {
        Ok(id) => {
            write_out_str(out, string_from_bytes(id.as_bytes()));
            FS_OK
        }
        Err(err) => status_from_io(err),
    }
}

#[cfg(unix)]
fn identity(path: &Path) -> io::Result<String> {
    use std::os::unix::fs::MetadataExt;

    let metadata = fs::metadata(path)?;
    Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
}

/// Stable Rust has no file number here, so two hard links look like two files.
#[cfg(not(unix))]
fn identity(path: &Path) -> io::Result<String> {
    Ok(fs::canonicalize(path)?.to_string_lossy().to_lowercase())
}

pub(crate) fn mkdir_all(path: YarStr) -> i32 {
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    if path.as_os_str().is_empty() {
        return FS_INVALID_PATH;
    }

    match fs::create_dir_all(path) {
        Ok(()) => FS_OK,
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn remove_all(path: YarStr) -> i32 {
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };

    match remove_path(path) {
        Ok(()) => FS_OK,
        Err(err) if err.kind() == io::ErrorKind::NotFound => FS_OK,
        Err(err) => status_from_io(err),
    }
}

fn remove_path(path: PathBuf) -> io::Result<()> {
    let metadata = fs::symlink_metadata(&path)?;
    if metadata.is_dir() {
        fs::remove_dir_all(path)
    } else if cfg!(windows) && metadata.is_symlink() && path.is_dir() {
        // Windows removes a link to a directory as a directory.
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

pub(crate) fn temp_dir(prefix: YarStr, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let Some(prefix) = checked_str(prefix) else {
        return FS_INVALID_PATH;
    };
    if prefix
        .iter()
        .any(|byte| matches!(*byte, b'\0' | b'/' | b'\\'))
    {
        return FS_INVALID_PATH;
    }

    // Both standard functions panic on WASI.
    let (base, pid) = if cfg!(target_family = "wasm") {
        let base = std::env::var_os("TMPDIR").map_or_else(|| "/tmp".into(), PathBuf::from);
        (base, 0)
    } else {
        (std::env::temp_dir(), std::process::id())
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);

    for _ in 0..100 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = os_string_from_bytes(prefix.to_vec());
        name.push(format!("{pid}-{nanos}-{counter}"));
        let path = base.join(name);
        match fs::create_dir(&path) {
            Ok(()) => {
                write_out_str(out, string_from_path(path));
                return FS_OK;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return status_from_io(err),
        }
    }

    FS_ALREADY_EXISTS
}

pub(crate) fn open_read(path: YarStr, out: *mut i64) -> i32 {
    open(path, out, OpenMode::Read)
}

pub(crate) fn open_write(path: YarStr, out: *mut i64) -> i32 {
    open(path, out, OpenMode::Write)
}

pub(crate) fn read_handle(raw_handle: i64, max_bytes: i32, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let Some(handle) = handle_registry::file(raw_handle) else {
        return FS_CLOSED;
    };
    if max_bytes <= 0 {
        return FS_INVALID_ARGUMENT;
    }
    let mut buffer = vec![0; max_bytes as usize];
    let read = {
        let mut state = handle.lock().unwrap_or_else(|err| err.into_inner());
        state.as_mut().map(|file| file.read(&mut buffer))
    };
    match read {
        None => FS_CLOSED,
        Some(Ok(bytes_read)) => {
            write_out_str(out, string_from_bytes(&buffer[..bytes_read]));
            FS_OK
        }
        Some(Err(err)) => status_from_io(err),
    }
}

pub(crate) fn write_handle(raw_handle: i64, data: YarStr, out: *mut i32) -> i32 {
    write_out_i32(out, 0);
    let Some(handle) = handle_registry::file(raw_handle) else {
        return FS_CLOSED;
    };
    let Some(data) = checked_str(data) else {
        return FS_INVALID_ARGUMENT;
    };
    if data.len() > i32::MAX as usize {
        return FS_INVALID_ARGUMENT;
    }

    let written = {
        let mut state = handle.lock().unwrap_or_else(|err| err.into_inner());
        state.as_mut().map(|file| file.write(data))
    };
    let Some(written) = written else {
        return FS_CLOSED;
    };

    match written {
        Ok(bytes_written) => {
            write_out_i32(out, bytes_written as i32);
            if bytes_written == data.len() {
                FS_OK
            } else {
                FS_IO
            }
        }
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn close_handle(raw_handle: i64) -> i32 {
    let Some(handle) = handle_registry::remove_file(raw_handle) else {
        return FS_CLOSED;
    };
    let file = handle.lock().unwrap_or_else(|err| err.into_inner()).take();
    if file.is_none() {
        return FS_CLOSED;
    }
    FS_OK
}

/// Opens a file for the positioned operations below and creates it if needed.
pub(crate) fn open_shared(path: YarStr, out: *mut i64) -> i32 {
    open(path, out, OpenMode::Shared)
}

fn with_file<T>(
    raw_handle: i64,
    operation: impl FnOnce(&mut File) -> io::Result<T>,
) -> Result<T, i32> {
    let handle = handle_registry::file(raw_handle).ok_or(FS_CLOSED)?;
    let mut state = handle.lock().unwrap_or_else(|err| err.into_inner());
    let file = state.as_mut().ok_or(FS_CLOSED)?;
    operation(file).map_err(status_from_io)
}

fn status_of(result: Result<(), i32>) -> i32 {
    result.err().unwrap_or(FS_OK)
}

/// Returns fewer than `max_bytes` only at the end of the file.
pub(crate) fn read_at(raw_handle: i64, offset: i64, max_bytes: i32, out: *mut YarStr) -> i32 {
    write_out_str(out, empty_str());
    let (Ok(offset), Ok(max_bytes)) = (u64::try_from(offset), u64::try_from(max_bytes)) else {
        return FS_INVALID_ARGUMENT;
    };
    status_of(
        with_file(raw_handle, |file| {
            file.seek(SeekFrom::Start(offset))?;
            let mut bytes = Vec::new();
            file.take(max_bytes).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .map(|bytes| write_out_str(out, string_from_bytes(&bytes))),
    )
}

pub(crate) fn append(raw_handle: i64, data: &[u8]) -> i32 {
    status_of(with_file(raw_handle, |file| {
        file.seek(SeekFrom::End(0))?;
        file.write_all(data)
    }))
}

pub(crate) fn truncate(raw_handle: i64, size: i64) -> i32 {
    let Ok(size) = u64::try_from(size) else {
        return FS_INVALID_ARGUMENT;
    };
    status_of(with_file(raw_handle, |file| file.set_len(size)))
}

/// Returns when the data is on the disk.
pub(crate) fn sync(raw_handle: i64) -> i32 {
    status_of(with_file(raw_handle, |file| file.sync_all()))
}

/// Writes 1 if this handle now has the lock, and 0 if another one has it.
pub(crate) fn try_lock(raw_handle: i64, out: *mut i32) -> i32 {
    status_of(
        with_file(raw_handle, |file| match file.try_lock() {
            Ok(()) => Ok(1),
            Err(TryLockError::WouldBlock) => Ok(0),
            Err(TryLockError::Error(err)) => Err(err),
        })
        .map(|locked| write_out_i32(out, locked)),
    )
}

pub(crate) fn unlock(raw_handle: i64) -> i32 {
    status_of(with_file(raw_handle, |file| file.unlock()))
}

pub(crate) fn rename(from: YarStr, to: YarStr) -> i32 {
    let (Ok(from), Ok(to)) = (path_from_yar(from), path_from_yar(to)) else {
        return FS_INVALID_PATH;
    };
    fs::rename(from, to).map_or_else(status_from_io, |()| FS_OK)
}

/// Copies the content and the permissions of one file, or copies one link.
pub(crate) fn copy_file(from: YarStr, to: YarStr) -> i32 {
    let (Ok(from), Ok(to)) = (path_from_yar(from), path_from_yar(to)) else {
        return FS_INVALID_PATH;
    };
    let copied = fs::symlink_metadata(&from).and_then(|metadata| {
        if metadata.is_symlink() {
            copy_link(&from, &to)
        } else {
            fs::copy(&from, &to).map(|_| ())
        }
    });
    copied.map_or_else(status_from_io, |()| FS_OK)
}

#[cfg(not(windows))]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    create_symlink(&fs::read_link(from)?, to)
}

/// The target may not exist yet, so only the old link tells its kind.
#[cfg(windows)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};

    let target = fs::read_link(from)?;
    if fs::symlink_metadata(from)?.file_type().is_symlink_dir() {
        symlink_dir(target, to)
    } else {
        symlink_file(target, to)
    }
}

pub(crate) fn remove_dir(path: YarStr) -> i32 {
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    fs::remove_dir(path).map_or_else(status_from_io, |()| FS_OK)
}

pub(crate) fn mode(path: YarStr, out: *mut i32) -> i32 {
    write_out_i32(out, 0);
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    match fs::metadata(path).and_then(|metadata| permission_bits(&metadata.permissions())) {
        Ok(mode) => {
            write_out_i32(out, mode);
            FS_OK
        }
        Err(err) => status_from_io(err),
    }
}

pub(crate) fn set_mode(path: YarStr, mode: i32) -> i32 {
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };
    let Some(mode) = u32::try_from(mode).ok().filter(|mode| *mode <= 0o7777) else {
        return FS_INVALID_ARGUMENT;
    };
    change_mode(&path, mode).map_or_else(status_from_io, |()| FS_OK)
}

#[cfg(unix)]
fn permission_bits(permissions: &fs::Permissions) -> io::Result<i32> {
    use std::os::unix::fs::PermissionsExt;

    Ok((permissions.mode() & 0o7777) as i32)
}

#[cfg(unix)]
fn change_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Windows has only one flag, which makes a file read-only.
#[cfg(windows)]
fn permission_bits(permissions: &fs::Permissions) -> io::Result<i32> {
    Ok(if permissions.readonly() { 0o444 } else { 0o666 })
}

#[cfg(windows)]
fn change_mode(path: &Path, mode: u32) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(mode & 0o200 == 0);
    fs::set_permissions(path, permissions)
}

#[cfg(not(any(unix, windows)))]
fn permission_bits(_permissions: &fs::Permissions) -> io::Result<i32> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(unix, windows)))]
fn change_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

enum OpenMode {
    Read,
    Write,
    Shared,
}

fn open(path: YarStr, out: *mut i64, mode: OpenMode) -> i32 {
    write_out_i64(out, 0);
    let Ok(path) = path_from_yar(path) else {
        return FS_INVALID_PATH;
    };

    let file = match mode {
        OpenMode::Read => File::open(path),
        OpenMode::Write => OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path),
        OpenMode::Shared => OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path),
    };

    match file {
        Ok(file) => {
            write_out_i64(out, handle_registry::register_file(file));
            FS_OK
        }
        Err(err) => status_from_io(err),
    }
}

fn list_dir(path: PathBuf) -> io::Result<Vec<(Vec<u8>, bool)>> {
    let mut listed = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        listed.push((
            os_string_bytes(entry.file_name()),
            entry.file_type()?.is_dir(),
        ));
    }
    Ok(listed)
}

fn path_from_yar(value: YarStr) -> Result<PathBuf, ()> {
    let Some(bytes) = checked_str(value) else {
        return Err(());
    };
    Ok(PathBuf::from(os_string_from_bytes(bytes.to_vec())))
}

fn checked_str(value: YarStr) -> Option<&'static [u8]> {
    if value.len < 0 || (value.ptr.is_null() && value.len != 0) {
        return None;
    }
    let bytes = unsafe { string_bytes(value) };
    if bytes.contains(&0) {
        return None;
    }
    Some(bytes)
}

unsafe fn string_bytes<'a>(value: YarStr) -> &'a [u8] {
    if value.len == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(value.ptr.cast_const(), value.len as usize) }
}

fn string_from_bytes(value: &[u8]) -> YarStr {
    if value.is_empty() {
        return empty_str();
    }

    let ptr = super::memory::alloc(value.len());
    // SAFETY: ptr points to value.len() writable bytes allocated above.
    unsafe {
        ptr::copy_nonoverlapping(value.as_ptr(), ptr, value.len());
    }
    YarStr {
        ptr,
        len: value.len() as i64,
    }
}

fn string_from_path(path: PathBuf) -> YarStr {
    string_from_bytes(&os_string_bytes(path.into_os_string()))
}

fn empty_str() -> YarStr {
    YarStr {
        ptr: ptr::null_mut(),
        len: 0,
    }
}

fn empty_slice() -> YarSlice {
    YarSlice {
        ptr: ptr::null_mut(),
        len: 0,
        cap: 0,
    }
}

fn write_out_str(out: *mut YarStr, value: YarStr) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn write_out_slice(out: *mut YarSlice, value: YarSlice) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn write_out_i32(out: *mut i32, value: i32) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn write_out_i64(out: *mut i64, value: i64) {
    if out.is_null() {
        return;
    }
    // SAFETY: out is an optional out-pointer from generated code.
    unsafe {
        ptr::write(out, value);
    }
}

fn status_from_io(err: io::Error) -> i32 {
    match err.kind() {
        io::ErrorKind::NotFound => FS_NOT_FOUND,
        io::ErrorKind::PermissionDenied => FS_PERMISSION_DENIED,
        io::ErrorKind::AlreadyExists => FS_ALREADY_EXISTS,
        io::ErrorKind::CrossesDevices => FS_CROSS_DEVICE,
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => FS_INVALID_PATH,
        _ => FS_IO,
    }
}

#[cfg(unix)]
fn os_string_from_bytes(value: Vec<u8>) -> OsString {
    use std::os::unix::ffi::OsStringExt;

    OsString::from_vec(value)
}

#[cfg(not(unix))]
fn os_string_from_bytes(value: Vec<u8>) -> OsString {
    OsString::from(String::from_utf8_lossy(&value).into_owned())
}

#[cfg(unix)]
fn os_string_bytes(value: OsString) -> Vec<u8> {
    use std::os::unix::ffi::OsStringExt;

    value.into_vec()
}

#[cfg(not(unix))]
fn os_string_bytes(value: OsString) -> Vec<u8> {
    value.to_string_lossy().into_owned().into_bytes()
}
