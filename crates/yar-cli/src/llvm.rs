//! Turns LLVM IR into an object file in this process, with the LLVM library that
//! is installed on the computer. Without one, the C compiler does this work.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    ptr, slice,
    sync::{Mutex, PoisonError},
};

use crate::Target;

type Handle = *mut c_void;

#[cfg(target_os = "macos")]
const LIBRARIES: &[&CStr] = &[
    c"/opt/homebrew/opt/llvm/lib/libLLVM.dylib",
    c"/usr/local/opt/llvm/lib/libLLVM.dylib",
];
/// The dynamic loader finds these names in the library directories of the system.
#[cfg(target_os = "linux")]
const LIBRARIES: &[&CStr] = &[
    c"libLLVM.so.23.1",
    c"libLLVM.so.22.1",
    c"libLLVM.so.21.1",
    c"libLLVM.so.20.1",
    c"libLLVM.so.19.1",
    c"libLLVM.so.18.1",
    c"libLLVM-18.so.1",
];
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const LIBRARIES: &[&CStr] = &[];

const OLDEST_VERSION: c_uint = 18;

/// LLVM keeps its targets in a list without a lock. Two threads that register the
/// same target can make the list endless.
static TARGETS: Mutex<()> = Mutex::new(());

// Values from the enumerations of the LLVM C interface.
const OPTIMIZE_DEFAULT: c_int = 2;
const RELOCATION_STATIC: c_int = 1;
const RELOCATION_PIC: c_int = 2;
const CODE_MODEL_DEFAULT: c_int = 0;
const OBJECT_FILE: c_int = 1;
const RETURN_STATUS: c_int = 2;

/// What `clang --target=<triple>` selects for a target.
struct Machine {
    /// The prefix of the functions that register the target.
    backend: &'static str,
    /// macOS needs the oldest system version that the object supports.
    triple: &'static CStr,
    cpu: &'static CStr,
    relocation: c_int,
}

fn machine(target: &Target) -> Option<Machine> {
    let (backend, triple, cpu, relocation) = match target.triple.as_deref()? {
        "aarch64-apple-darwin" => (
            "AArch64",
            c"arm64-apple-macosx11.0.0",
            c"apple-m1",
            RELOCATION_PIC,
        ),
        "x86_64-apple-darwin" => (
            "X86",
            c"x86_64-apple-macosx10.12.0",
            c"penryn",
            RELOCATION_PIC,
        ),
        "x86_64-unknown-linux-gnu" => (
            "X86",
            c"x86_64-unknown-linux-gnu",
            c"x86-64",
            RELOCATION_PIC,
        ),
        "aarch64-unknown-linux-gnu" => (
            "AArch64",
            c"aarch64-unknown-linux-gnu",
            c"generic",
            RELOCATION_PIC,
        ),
        "x86_64-pc-windows-gnu" => ("X86", c"x86_64-pc-windows-gnu", c"x86-64", RELOCATION_PIC),
        "wasm32-wasip1" => (
            "WebAssembly",
            c"wasm32-unknown-wasip1",
            c"generic",
            RELOCATION_STATIC,
        ),
        _ => return None,
    };
    Some(Machine {
        backend,
        triple,
        cpu,
        relocation,
    })
}

