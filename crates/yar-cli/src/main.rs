use std::{
    env,
    error::Error,
    ffi::OsString,
    fmt, fs, io,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::mpsc,
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

mod docs;
mod invocation;
mod language_server;
mod llvm;
mod metadata_transaction;
mod project;
mod runtime_bundle;
mod test_cache;

use invocation::Invocation;
use llvm::Llvm;
use metadata_transaction::{FileChange, MetadataChanges};
use project::ProjectPaths;
use runtime_bundle::RuntimeBundle;
use test_cache::TestCache;

use yar_compiler::{
    compile::{CompileOptions, Unit, check_path_with_tests, compile_path, load_tests},
    diag,
    lock_graph::{
        merge_lock_entries_for_update, reconcile_lock_entries, requires_lock,
        validate_lock_entries_for_update, verify_locked_dependency_manifest,
    },
    manifest::{
        Dependency, Manifest, ManifestError, PackageInfo, STDLIB_IMPORT_ROOT, cache_dir_from_env,
        fetch_locked_dependency, is_cached, read_lock_file, read_manifest, resolve_dependencies,
        to_lock_entries, valid_alias, valid_dependency_alias, write_lock_file, write_manifest,
    },
};
use yar_process_control::{
    Deadline, DeadlineError, ProcessError, Timeout, output as process_output,
    status as process_status,
};

const RUNTIME_BUNDLE_ENV: &str = "YAR_RUNTIME_BUNDLE";
const LEGACY_RUNTIME_ARCHIVE_ENV: &str = "YAR_RUNTIME_ARCHIVE";
const MEMORY_CHECK_ENV: &str = "YAR_MEMORY_CHECK";
const BUILD_TIMEOUT_ENV: &str = "YAR_BUILD_TIMEOUT_SECS";
const TEST_TIMEOUT_ENV: &str = "YAR_TEST_TIMEOUT_SECS";
const GIT_TIMEOUT_ENV: &str = "YAR_GIT_TIMEOUT_SECS";
const DEFAULT_BUILD_TIMEOUT_SECS: u64 = 30;
const DEFAULT_TEST_TIMEOUT_SECS: u64 = 30;
const DEFAULT_GIT_TIMEOUT_SECS: u64 = 300;
fn main() -> ExitCode {
    match run(env::args_os().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Usage(message)) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
        Err(CliError::Diagnostics { path, diagnostics }) => {
            eprintln!("{}", diag::format(&path, &diagnostics));
            ExitCode::FAILURE
        }
        Err(CliError::ProcessExit(code)) => ExitCode::from(code.clamp(1, 255) as u8),
        Err(CliError::Other(err)) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<OsString>) -> Result<(), CliError> {
    let (command, command_args, manifest_path) =
        match invocation::parse(args).map_err(CliError::usage)? {
            Invocation::Help(help) => {
                print!("{help}");
                return Ok(());
            }
            Invocation::Version => {
                println!("yar {}", invocation::version());
                return Ok(());
            }
            Invocation::Command {
                command,
                command_args,
                manifest_path,
            } => (command, command_args, manifest_path),
        };
    let current_dir = env::current_dir()?;

    match command.as_str() {
        "check" => run_check(&command_args, &current_dir, manifest_path.as_deref()),
        "emit-ir" => run_emit_ir(&command_args, &current_dir, manifest_path.as_deref()),
        "build" => run_build(&command_args, &current_dir, manifest_path.as_deref()),
        "run" => run_run(&command_args, &current_dir, manifest_path.as_deref()),
        "test" => run_test(&command_args, &current_dir, manifest_path.as_deref()),
        "lsp" => run_lsp(&command_args),
        "docs" => run_docs(&command_args),
        "new" => run_new(&command_args, &current_dir, manifest_path.as_deref()),
        "init" => run_init(&command_args, &current_dir, manifest_path.as_deref()),
        "add" => run_add(&command_args, &current_dir, manifest_path.as_deref()),
        "remove" => run_remove(&command_args, &current_dir, manifest_path.as_deref()),
        "fetch" => run_fetch(&command_args, &current_dir, manifest_path.as_deref()),
        "lock" => run_lock(&command_args, &current_dir, manifest_path.as_deref()),
        "update" => run_update(&command_args, &current_dir, manifest_path.as_deref()),
        _ => Err(CliError::usage(format!("unknown command {command:?}"))),
    }
}

fn entry_project(
    current_dir: &Path,
    entry: &Path,
    manifest_path: Option<&Path>,
) -> Result<ProjectPaths, CliError> {
    let project = ProjectPaths::for_entry(current_dir, entry, manifest_path)?;
    if manifest_path.is_some() {
        project.require_manifest()?;
    }
    Ok(project)
}

fn metadata_project(
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<ProjectPaths, CliError> {
    let project = ProjectPaths::for_metadata(current_dir, manifest_path)?;
    project.require_manifest()?;
    Ok(project)
}

fn run_check(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    let path = parse_single_path(args, "usage: yar check [file|dir]")?;
    let project = entry_project(current_dir, &path, manifest_path)?;
    let (checked, diagnostics) = check_path_with_tests(&path, Some(project.root()))?;
    if !diagnostics.is_empty() {
        return Err(CliError::Diagnostics {
            path: path_string(&path),
            diagnostics,
        });
    }
    if checked.is_none() {
        return Err(CliError::other("checking stopped without diagnostics"));
    }
    Ok(())
}

fn run_emit_ir(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    let path = parse_single_path(args, "usage: yar emit-ir [file|dir]")?;
    let project = entry_project(current_dir, &path, manifest_path)?;
    let target = Target::resolve()?;
    let options = CompileOptions {
        target_triple: target.triple.clone(),
        project_root: Some(project.root().to_path_buf()),
    };
    let (unit, diagnostics) = compile_path(&path, &options)?;
    if !diagnostics.is_empty() {
        return Err(CliError::Diagnostics {
            path: path_string(&path),
            diagnostics,
        });
    }
    let Some(unit) = unit else {
        return Err(CliError::other("compilation stopped without diagnostics"));
    };
    print!("{}", unit.ir);
    Ok(())
}

fn run_build(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    let target = Target::resolve()?;
    let BuildArgs { path, output } = parse_build_args(args, &target)?;
    let deadline = build_timeout()?.start()?;
    let project = entry_project(current_dir, &path, manifest_path)?;
    build_path(&path, project.root(), &target, &output, deadline)
}

fn run_run(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    let RunArgs { path, program_args } = parse_run_args(args)?;
    let build_deadline = build_timeout()?.start()?;
    let project = entry_project(current_dir, &path, manifest_path)?;
    let target = Target::resolve()?;
    if target.is_cross() {
        return Err(CliError::other(format!(
            "cannot execute cross-compiled binary (target {}/{})",
            target.os, target.arch
        )));
    }

    let tmp_dir = TempDir::new("yar-rust-run")?;
    let output = tmp_dir
        .path()
        .join(format!("program{}", target.exe_suffix()));
    build_path(&path, project.root(), &target, &output, build_deadline)?;
    invoke_program(&output, &program_args, Deadline::none())
}

fn run_test(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    let (fresh, args) = match args.split_first() {
        Some((first, rest)) if first == "--fresh" => (true, rest),
        _ => (false, args),
    };
    let path = parse_single_path(args, "usage: yar test [--fresh] [file|dir]")?;
    let build_deadline = build_timeout()?.start()?;
    let test_timeout = test_timeout()?;
    let project = entry_project(current_dir, &path, manifest_path)?;
    let target = Target::resolve()?;
    if target.is_cross() {
        return Err(CliError::other(format!(
            "cannot execute cross-compiled test binary (target {}/{})",
            target.os, target.arch
        )));
    }

    let (tests, diagnostics) = load_tests(&path, Some(project.root()))?;
    let tests = require_checked(tests, diagnostics, &path)?;
    let tmp_dir = TempDir::new("yar-rust-test")?;
    let results = tmp_dir.path().join("results");
    let compile = |cached: &[bool]| {
        let (unit, diagnostics) = tests.compile(target.triple.as_deref(), cached, &results)?;
        require_checked(unit, diagnostics, &path)
    };
    let mut unit = compile(&[])?;
    let runtime = runtime_bundle(&target, build_deadline)?;

    let fingerprints = tests.fingerprints(&unit);
    let llvm = installed_llvm(&target);
    let cache = open_test_cache(&path, &runtime, llvm.as_ref(), build_deadline)
        .inspect_err(|error| eprintln!("yar: cannot use saved test results: {error}"))
        .ok()
        .flatten();
    let cached = fingerprints
        .iter()
        .map(|fingerprint| match (&cache, fingerprint) {
            (Some(cache), Some(fingerprint)) => !fresh && cache.has_passed(fingerprint),
            _ => false,
        })
        .collect::<Vec<_>>();

    let run = if cached.iter().all(|cached| *cached) {
        for name in tests.names() {
            println!("PASS: {name} (cached)");
        }
        println!("\n{} passed, 0 failed", cached.len());
        Ok(())
    } else {
        if cached.contains(&true) {
            unit = compile(&cached)?;
        }
        let output = tmp_dir.path().join(format!("test{}", target.exe_suffix()));
        build_unit(unit, &target, llvm, &runtime, &output, build_deadline)?;
        invoke_program(&output, &[], test_timeout.start()?)
    };

    if let Some(cache) = cache {
        let ran = fs::read_to_string(&results).unwrap_or_default();
        let mut ran = ran.chars().map(|result| result == '1');
        let passed = fingerprints
            .iter()
            .zip(&cached)
            .filter(|(_, cached)| **cached || ran.next().unwrap_or_default())
            .filter_map(|(fingerprint, _)| fingerprint.as_deref())
            .collect();
        if let Err(error) = cache.save(&passed) {
            eprintln!("yar: cannot save test results: {error}");
        }
    }
    run
}

fn run_lsp(args: &[OsString]) -> Result<(), CliError> {
    if !args.is_empty() {
        return Err(CliError::usage("usage: yar lsp"));
    }
    language_server::serve(io::stdin(), io::stdout().lock())?;
    Ok(())
}

fn require_checked<T>(
    value: Option<T>,
    diagnostics: Vec<diag::Diagnostic>,
    path: &Path,
) -> Result<T, CliError> {
    if !diagnostics.is_empty() {
        return Err(CliError::Diagnostics {
            path: path_string(path),
            diagnostics,
        });
    }
    value.ok_or_else(|| CliError::other("compilation stopped without diagnostics"))
}

/// Opens the saved results for the runtime, LLVM, the C compiler, and the target of
/// this build. A run with the memory check does not use them.
fn open_test_cache(
    entry: &Path,
    runtime: &RuntimeBundle,
    llvm: Option<&Llvm>,
    deadline: Deadline,
) -> Result<Option<TestCache>, CliError> {
    if env::var_os(MEMORY_CHECK_ENV).is_some() {
        return Ok(None);
    }
    let cc = c_compiler();
    let mut command = Command::new(&cc);
    command.arg("--version");
    let version = process_output(command, deadline)?;
    let archive = fs::read(runtime.archive())?;
    let llvm = llvm.map(Llvm::version).unwrap_or_default();
    let environment = [cc.as_bytes(), &version.stdout, llvm.as_bytes(), &archive];
    Ok(Some(TestCache::open(
        &cache_dir_from_env()?,
        entry,
        &environment,
    )?))
}

/// A compiler that the user selects with `CC` does all the work.
fn installed_llvm(target: &Target) -> Option<Llvm> {
    match env::var_os("CC") {
        Some(_) => None,
        None => Llvm::load(target),
    }
}

fn c_compiler() -> String {
    env::var("CC").unwrap_or_else(|_| "clang".to_string())
}

fn run_docs(args: &[OsString]) -> Result<(), CliError> {
    if args.is_empty() {
        print!("{}", docs::guide());
        return Ok(());
    }
    let mut output = String::new();
    for arg in args {
        let name = arg.to_string_lossy();
        let text = docs::topic(&name).ok_or_else(|| {
            CliError::usage(format!("unknown topic {name:?}\n\n{}", docs::topics()))
        })?;
        output.push_str(&text);
    }
    print!("{output}");
    Ok(())
}

const NEW_PROJECT_SOURCE: &str = r#"package main

import "std/strings"

fn greet(name str) str {
    return "hello, ${name}"
}

fn main() i32 {
    print("${greet("world")}\n")
    return 0
}

test "greets by name" {
    assert greet("yar") == "hello, yar"
}

test "keeps every name intact" (name str) {
    assert strings.has_suffix(greet(name), name)
}
"#;

fn run_new(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    const USAGE: &str = "usage: yar new <directory>";
    if args.is_empty() {
        return Err(CliError::usage(USAGE));
    }
    let directory = parse_single_path(args, USAGE)?;
    if manifest_path.is_some() {
        return Err(CliError::usage("yar new does not accept --manifest-path"));
    }
    let root = current_dir.join(&directory);
    if let Some(parent) = root.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(&root).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => {
            CliError::other(format!("{} already exists", directory.display()))
        }
        _ => error.into(),
    })?;
    let manifest = Manifest {
        package: PackageInfo {
            name: default_package_name(&root),
            version: String::new(),
        },
        dependencies: Default::default(),
    };
    fs::write(root.join("main.yar"), NEW_PROJECT_SOURCE)?;
    write_manifest_file(&root.join("yar.toml"), &manifest)?;
    docs::write_agent_files(&root)?;
    println!(
        "created {0}\n\n  cd {0}\n  yar test\n  yar run",
        directory.display()
    );
    Ok(())
}

