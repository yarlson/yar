fn main() {
    println!("cargo:rerun-if-changed=src/runtime_exit.c");
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("wasm") {
        bundle_wasi_libc();
        return;
    }
    let mut build = cc::Build::new();
    build
        .file("src/runtime_exit.c")
        .warnings(true)
        .flag_if_supported("-fno-sanitize=all");
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() != Ok("windows") {
        build.flag_if_supported("-fPIC");
    }
    build.compile("yar_runtime_exit");
}

/// Puts the libc that comes with the Rust target into the static library, so
/// that generated programs link without a WASI SDK.
fn bundle_wasi_libc() {
    let rustc = std::env::var_os("RUSTC").expect("cargo sets RUSTC");
    let target = std::env::var("TARGET").expect("cargo sets TARGET");
    let output = std::process::Command::new(rustc)
        .args(["--print", "target-libdir", "--target", &target])
        .output()
        .expect("rustc runs");
    assert!(output.status.success(), "rustc has no library directory");
    let directory = String::from_utf8(output.stdout).expect("the path is UTF-8");
    println!(
        "cargo:rustc-link-search=native={}/self-contained",
        directory.trim()
    );
    println!("cargo:rustc-link-lib=static:+bundle=c");
}
