//! What only WebAssembly needs: the WASI entry point, the process exit, and
//! answers for host features that WASI does not have.

use std::ffi::{CString, c_char};
use std::io::Write;
use std::os::wasi::ffi::OsStringExt;

use crate::host::{HOST_IO, empty_process_result, write_process_result};
use crate::{YarCommand, YarProcessResult};

#[link(wasm_import_module = "wasi_snapshot_preview1")]
unsafe extern "C" {
    fn proc_exit(status: i32) -> !;
}

unsafe extern "C" {
    fn __wasm_call_ctors();
    /// The `main` of the generated program.
    fn __main_argc_argv(argc: i32, argv: *mut *mut c_char) -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn _start() {
    // SAFETY: the host calls this once, before any other code of the module.
    unsafe {
        __wasm_call_ctors();
        let mut args: Vec<*mut c_char> = std::env::args_os()
            .filter_map(|arg| CString::new(arg.into_vec()).ok())
            .map(CString::into_raw)
            .collect();
        let status = __main_argc_argv(args.len() as i32, args.as_mut_ptr());
        // The exit of the host call does not flush the buffered output.
        let _ = std::io::stdout().flush();
        proc_exit(status)
    }
}

pub(crate) unsafe fn yar_runtime_exit_immediately(status: i32) -> ! {
    // SAFETY: the call does not return.
    unsafe { proc_exit(status) }
}

pub(crate) fn process_run(
    _command: *const YarCommand,
    _timeout_milliseconds: i64,
    _max_stdout_bytes: i64,
    _max_stderr_bytes: i64,
    _cancel: *mut u8,
    out: *mut YarProcessResult,
) -> i32 {
    write_process_result(out, empty_process_result());
    HOST_IO
}

pub(crate) fn process_run_inherit(
    _command: *const YarCommand,
    _timeout_milliseconds: i64,
    _cancel: *mut u8,
    out: *mut i32,
) -> i32 {
    if !out.is_null() {
        // SAFETY: out is an out-pointer from generated code.
        unsafe { out.write(0) };
    }
    HOST_IO
}

pub(crate) fn process_exec(_command: *const YarCommand) -> i32 {
    HOST_IO
}