fn run_init(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    if !args.is_empty() {
        return Err(CliError::usage("usage: yar init"));
    }
    let project = ProjectPaths::for_init(current_dir, manifest_path)?;
    let path = project.manifest();
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            return Err(CliError::other(format!(
                "{} already exists",
                path.display()
            )));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let manifest = Manifest {
        package: PackageInfo {
            name: default_package_name(project.root()),
            version: String::new(),
        },
        dependencies: Default::default(),
    };
    write_manifest_file(&path, &manifest)?;
    println!("created yar.toml");
    let created = docs::write_agent_files(project.root())?;
    for path in &created {
        println!("created {path}");
    }
    if !created.contains(&"AGENTS.md") {
        println!("AGENTS.md exists; tell coding agents in it to run `yar docs` first");
    }
    Ok(())
}

fn run_add(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    if args.len() < 2 {
        return Err(CliError::usage(
            "usage: yar add <alias> <git-url> [--tag=v1.0.0|--rev=abc123|--branch=main]\n       yar add <alias> --path=<dir>",
        ));
    }

    let alias = args[0].to_string_lossy();
    if alias == STDLIB_IMPORT_ROOT {
        return Err(CliError::other(format!(
            "dependency alias {alias:?} is reserved for the standard library"
        )));
    }
    if !valid_dependency_alias(&alias) {
        return Err(CliError::other(format!("invalid alias {alias:?}")));
    }

    let dependency = parse_dependency_args(&args[1..])?;
    let deadline = git_deadline()?;

    let project = ProjectPaths::for_metadata(current_dir, manifest_path)?;
    let mut manifest = read_or_create_manifest(&project)?;
    manifest.dependencies.insert(alias.to_string(), dependency);
    let manifest_content = write_manifest(&manifest)?;
    let lock_content = resolve_lock_content(project.root(), &manifest, deadline)?;
    publish_metadata(
        project.root(),
        FileChange::Write(manifest_content.as_bytes()),
        lock_content.as_deref(),
    )?;
    println!("added dependency {alias:?}");
    if lock_content.is_some() {
        println!("yar.lock updated");
    }
    Ok(())
}