macro_rules! functions {
    ($($field:ident = $name:literal: fn($($argument:ty),*) $(-> $result:ty)?;)*) => {
        #[derive(Clone, Copy)]
        struct Functions {
            $($field: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
        }

        impl Functions {
            /// # Safety
            ///
            /// The library must be LLVM.
            unsafe fn load(library: Handle) -> Option<Self> {
                Some(Self {
                    $($field: {
                        // SAFETY: the types are those of the LLVM C headers.
                        unsafe { std::mem::transmute::<Handle, unsafe extern "C" fn($($argument),*) $(-> $result)?>(symbol(library, $name)?) }
                    },)*
                })
            }
        }
    };
}

functions! {
    get_version = c"LLVMGetVersion": fn(*mut c_uint, *mut c_uint, *mut c_uint);
    target_from_triple = c"LLVMGetTargetFromTriple": fn(*const c_char, *mut Handle, *mut *mut c_char) -> c_int;
    create_machine = c"LLVMCreateTargetMachine": fn(Handle, *const c_char, *const c_char, *const c_char, c_int, c_int, c_int) -> Handle;
    data_layout = c"LLVMCreateTargetDataLayout": fn(Handle) -> Handle;
    data_layout_text = c"LLVMCopyStringRepOfTargetData": fn(Handle) -> *mut c_char;
    create_context = c"LLVMContextCreate": fn() -> Handle;
    copy_to_buffer = c"LLVMCreateMemoryBufferWithMemoryRangeCopy": fn(*const c_char, usize, *const c_char) -> Handle;
    parse = c"LLVMParseIRInContext": fn(Handle, Handle, *mut Handle, *mut *mut c_char) -> c_int;
    verify = c"LLVMVerifyModule": fn(Handle, c_int, *mut *mut c_char) -> c_int;
    create_options = c"LLVMCreatePassBuilderOptions": fn() -> Handle;
    set_slp = c"LLVMPassBuilderOptionsSetSLPVectorization": fn(Handle, c_int);
    run_passes = c"LLVMRunPasses": fn(Handle, *const c_char, Handle, Handle) -> Handle;
    error_text = c"LLVMGetErrorMessage": fn(Handle) -> *mut c_char;
    emit = c"LLVMTargetMachineEmitToMemoryBuffer": fn(Handle, Handle, c_int, *mut *mut c_char, *mut Handle) -> c_int;
    buffer_start = c"LLVMGetBufferStart": fn(Handle) -> *const c_char;
    buffer_size = c"LLVMGetBufferSize": fn(Handle) -> usize;
}

/// A loaded LLVM that supports one target.
pub struct Llvm {
    functions: Functions,
    machine: Machine,
    version: String,
}

impl Llvm {
    /// Returns `None` if no suitable library is installed.
    pub fn load(target: &Target) -> Option<Self> {
        let machine = machine(target)?;
        let library = LIBRARIES.iter().find_map(|path| open(path))?;
        // SAFETY: the names in LIBRARIES are those of LLVM.
        let functions = unsafe { Functions::load(library)? };
        let (mut major, mut minor, mut patch) = (0, 0, 0);
        // SAFETY: the pointers are valid for the call.
        unsafe { (functions.get_version)(&mut major, &mut minor, &mut patch) };
        if major < OLDEST_VERSION {
            return None;
        }
        let _targets = TARGETS.lock().unwrap_or_else(PoisonError::into_inner);
        for part in ["TargetInfo", "Target", "TargetMC", "AsmPrinter"] {
            let name = CString::new(format!("LLVMInitialize{}{part}", machine.backend)).ok()?;
            let register = symbol(library, &name)?;
            // SAFETY: these functions of LLVM have no parameters and no result.
            unsafe { std::mem::transmute::<Handle, unsafe extern "C" fn()>(register)() };
        }
        Some(Self {
            functions,
            machine,
            version: format!("LLVM {major}.{minor}.{patch}"),
        })
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Does the same work as `clang -O2 -c`. The process ends soon after this, so
    /// the LLVM objects are not freed.
    pub fn compile(&self, ir: &str) -> Result<Vec<u8>, String> {
        let llvm = &self.functions;
        let triple = self.machine.triple.as_ptr();
        // SAFETY: each handle comes from LLVM and goes only to functions that take
        // its type. All pointers are valid for their call. LLVM ends its texts with
        // a zero byte.
        unsafe {
            let mut message = ptr::null_mut();
            let mut target = ptr::null_mut();
            let targets = TARGETS.lock().unwrap_or_else(PoisonError::into_inner);
            if (llvm.target_from_triple)(triple, &mut target, &mut message) != 0 {
                return Err(text(message));
            }
            drop(targets);
            let machine = (llvm.create_machine)(
                target,
                triple,
                self.machine.cpu.as_ptr(),
                c"".as_ptr(),
                OPTIMIZE_DEFAULT,
                self.machine.relocation,
                CODE_MODEL_DEFAULT,
            );
            if machine.is_null() {
                return Err("LLVM cannot create the target machine".to_string());
            }
            let layout = text((llvm.data_layout_text)((llvm.data_layout)(machine)));
            let source = with_target(ir, &layout, &self.machine.triple.to_string_lossy());

            let context = (llvm.create_context)();
            let buffer =
                (llvm.copy_to_buffer)(source.as_ptr().cast(), source.len(), c"main.ll".as_ptr());
            let mut module = ptr::null_mut();
            if (llvm.parse)(context, buffer, &mut module, &mut message) != 0 {
                return Err(text(message));
            }
            if (llvm.verify)(module, RETURN_STATUS, &mut message) != 0 {
                return Err(text(message));
            }
            let options = (llvm.create_options)();
            (llvm.set_slp)(options, 1);
            let error = (llvm.run_passes)(module, c"default<O2>".as_ptr(), machine, options);
            if !error.is_null() {
                return Err(text((llvm.error_text)(error)));
            }
            let mut object = ptr::null_mut();
            if (llvm.emit)(machine, module, OBJECT_FILE, &mut message, &mut object) != 0 {
                return Err(text(message));
            }
            let start = (llvm.buffer_start)(object).cast::<u8>();
            Ok(slice::from_raw_parts(start, (llvm.buffer_size)(object)).to_vec())
        }
    }
}

/// Gives the IR the layout and triple of the machine. The parser needs the layout,
/// because it selects the alignment of each load and store.
fn with_target(ir: &str, layout: &str, triple: &str) -> String {
    let mut source = format!("target datalayout = \"{layout}\"\ntarget triple = \"{triple}\"\n");
    source.reserve(ir.len());
    for line in ir.split_inclusive('\n') {
        if !line.starts_with("target triple = ") {
            source.push_str(line);
        }
    }
    source
}

/// # Safety
///
/// The pointer must be null or a text that ends with a zero byte.
unsafe fn text(value: *const c_char) -> String {
    if value.is_null() {
        return "LLVM gave no message".to_string();
    }
    // SAFETY: the caller guarantees it.
    unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(unix)]
unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> Handle;
    fn dlsym(library: Handle, name: *const c_char) -> Handle;
}

#[cfg(unix)]
fn open(path: &CStr) -> Option<Handle> {
    const RTLD_NOW: c_int = 2;
    // SAFETY: the path ends with a zero byte.
    let library = unsafe { dlopen(path.as_ptr(), RTLD_NOW) };
    (!library.is_null()).then_some(library)
}

#[cfg(unix)]
fn symbol(library: Handle, name: &CStr) -> Option<Handle> {
    // SAFETY: the library is open, and the name ends with a zero byte.
    let address = unsafe { dlsym(library, name.as_ptr()) };
    (!address.is_null()).then_some(address)
}

#[cfg(not(unix))]
fn open(_path: &CStr) -> Option<Handle> {
    None
}

#[cfg(not(unix))]
fn symbol(_library: Handle, _name: &CStr) -> Option<Handle> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use yar_process_control::Deadline;

    fn target(triple: &str) -> Target {
        Target {
            os: String::new(),
            arch: String::new(),
            triple: Some(triple.to_string()),
        }
    }

    /// On Linux the packages of clang install the library, so it must load there.
    fn load(triple: &str) -> Option<Llvm> {
        let llvm = Llvm::load(&target(triple));
        assert!(
            llvm.is_some() || !cfg!(target_os = "linux"),
            "no LLVM library for {triple}"
        );
        llvm
    }

    const IR: &str = "source_filename = \"yar\"\ntarget triple = \"any\"\ndefine i64 @twice(ptr %p) {\n  %v = load i64, ptr %p\n  %r = mul i64 %v, 2\n  ret i64 %r\n}\n";

    #[test]
    fn compiles_an_object_for_each_target() {
        for (triple, magic) in [
            ("aarch64-apple-darwin", &b"\xcf\xfa\xed\xfe"[..]),
            ("x86_64-apple-darwin", b"\xcf\xfa\xed\xfe"),
            ("aarch64-unknown-linux-gnu", b"\x7fELF"),
            ("x86_64-unknown-linux-gnu", b"\x7fELF"),
            ("x86_64-pc-windows-gnu", b"\x64\x86"),
            ("wasm32-wasip1", b"\0asm"),
        ] {
            let Some(llvm) = load(triple) else { return };
            let object = llvm.compile(IR).unwrap();
            assert!(object.starts_with(magic), "{triple}");
            assert!(object.windows(5).any(|name| name == b"twice"), "{triple}");
        }
    }

    #[test]
    fn reports_ir_that_llvm_refuses() {
        let Some(llvm) = load("x86_64-unknown-linux-gnu") else {
            return;
        };
        let syntax = llvm.compile("define i32 @f() { ret i64 }").unwrap_err();
        assert!(syntax.contains("main.ll:"), "{syntax}");
        let unknown = llvm
            .compile("define void @f(ptr %p) {\n  call void @f(ptr %p) \"x\"\n  br label %a\na:\n  %v = phi i32 [ 1, %a ]\n  ret void\n}\n")
            .unwrap_err();
        assert!(!unknown.is_empty());
    }

    #[test]
    fn stops_at_the_deadline() {
        let Some(llvm) = load("x86_64-unknown-linux-gnu") else {
            return;
        };
        let deadline = Deadline::after(std::time::Duration::from_nanos(1)).unwrap();
        let error = crate::compile_with_llvm(llvm, IR.to_string(), deadline).unwrap_err();
        assert!(error.to_string().contains("\"LLVM\" timed out"), "{error}");
    }

    #[test]
    fn leaves_unknown_targets_to_the_c_compiler() {
        assert!(Llvm::load(&target("riscv64gc-unknown-linux-gnu")).is_none());
    }

    #[test]
    fn puts_the_layout_before_the_program() {
        assert_eq!(
            with_target("; yar\ntarget triple = \"old\"\nret\n", "e-m:o", "new"),
            "target datalayout = \"e-m:o\"\ntarget triple = \"new\"\n; yar\nret\n"
        );
    }
}