fn run_remove(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    if args.len() != 1 {
        return Err(CliError::usage("usage: yar remove <alias>"));
    }

    let alias = args[0].to_string_lossy();
    let deadline = git_deadline()?;
    let project = metadata_project(current_dir, manifest_path)?;
    let mut manifest = read_project_manifest(&project)?;
    if manifest.dependencies.remove(alias.as_ref()).is_none() {
        return Err(CliError::other(format!("dependency {alias:?} not found")));
    }
    let manifest_content = write_manifest(&manifest)?;
    let lock_content = resolve_lock_content(project.root(), &manifest, deadline)?;
    publish_metadata(
        project.root(),
        FileChange::Write(manifest_content.as_bytes()),
        lock_content.as_deref(),
    )?;
    println!("removed dependency {alias:?}");
    if lock_content.is_some() {
        println!("yar.lock updated");
    }
    Ok(())
}

fn run_fetch(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    if !args.is_empty() {
        return Err(CliError::usage("usage: yar fetch"));
    }
    let deadline = git_deadline()?;
    let project = metadata_project(current_dir, manifest_path)?;
    let manifest = read_project_manifest(&project)?;
    let needs_lock = requires_lock(project.root(), &manifest)?;
    let entries = match read_lock_file(project.lock()) {
        Ok(entries) => entries,
        Err(ManifestError::Io(err)) if err.kind() == io::ErrorKind::NotFound && !needs_lock => {
            Vec::new()
        }
        Err(err) => {
            return Err(CliError::other(format!(
                "yar.lock is invalid: {err}; run 'yar lock'"
            )));
        }
    };
    reconcile_lock_entries(project.root(), &manifest, &entries).map_err(|err| {
        CliError::other(format!(
            "yar.toml and yar.lock do not describe one valid dependency graph (run 'yar lock'): {err}"
        ))
    })?;
    if entries.is_empty() {
        println!("all dependencies fetched");
        return Ok(());
    }
    let cache_dir = cache_dir_from_env()?;
    for entry in entries {
        if !is_cached(&cache_dir, &entry.git, &entry.commit) {
            println!("fetching {}...", entry.name);
        }
        fetch_locked_dependency(
            &cache_dir,
            &entry.git,
            &entry.commit,
            &entry.hash,
            deadline,
            |dependency_dir| {
                verify_locked_dependency_manifest(dependency_dir, &entry.dependencies).map_err(
                    |err| {
                        ManifestError::Invalid(format!(
                            "dependency manifest does not match yar.lock: {err}; run 'yar lock'"
                        ))
                    },
                )
            },
        )
        .map_err(|error| error.context(format!("fetching {}", entry.name)))?;
    }
    println!("all dependencies fetched");
    Ok(())
}

fn run_lock(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    if !args.is_empty() {
        return Err(CliError::usage("usage: yar lock"));
    }
    let deadline = git_deadline()?;
    let project = metadata_project(current_dir, manifest_path)?;
    update_lock_file(&project, deadline)
}

fn run_update(
    args: &[OsString],
    current_dir: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), CliError> {
    if args.len() > 1 {
        return Err(CliError::usage("usage: yar update [alias]"));
    }
    let deadline = git_deadline()?;
    let project = metadata_project(current_dir, manifest_path)?;
    match args.first() {
        Some(alias) => update_lock_file_for_alias(&project, &alias.to_string_lossy(), deadline),
        None => update_lock_file(&project, deadline),
    }
}

fn build_path(
    path: &Path,
    project_root: &Path,
    target: &Target,
    output: &Path,
    deadline: Deadline,
) -> Result<(), CliError> {
    let options = CompileOptions {
        target_triple: target.triple.clone(),
        project_root: Some(project_root.to_path_buf()),
    };
    let (unit, diagnostics) = compile_path(path, &options)?;
    if !diagnostics.is_empty() {
        return Err(CliError::Diagnostics {
            path: path_string(path),
            diagnostics,
        });
    }
    let Some(unit) = unit else {
        return Err(CliError::other("compilation stopped without diagnostics"));
    };

    let runtime = runtime_bundle(target, deadline)?;
    build_unit(
        unit,
        target,
        installed_llvm(target),
        &runtime,
        output,
        deadline,
    )
}

fn build_unit(
    unit: Unit,
    target: &Target,
    llvm: Option<Llvm>,
    runtime: &RuntimeBundle,
    output: &Path,
    deadline: Deadline,
) -> Result<(), CliError> {
    let tmp_dir = TempDir::new("yar-rust-build")?;
    let input = match llvm {
        Some(llvm) => {
            let path = tmp_dir.path().join("main.o");
            fs::write(&path, compile_with_llvm(llvm, unit.ir, deadline)?)?;
            path
        }
        None => {
            let path = tmp_dir.path().join("main.ll");
            fs::write(&path, unit.ir)?;
            path
        }
    };
    invoke_clang(target, &input, runtime, output, deadline)
}

/// Runs LLVM in a thread, because nothing can stop it at the deadline.
fn compile_with_llvm(llvm: Llvm, ir: String, deadline: Deadline) -> Result<Vec<u8>, CliError> {
    // The main thread, where a C compiler runs LLVM, has at least this much.
    const STACK_SIZE: usize = 8 << 20;
    let (sender, receiver) = mpsc::channel();
    let work = move || {
        let _ = sender.send(llvm.compile(&ir));
    };
    thread::Builder::new().stack_size(STACK_SIZE).spawn(work)?;
    let object = match deadline.remaining(Instant::now()) {
        Some(remaining) => receiver.recv_timeout(remaining),
        None => receiver.recv().map_err(Into::into),
    };
    match object {
        Ok(object) => object.map_err(|error| CliError::other(format!("LLVM failed: {error}"))),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(ProcessError::TimedOut {
            program: "LLVM".into(),
            timeout: deadline.timeout(),
        }
        .into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(CliError::other("LLVM stopped")),
    }
}

fn parse_single_path(args: &[OsString], usage: &'static str) -> Result<PathBuf, CliError> {
    if args.is_empty() {
        return Ok(PathBuf::from("."));
    }
    if args.len() != 1 {
        return Err(CliError::usage(usage));
    }
    let path = PathBuf::from(&args[0]);
    if path.as_os_str().is_empty() || args[0].to_string_lossy().starts_with('-') {
        return Err(CliError::usage(usage));
    }
    Ok(path)
}

struct BuildArgs {
    path: PathBuf,
    output: PathBuf,
}

struct RunArgs {
    path: PathBuf,
    program_args: Vec<OsString>,
}

fn parse_run_args(args: &[OsString]) -> Result<RunArgs, CliError> {
    const USAGE: &str = "usage: yar run [file|dir] [-- <argument>...]";
    let delimiter = args.iter().position(|arg| arg == "--");
    let (path_args, program_args) = match delimiter {
        Some(index) => (&args[..index], args[index + 1..].to_vec()),
        None => (args, Vec::new()),
    };
    Ok(RunArgs {
        path: parse_single_path(path_args, USAGE)?,
        program_args,
    })
}

fn parse_build_args(args: &[OsString], target: &Target) -> Result<BuildArgs, CliError> {
    let mut path = None;
    let mut output = PathBuf::from(default_output_name(target));
    let mut idx = 0;
    while idx < args.len() {
        if args[idx] == "-o" {
            idx += 1;
            if idx >= args.len() {
                return Err(CliError::usage("usage: yar build [file|dir] [-o output]"));
            }
            output = PathBuf::from(&args[idx]);
        } else if args[idx].to_string_lossy().starts_with('-') {
            return Err(CliError::usage(format!(
                "unknown build flag {:?}",
                args[idx].to_string_lossy()
            )));
        } else if path.replace(PathBuf::from(&args[idx])).is_some() {
            return Err(CliError::usage("usage: yar build [file|dir] [-o output]"));
        }
        idx += 1;
    }

    Ok(BuildArgs {
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        output,
    })
}

fn parse_dependency_args(args: &[OsString]) -> Result<Dependency, CliError> {
    let mut dependency = Dependency::default();
    for arg in args {
        let arg = arg.to_string_lossy();
        if let Some(value) = arg.strip_prefix("--tag=") {
            dependency.tag = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--rev=") {
            dependency.rev = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--branch=") {
            dependency.branch = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--path=") {
            dependency.path = value.to_string();
        } else if dependency.git.is_empty() {
            dependency.git = arg.to_string();
        } else {
            return Err(CliError::usage(format!("unexpected argument {arg:?}")));
        }
    }

    if dependency.is_local() {
        if !dependency.git.is_empty()
            || !dependency.tag.is_empty()
            || !dependency.rev.is_empty()
            || !dependency.branch.is_empty()
        {
            return Err(CliError::usage(
                "--path cannot be combined with git options",
            ));
        }
        return Ok(dependency);
    }
    if dependency.git.is_empty() {
        return Err(CliError::usage("git URL required"));
    }
    if dependency.tag.is_empty() && dependency.rev.is_empty() && dependency.branch.is_empty() {
        return Err(CliError::usage("one of --tag, --rev, or --branch required"));
    }
    Ok(dependency)
}

fn read_or_create_manifest(project: &ProjectPaths) -> Result<Manifest, CliError> {
    let path = project.manifest();
    match read_manifest(&path) {
        Ok(manifest) => Ok(manifest),
        Err(ManifestError::Io(err)) if err.kind() == io::ErrorKind::NotFound => Ok(Manifest {
            package: PackageInfo {
                name: default_package_name(project.root()),
                version: String::new(),
            },
            dependencies: Default::default(),
        }),
        Err(error) => Err(manifest_read_error(&path, error)),
    }
}

fn read_project_manifest(project: &ProjectPaths) -> Result<Manifest, CliError> {
    let path = project.manifest();
    read_manifest(&path).map_err(|error| manifest_read_error(&path, error))
}

fn manifest_read_error(path: &Path, error: ManifestError) -> CliError {
    CliError::other(format!("reading manifest {}: {error}", path.display()))
}

fn default_package_name(root: &Path) -> String {
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| valid_alias(name))
        .unwrap_or_else(|| "myproject".to_string());
    if name.is_empty() {
        "myproject".to_string()
    } else {
        name
    }
}

fn write_manifest_file(path: &Path, manifest: &Manifest) -> Result<(), CliError> {
    let content = write_manifest(manifest)?;
    fs::write(path, content)?;
    Ok(())
}

fn update_lock_file(project: &ProjectPaths, deadline: Deadline) -> Result<(), CliError> {
    let manifest = read_project_manifest(project)?;
    let lock_content = resolve_lock_content(project.root(), &manifest, deadline)?;
    publish_metadata(
        project.root(),
        FileChange::Preserve,
        lock_content.as_deref(),
    )?;
    if lock_content.is_some() {
        println!("yar.lock updated");
    }
    Ok(())
}

fn resolve_lock_content(
    root_dir: &Path,
    manifest: &Manifest,
    deadline: Deadline,
) -> Result<Option<String>, CliError> {
    if !requires_lock(root_dir, manifest)? {
        return Ok(None);
    }
    let cache_dir = cache_dir_from_env()?;
    let resolved = resolve_dependencies(root_dir, manifest, &cache_dir, deadline)?;
    let entries = to_lock_entries(&resolved);
    reconcile_lock_entries(root_dir, manifest, &entries)?;
    if entries.is_empty() {
        return Ok(None);
    }
    Ok(Some(write_lock_file(&entries)))
}

fn update_lock_file_for_alias(
    project: &ProjectPaths,
    alias: &str,
    deadline: Deadline,
) -> Result<(), CliError> {
    let manifest = read_project_manifest(project)?;
    let Some(dependency) = manifest.dependencies.get(alias) else {
        return Err(CliError::other(format!("dependency {alias:?} not found")));
    };
    if dependency.is_local() {
        return Err(CliError::other(format!(
            "dependency {alias:?} is a path dependency and has no independent locked revision; run 'yar lock'"
        )));
    }

    let existing_entries = match read_lock_file(project.lock()) {
        Ok(entries) => entries,
        Err(ManifestError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
            return update_lock_file(project, deadline);
        }
        Err(err) => {
            return Err(CliError::other(format!(
                "cannot selectively update an invalid or legacy yar.lock: {err}; run 'yar lock'"
            )));
        }
    };
    validate_lock_entries_for_update(project.root(), &manifest, alias, &existing_entries).map_err(
        |err| {
            CliError::other(format!(
                "cannot selectively update {alias:?}: {err}; run 'yar lock' to regenerate the full graph"
            ))
        },
    )?;

    let mut selected_manifest = Manifest {
        package: manifest.package.clone(),
        dependencies: Default::default(),
    };
    selected_manifest
        .dependencies
        .insert(alias.to_string(), dependency.clone());

    let cache_dir = cache_dir_from_env()?;
    let resolved = resolve_dependencies(project.root(), &selected_manifest, &cache_dir, deadline)?;
    let updated_entries = to_lock_entries(&resolved);
    let merged_entries = merge_lock_entries_for_update(
        project.root(),
        &manifest,
        alias,
        &existing_entries,
        &updated_entries,
    )
    .map_err(|err| {
        CliError::other(format!(
            "cannot selectively update {alias:?}: {err}; run 'yar lock' to regenerate the full graph"
        ))
    })?;

    let lock_content = if merged_entries.is_empty() {
        None
    } else {
        Some(write_lock_file(&merged_entries))
    };
    publish_metadata(
        project.root(),
        FileChange::Preserve,
        lock_content.as_deref(),
    )?;
    println!("yar.lock updated");
    Ok(())
}

fn publish_metadata(
    root_dir: &Path,
    manifest: FileChange<'_>,
    lock_content: Option<&str>,
) -> Result<(), CliError> {
    let lock = match lock_content {
        Some(content) => FileChange::Write(content.as_bytes()),
        None => FileChange::Delete,
    };
    metadata_transaction::publish(root_dir, MetadataChanges { manifest, lock })
        .map_err(|err| CliError::other(format!("publishing dependency metadata: {err}")))
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Target {
    os: String,
    arch: String,
    triple: Option<String>,
}

impl Target {
    fn resolve() -> Result<Self, CliError> {
        let yar_os = env::var("YAR_OS").unwrap_or_default();
        let yar_arch = env::var("YAR_ARCH").unwrap_or_default();
        if yar_os.is_empty() && yar_arch.is_empty() {
            return Ok(host_target());
        }
        if yar_os.is_empty() || yar_arch.is_empty() {
            return Err(CliError::other("set both YAR_OS and YAR_ARCH, or neither"));
        }
        let Some(triple) = target_triple(&yar_os, &yar_arch) else {
            return Err(CliError::other(format!(
                "unsupported target {yar_os}/{yar_arch}; supported targets: {}",
                supported_targets()
            )));
        };
        Ok(Self {
            os: yar_os,
            arch: yar_arch,
            triple: Some(triple.to_string()),
        })
    }

    fn is_cross(&self) -> bool {
        let host = host_target();
        self.os != host.os || self.arch != host.arch || self.triple != host.triple
    }

    fn exe_suffix(&self) -> &'static str {
        match self.os.as_str() {
            "windows" => ".exe",
            "wasi" => ".wasm",
            _ => "",
        }
    }
}

fn host_target() -> Target {
    let os = match env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
    .to_string();
    let arch = match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
    .to_string();
    let supported_host_abi = match env::consts::OS {
        "macos" => cfg!(target_abi = "") && cfg!(target_endian = "little"),
        "linux" | "windows" => {
            cfg!(target_env = "gnu") && cfg!(target_abi = "") && cfg!(target_endian = "little")
        }
        _ => false,
    };
    let triple = supported_host_abi
        .then(|| target_triple(&os, &arch))
        .flatten()
        .map(str::to_string);
    Target { os, arch, triple }
}

fn target_triple(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("darwin", "amd64") => Some("x86_64-apple-darwin"),
        ("darwin", "arm64") => Some("aarch64-apple-darwin"),
        ("linux", "amd64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "arm64") => Some("aarch64-unknown-linux-gnu"),
        ("windows", "amd64") => Some("x86_64-pc-windows-gnu"),
        ("wasi", "wasm") => Some("wasm32-wasip1"),
        _ => None,
    }
}

fn supported_targets() -> &'static str {
    "darwin/amd64, darwin/arm64, linux/amd64, linux/arm64, windows/amd64, wasi/wasm"
}

#[cfg(test)]
mod target_tests {
    use super::*;

    #[test]
    fn a_different_target_abi_is_cross_compilation() {
        let mut target = host_target();
        target.triple = Some("different-target-abi".to_string());
        assert!(target.is_cross());
    }
}

fn default_output_name(target: &Target) -> &'static str {
    match target.os.as_str() {
        "windows" => "a.exe",
        "wasi" => "a.wasm",
        _ => "a.out",
    }
}

fn runtime_bundle(target: &Target, deadline: Deadline) -> Result<RuntimeBundle, CliError> {
    let Some(triple) = target.triple.as_deref() else {
        if target.os == "windows" && target.arch == "amd64" {
            return Err(CliError::other(
                "this native Windows host ABI is unsupported; use the x86_64-pc-windows-gnu release toolchain",
            ));
        }
        return Err(CliError::other(format!(
            "target {}/{} has no supported runtime bundle triple",
            target.os, target.arch
        )));
    };
    if env::var_os(LEGACY_RUNTIME_ARCHIVE_ENV).is_some() {
        return Err(CliError::other(format!(
            "{LEGACY_RUNTIME_ARCHIVE_ENV} was replaced by {RUNTIME_BUNDLE_ENV}; point {RUNTIME_BUNDLE_ENV} at a validated target runtime bundle directory"
        )));
    }
    if let Some(path) = runtime_bundle_from_env()? {
        return RuntimeBundle::load(&path, triple).map_err(CliError::other);
    }
    if let Some(path) = runtime_bundle_next_to_exe(triple)? {
        return RuntimeBundle::load(&path, triple).map_err(CliError::other);
    }
    if target.is_cross() {
        return Err(CliError::other(format!(
            "cross-compiling for {triple} requires an installed runtimes/{triple} bundle or {RUNTIME_BUNDLE_ENV} pointing at a validated target runtime bundle"
        )));
    }

    let root = repo_root()?;
    let archive = build_rust_runtime(&root, deadline)?;
    RuntimeBundle::load_with_archive(
        &root.join("runtime-bundles").join(triple),
        triple,
        Some(archive),
    )
    .map_err(CliError::other)
}

fn runtime_bundle_from_env() -> Result<Option<PathBuf>, CliError> {
    let Some(path) = env::var_os(RUNTIME_BUNDLE_ENV) else {
        return Ok(None);
    };
    if path.is_empty() {
        Err(CliError::other(format!(
            "{RUNTIME_BUNDLE_ENV} must point at a target runtime bundle directory"
        )))
    } else {
        Ok(Some(PathBuf::from(path)))
    }
}

fn runtime_bundle_next_to_exe(triple: &str) -> Result<Option<PathBuf>, CliError> {
    let exe = env::current_exe()?;
    let Some(dir) = exe.parent() else {
        return Ok(None);
    };
    let bundle = dir.join("runtimes").join(triple);
    if bundle.exists() {
        return Ok(Some(bundle));
    }
    Ok(None)
}

fn require_runtime_archive(path: PathBuf) -> Result<PathBuf, CliError> {
    if path.is_file() {
        return Ok(path);
    }
    Err(CliError::other(format!(
        "rust runtime archive not found at {}",
        path.display()
    )))
}

fn build_rust_runtime(root: &Path, deadline: Deadline) -> Result<PathBuf, CliError> {
    let target_dir = match env::var_os("CARGO_TARGET_DIR") {
        Some(path) if path.is_empty() => {
            return Err(CliError::other("CARGO_TARGET_DIR must not be empty"));
        }
        Some(path) if Path::new(&path).is_absolute() => PathBuf::from(path),
        Some(path) => root.join(path),
        None => root.join("target"),
    };
    let mut command = Command::new("cargo");
    command
        .args(["build", "-p", "yar-runtime", "--release", "--target-dir"])
        .arg(&target_dir)
        .current_dir(root);
    let output = process_output(command, deadline)?;
    if !output.status.success() {
        return Err(CliError::other(format!(
            "cargo build -p yar-runtime --release failed: {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    require_runtime_archive(target_dir.join("release").join(rust_runtime_archive_name()))
}

fn invoke_clang(
    target: &Target,
    input: &Path,
    runtime: &RuntimeBundle,
    output_path: &Path,
    deadline: Deadline,
) -> Result<(), CliError> {
    let cc = c_compiler();
    let mut args = vec![
        OsString::from("-O2"),
        OsString::from("-Wno-override-module"),
    ];
    if let Some(triple) = &target.triple {
        args.push(OsString::from(format!("--target={triple}")));
    }
    args.push(input.as_os_str().to_owned());
    args.push(runtime.archive().as_os_str().to_owned());
    args.push(OsString::from("-o"));
    args.push(output_path.as_os_str().to_owned());
    match target.os.as_str() {
        // Apple's linker ignores -s, so it takes the options for local and debug symbols.
        "darwin" => args.extend(
            [
                "-Wl,-dead_strip",
                "-Wl,-exported_symbol,_main",
                "-Wl,-x",
                "-Wl,-S",
            ]
            .map(OsString::from),
        ),
        "linux" => args.extend(["-Wl,--gc-sections", "-s"].map(OsString::from)),
        // The runtime archive holds the WASI libc and the entry point. The stack
        // is as large as on native targets and comes first, so an overflow traps.
        "wasi" => args.extend(
            [
                "-nostdlib",
                "-s",
                "-Wl,-z,stack-size=8388608",
                "-Wl,--stack-first",
            ]
            .map(OsString::from),
        ),
        "windows" => args.push(OsString::from("-s")),
        _ => {}
    }
    runtime.append_library_args(&mut args);

    let mut command = Command::new(&cc);
    command.args(&args);
    let output = process_output(command, deadline)?;
    if !output.status.success() {
        return Err(CliError::other(format!(
            "{cc} failed: {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn invoke_program(path: &Path, args: &[OsString], deadline: Deadline) -> Result<(), CliError> {
    let mut command = Command::new(path);
    command.args(args);
    let status = process_status(command, deadline)?;
    if !status.success() {
        return Err(match status.code() {
            Some(code) => CliError::ProcessExit(code),
            None => CliError::other(format!("program stopped by {status}")),
        });
    }
    Ok(())
}

fn build_timeout() -> Result<Timeout, CliError> {
    Ok(Timeout::from_env(
        BUILD_TIMEOUT_ENV,
        DEFAULT_BUILD_TIMEOUT_SECS,
    )?)
}

fn test_timeout() -> Result<Timeout, CliError> {
    Ok(Timeout::from_env(
        TEST_TIMEOUT_ENV,
        DEFAULT_TEST_TIMEOUT_SECS,
    )?)
}

fn git_deadline() -> Result<Deadline, CliError> {
    Ok(Timeout::from_env(GIT_TIMEOUT_ENV, DEFAULT_GIT_TIMEOUT_SECS)?.start()?)
}

fn repo_root() -> Result<PathBuf, CliError> {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        if dir.join("Cargo.toml").exists() && dir.join("crates/yar-runtime").exists() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err(CliError::other("cannot locate repository root"));
        }
    }
}

fn rust_runtime_archive_name() -> &'static str {
    rust_runtime_archive_names()[0]
}

fn rust_runtime_archive_names() -> &'static [&'static str] {
    if cfg!(all(target_os = "windows", target_env = "msvc")) {
        &["yar_runtime.lib"]
    } else {
        &["libyar_runtime.a"]
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[derive(Debug)]
enum CliError {
    Usage(String),
    Diagnostics {
        path: String,
        diagnostics: Vec<diag::Diagnostic>,
    },
    ProcessExit(i32),
    Other(Box<dyn Error>),
}

impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        CliError::Usage(message.into())
    }

    fn other(message: impl Into<String>) -> Self {
        CliError::Other(message.into().into())
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::Usage(message) => f.write_str(message),
            CliError::Diagnostics { .. } => f.write_str("diagnostics available"),
            CliError::ProcessExit(code) => write!(f, "program exited with status {code}"),
            CliError::Other(err) => write!(f, "{err}"),
        }
    }
}

impl Error for CliError {}

impl From<yar_compiler::compile::CompileError> for CliError {
    fn from(value: yar_compiler::compile::CompileError) -> Self {
        CliError::Other(Box::new(value))
    }
}

impl From<yar_compiler::package::LoadError> for CliError {
    fn from(value: yar_compiler::package::LoadError) -> Self {
        CliError::Other(Box::new(value))
    }
}

impl From<ManifestError> for CliError {
    fn from(value: ManifestError) -> Self {
        if let Some(signal) = value.interrupted_signal() {
            return CliError::ProcessExit(128 + signal);
        }
        CliError::Other(Box::new(value))
    }
}

impl From<io::Error> for CliError {
    fn from(value: io::Error) -> Self {
        CliError::Other(Box::new(value))
    }
}

impl From<DeadlineError> for CliError {
    fn from(value: DeadlineError) -> Self {
        CliError::Other(Box::new(value))
    }
}

impl From<ProcessError> for CliError {
    fn from(value: ProcessError) -> Self {
        if let Some(signal) = value.interrupted_signal() {
            return CliError::ProcessExit(128 + signal);
        }
        CliError::Other(Box::new(value))
    }
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
