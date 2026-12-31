use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use yar_compiler::manifest::{
    Dependency, LockDependency, LockEntry, cache_path, hash_dir, parse_lock_file, parse_manifest,
    write_lock_file,
};

#[test]
fn root_help_and_version_are_successful_information_commands() {
    for flag in ["-h", "--help"] {
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .arg(flag)
            .output()
            .unwrap();

        assert!(output.status.success(), "flag {flag:?}");
        assert!(output.stderr.is_empty(), "flag {flag:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("usage: yar"), "stdout: {stdout}");
        for command in [
            "new", "docs", "check", "emit-ir", "build", "run", "test", "lsp", "init", "add",
            "remove", "fetch", "lock", "update",
        ] {
            assert!(stdout.contains(command), "missing {command:?}: {stdout}");
        }
    }

    let expected_version = option_env!("YAR_BUILD_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    for flag in ["-V", "--version"] {
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .arg(flag)
            .output()
            .unwrap();

        assert!(output.status.success(), "flag {flag:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("yar {expected_version}\n")
        );
        assert!(output.stderr.is_empty(), "flag {flag:?}");
    }
}

#[test]
fn every_command_help_is_side_effect_free() {
    let dir = temp_dir("yar-cli-command-help");
    let missing_manifest = dir.join("missing/yar.toml");
    let commands = [
        ("check", "yar check [file|dir]"),
        ("emit-ir", "yar emit-ir [file|dir]"),
        ("build", "yar build [file|dir]"),
        ("run", "yar run [file|dir] [-- <argument>...]"),
        ("test", "yar test [--fresh] [file|dir]"),
        ("lsp", "yar lsp"),
        ("new", "yar new <directory>"),
        ("docs", "yar docs [topic...]"),
        ("init", "yar init"),
        ("add", "yar add <alias>"),
        ("remove", "yar remove <alias>"),
        ("fetch", "yar fetch"),
        ("lock", "yar lock"),
        ("update", "yar update [alias]"),
    ];

    for (command, usage) in commands {
        for flag in ["-h", "--help"] {
            let output = Command::new(env!("CARGO_BIN_EXE_yar"))
                .args([
                    "--manifest-path",
                    missing_manifest.to_str().unwrap(),
                    command,
                    flag,
                ])
                .env("YAR_OS", "invalid")
                .env("YAR_ARCH", "invalid")
                .output()
                .unwrap();

            assert!(
                output.status.success(),
                "{command} {flag}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.stderr.is_empty(), "{command} {flag}");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains(usage),
                "{command} {flag}: {}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }
}

#[test]
fn docs_print_a_guide_whose_programs_compile() {
    let dir = temp_dir("yar-cli-docs-guide");
    let output = yar_in(&dir, &["docs"]);
    assert!(output.status.success());
    let guide = String::from_utf8(output.stdout).unwrap();
    assert!(guide.contains("ownership") && guide.contains("std/http"));

    let programs: Vec<&str> = guide
        .split("```\n")
        .filter(|block| block.starts_with("package main\n"))
        .collect();
    assert!(!programs.is_empty());
    for program in programs {
        fs::write(dir.join("main.yar"), program).unwrap();
        let checked = yar_in(&dir, &["check"]);
        assert!(
            checked.status.success(),
            "{program}\n{}",
            String::from_utf8_lossy(&checked.stderr)
        );
    }
}

#[test]
fn docs_print_every_listed_topic_and_reject_others() {
    let dir = temp_dir("yar-cli-docs-topics");
    let guide = String::from_utf8(yar_in(&dir, &["docs"]).stdout).unwrap();
    let (_, topics) = guide.split_once("## Topics of yar ").unwrap();
    let names: Vec<&str> = topics
        .lines()
        .filter_map(|line| line.strip_prefix("- ")?.split_once(": "))
        .flat_map(|(_, names)| names.split(' '))
        .collect();
    for name in ["errors", "std/http", "commands", "language", "style"] {
        assert!(names.contains(&name), "missing {name}: {topics}");
    }
    let mut args = vec!["docs"];
    args.extend(&names);
    assert!(yar_in(&dir, &args).status.success());

    let packages = fs::read_dir(fixture("stdlib/packages")).unwrap();
    for package in packages {
        let name = format!("std/{}", package.unwrap().file_name().to_string_lossy());
        assert!(names.contains(&name.as_str()), "{name} has no docs");
    }

    let two = String::from_utf8(yar_in(&dir, &["docs", "errors", "std/sort"]).stdout).unwrap();
    assert!(two.starts_with("## Errors\n"));
    assert!(two.contains("\n## sort\n"));
    assert!(!two.contains("## Ownership"));

    let unknown = yar_in(&dir, &["docs", "std/nothing"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(unknown.stdout.is_empty());
    let message = String::from_utf8_lossy(&unknown.stderr);
    assert!(message.contains("unknown topic \"std/nothing\"") && message.contains("std/http"));
}

#[test]
fn check_accepts_testdata_fixture() {
    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "check",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn check_stops_before_llvm_generation() {
    let dir = temp_dir("yar-cli-check-without-codegen");
    let source = dir.join("main.yar");
    fs::write(
        &source,
        r#"package main

enum Huge {
    Value { data [268435456]i64 }
}

fn main() i32 {
    return 0
}
"#,
    )
    .unwrap();

    let emit_output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["emit-ir", source.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!emit_output.status.success(), "expected emit-ir to fail");
    assert!(
        String::from_utf8_lossy(&emit_output.stderr).contains("array size overflow"),
        "stderr did not include the LLVM generation failure: {}",
        String::from_utf8_lossy(&emit_output.stderr)
    );
    assert!(emit_output.stdout.is_empty());

    let check_output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", source.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(
        check_output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&check_output.stderr)
    );
    assert!(check_output.stdout.is_empty());
    assert!(check_output.stderr.is_empty());
}

#[test]
fn check_rejects_method_value_selector() {
    let dir = temp_dir("yar-cli-method-value-check");
    let source = dir.join("main.yar");
    fs::write(
        &source,
        r#"
package main

struct User {
    name str
}

fn (u User) label() str {
    return u.name
}

fn main() i32 {
    user := User{name: "ada"}
    method := user.label
    return 0
}
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", source.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected check to fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("method values are not supported"),
        "stderr did not include method-value diagnostic: {stderr}"
    );
}

#[test]
fn check_reports_non_errorable_propagate_operand() {
    let dir = temp_dir("yar-cli-propagate-check");
    let source = dir.join("main.yar");
    fs::write(
        &source,
        r#"
package main

fn main() i32 {
    x := 1?
    return x
}
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", source.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected check to fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("? requires an errorable expression or error value"),
        "stderr did not include propagate operand diagnostic: {stderr}"
    );
    assert!(
        !stderr.contains("cannot use ? in a function that cannot return an error"),
        "stderr should not report propagation-context failure for a non-errorable operand: {stderr}"
    );
}

#[test]
fn check_rejects_value_or_handler_that_falls_through() {
    let dir = temp_dir("yar-cli-or-handler-check");
    let source = dir.join("main.yar");
    fs::write(
        &source,
        r#"
package main

fn maybe() !i32 {
    return 1
}

fn main() i32 {
    value := maybe() or |err| {
        print(to_str(err))
    }
    return value
}
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", source.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected check to fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("or handler for a value result must terminate control flow"),
        "stderr did not include value-handler termination diagnostic: {stderr}"
    );
}

#[test]
fn emit_ir_prints_rust_codegen_output() {
    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "emit-ir",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("; yar rust codegen"));
    assert!(stdout.contains("define i32 @main(i32 %argc, ptr %argv)"));
}

#[test]
fn run_executes_testdata_fixture() {
    let dir = temp_dir("yar-cli-run");
    let runtime_bundle = build_runtime_bundle(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["run", fixture("testdata/hello/main.yar").to_str().unwrap()])
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hello, world\n");
}

#[test]
fn links_are_created_read_and_removed_without_their_targets() {
    let dir = temp_dir("yar-cli-links");
    let runtime_bundle = build_runtime_bundle(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "run",
            fixture("testdata/stdlib_fs_links/main.yar")
                .to_str()
                .unwrap(),
        ])
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();

    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello\n\
         note: symlink to data/note\n\
         note leads to a file\n\
         dir: symlink to data\n\
         dir leads to a directory\n\
         broken: symlink\n\
         data: directory\n\
         absent: error.NotFound\n\
         a file has no target: error.InvalidArgument\n\
         no file, no target: error.NotFound\n\
         a link never replaces a file: error.AlreadyExists\n\
         real path: true\n\
         same file: true\n\
         same as its directory: false\n\
         broken: error.NotFound, dir: error.NotFound\n\
         hello\n",
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success());
}

#[cfg(unix)]
#[test]
fn a_copy_keeps_links_and_permissions() {
    let dir = temp_dir("yar-cli-copy");
    let runtime_bundle = build_runtime_bundle(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "run",
            fixture("testdata/stdlib_fs_copy/main.yar")
                .to_str()
                .unwrap(),
        ])
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();

    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hello\n\
         mode of a file: 448\n\
         mode of a directory: 320\n\
         the link stays relative: ../note\n\
         the empty directory: 0\n\
         copy over a file: error.AlreadyExists\n\
         copy of nothing: error.NotFound\n\
         copy into itself: error.InvalidArgument\n\
         copy next to it: 3\n\
         wrong mode: error.InvalidArgument\n\
         remove_dir keeps a directory with entries\n\
         and it is still there: 2\n",
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success());
}

#[cfg(unix)]
#[test]
fn a_command_has_a_directory_and_an_environment_and_can_replace_the_program() {
    let dir = temp_dir("yar-cli-command");
    let runtime_bundle = build_runtime_bundle(&dir);
    let program = dir.join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("build")
        .arg(fixture("testdata/stdlib_process_command/main.yar"))
        .arg("-o")
        .arg(&program)
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    let output = Command::new(&program).env("HOME", "/").output().unwrap();

    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "directory: true\n\
         a=b, removed\n\
         exec: error.NotFound\n\
         still in the old directory: true\n\
         terminal: false, exec ran\n"
    );
    assert_eq!(output.status.code(), Some(7));
}

#[cfg(unix)]
#[test]
fn a_write_to_a_closed_pipe_is_an_error_and_not_the_end_of_the_program() {
    let dir = temp_dir("yar-cli-closed-pipe");
    let runtime_bundle = build_runtime_bundle(&dir);
    fs::write(
        dir.join("main.yar"),
        r#"package main

import "std/stdio"

fn wait_for(done chan[bool]) void {
    chan_recv(done) or |err| {
        return
    }
}

fn write_text(done chan[bool]) i32 {
    code := 0
    stdio.Out.write("more text") or |err| {
        stdio.Out.eprint("write: ${err}\n")
        code = 3
    }
    chan_close(done)
    return code
}

fn main() i32 {
    print("some text without a line end")
    // The system can give a signal to any thread, so there must be another one.
    done := chan_new[bool](1)
    code := 0
    taskgroup []void {
        spawn wait_for(done)
        code = write_text(done)
    }
    return code
}
"#,
    )
    .unwrap();
    let program = dir.join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("build")
        .arg(dir.join("main.yar"))
        .arg("-o")
        .arg(&program)
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .status()
        .unwrap();
    assert!(built.success());

    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(&program)
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();

    assert_eq!(String::from_utf8_lossy(&output.stderr), "write: error.IO\n");
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn check_accepts_a_library_package_and_finds_its_errors() {
    let dir = temp_dir("yar-cli-check-library");
    fs::write(dir.join("yar.toml"), "[package]\nname = \"app\"\n").unwrap();
    let library = dir.join("words");
    fs::create_dir(&library).unwrap();
    let source = "package words\n\npub fn one() i32 {\n    return 1\n}\n";
    fs::write(library.join("a.yar"), source).unwrap();

    let checked = yar_in(&dir, &["check", "words"]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );

    let test = "package words\n\ntest \"one\" {\n    assert one() == \"1\"\n}\n";
    fs::write(library.join("b.yar"), test).unwrap();
    let checked = yar_in(&dir, &["check", "words"]);
    assert_eq!(checked.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&checked.stderr);
    assert!(errors.contains("b.yar:4:"), "{errors}");
    assert!(!errors.contains("missing main"), "{errors}");

    fs::write(dir.join("main.yar"), "package main\n").unwrap();
    let checked = yar_in(&dir, &["check"]);
    assert_eq!(checked.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&checked.stderr).contains("missing main function"));
}

#[cfg(unix)]
#[test]
fn a_built_program_has_no_symbols() {
    let dir = temp_dir("yar-cli-symbols");
    let runtime_bundle = build_runtime_bundle(&dir);
    let program = dir.join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("build")
        .arg(fixture("testdata/hello/main.yar"))
        .arg("-o")
        .arg(&program)
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .status()
        .unwrap();
    assert!(built.success());

    let content = fs::read(&program).unwrap();
    assert!(!content.windows(9).any(|text| text == b"yar_print"));
    assert!(Command::new(&program).status().unwrap().success());
}

#[test]
fn run_forwards_arguments_after_the_delimiter_verbatim() {
    let dir = temp_dir("yar-cli-run-arguments");
    let source = dir.join("main.yar");
    fs::write(
        &source,
        r#"package main

import "std/env"

fn main() i32 needs { env.Read } {
    args := env.Read.args()
    if len(args) != 5 {
        return 1
    }
    if args[1] != "plain" || args[2] != "--help" || args[3] != "" || args[4] != "--" {
        return 2
    }
    return 7
}
"#,
    )
    .unwrap();
    let runtime_bundle = build_runtime_bundle(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("run")
        .arg(&source)
        .arg("--")
        .arg("plain")
        .arg("--help")
        .arg("")
        .arg("--")
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(7),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());

    let usage = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("run")
        .arg(&source)
        .arg("plain")
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("usage: yar run"));
}

#[cfg(unix)]
#[test]
fn build_uses_explicit_runtime_bundle_without_cargo() {
    let dir = temp_dir("yar-cli-runtime-archive");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let cc = fake_cc(&dir);
    let output_path = dir.join("program");

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            output_path.to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("PATH", &dir)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output_path.is_file());
    let cc_args = fs::read_to_string(dir.join("cc-args")).unwrap();
    assert!(
        cc_args.contains(archive.to_str().unwrap()),
        "cc args did not include explicit runtime archive: {cc_args}"
    );
    let mut expected = vec![archive.to_string_lossy().into_owned()];
    expected.extend(
        expected_runtime_libraries(host_runtime_target())
            .iter()
            .map(|library| format!("-l{library}")),
    );
    assert_args_in_order(
        &cc_args,
        &expected.iter().map(String::as_str).collect::<Vec<_>>(),
    );
}

#[cfg(unix)]
#[test]
fn workspace_runtime_uses_the_configured_cargo_target_dir() {
    let dir = temp_dir("yar-cli-custom-cargo-target");
    let cargo_target = dir.join("cargo-target");
    let cc = fake_cc(&dir);
    let output_path = dir.join("program");

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            output_path.to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("CARGO_TARGET_DIR", &cargo_target)
        .env_remove("YAR_RUNTIME_BUNDLE")
        .env_remove("YAR_RUNTIME_ARCHIVE")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let archive = cargo_target.join("release/libyar_runtime.a");
    assert!(archive.is_file(), "missing {}", archive.display());
    let cc_args = fs::read_to_string(dir.join("cc-args")).unwrap();
    assert!(
        cc_args.contains(archive.to_str().unwrap()),
        "cc args did not use configured target dir: {cc_args}"
    );
    fs::remove_dir_all(cargo_target).unwrap();
}

#[cfg(unix)]
#[test]
fn workspace_runtime_rejects_an_empty_cargo_target_dir() {
    let dir = temp_dir("yar-cli-empty-cargo-target");
    let cc = fake_cc(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("CARGO_TARGET_DIR", "")
        .env_remove("YAR_RUNTIME_BUNDLE")
        .env_remove("YAR_RUNTIME_ARCHIVE")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("CARGO_TARGET_DIR must not be empty"),
        "stderr: {stderr}"
    );
    assert!(!dir.join("cc-args").exists());
}

#[cfg(unix)]
#[test]
fn legacy_runtime_archive_configuration_is_rejected() {
    let dir = temp_dir("yar-cli-legacy-runtime-archive");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let cc = fake_cc(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .env("YAR_RUNTIME_ARCHIVE", &archive)
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("YAR_RUNTIME_ARCHIVE was replaced"),
        "stderr: {stderr}"
    );
    assert!(!dir.join("cc-args").exists());
}

#[cfg(unix)]
#[test]
fn invalid_explicit_runtime_bundle_does_not_fall_back() {
    let dir = temp_dir("yar-cli-invalid-runtime-bundle");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let manifest = fs::read_to_string(dir.join("yar-runtime.toml"))
        .unwrap()
        .replace(host_runtime_target(), "mismatched-target");
    fs::write(dir.join("yar-runtime.toml"), manifest).unwrap();
    let cc = fake_cc(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("selected target"), "stderr: {stderr}");
    assert!(!dir.join("cc-args").exists());
}

#[cfg(unix)]
#[test]
fn empty_explicit_runtime_bundle_does_not_fall_back() {
    let dir = temp_dir("yar-cli-empty-runtime-bundle");
    let cc = fake_cc(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("YAR_RUNTIME_BUNDLE", "")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("must point at"), "stderr: {stderr}");
    assert!(!dir.join("cc-args").exists());
}

#[cfg(unix)]
#[test]
fn build_timeout_terminates_the_compiler_process() {
    let dir = temp_dir("yar-cli-build-timeout");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let compiler = dir.join("slow-cc");
    write_executable(&compiler, "#!/bin/sh\nsleep 2\nexit 0\n");

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            dir.join("program").to_str().unwrap(),
        ])
        .env("CC", &compiler)
        .env("YAR_BUILD_TIMEOUT_SECS", "1")
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected build timeout");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("slow-cc"), "stderr: {stderr}");
    assert!(stderr.contains("timed out after 1s"), "stderr: {stderr}");
}

#[cfg(unix)]
#[test]
fn test_timeout_terminates_the_test_binary() {
    let dir = temp_dir("yar-cli-test-timeout");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let compiler = fake_program_cc(&dir, "test-cc", "sleep 2");

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["test", fixture("testdata/testing_basic").to_str().unwrap()])
        .env("YAR_CACHE", temp_dir("yar-cli-cache"))
        .env("CC", &compiler)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .env("YAR_TEST_TIMEOUT_SECS", "1")
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected test timeout");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("timed out after 1s"), "stderr: {stderr}");
}

#[cfg(unix)]
#[test]
fn run_program_has_no_default_timeout() {
    let dir = temp_dir("yar-cli-run-without-timeout");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let compiler = fake_program_cc(&dir, "run-cc", "sleep 6\nexit 0");

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["run", fixture("testdata/hello/main.yar").to_str().unwrap()])
        .env("CC", &compiler)
        .env("YAR_BUILD_TIMEOUT_SECS", "5")
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn invalid_build_timeout_fails_before_starting_the_compiler() {
    let dir = temp_dir("yar-cli-invalid-build-timeout");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let compiler = fake_cc(&dir);

    for value in ["0", "18446744073709551615"] {
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .args([
                "build",
                fixture("testdata/hello/main.yar").to_str().unwrap(),
                "-o",
                dir.join("program").to_str().unwrap(),
            ])
            .env("CC", &compiler)
            .env("YAR_BUILD_TIMEOUT_SECS", value)
            .env("YAR_RUNTIME_BUNDLE", &dir)
            .output()
            .unwrap();

        assert!(!output.status.success(), "timeout {value:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("YAR_BUILD_TIMEOUT_SECS must be a positive integer"),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert!(!dir.join("cc-args").exists());
}

#[cfg(unix)]
#[test]
fn missing_external_tools_are_named() {
    let dir = temp_dir("yar-cli-missing-tools");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, host_runtime_target());
    let missing_compiler = dir.join("missing-cc");

    let compiler_output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            dir.join("program").to_str().unwrap(),
        ])
        .env("CC", &missing_compiler)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .output()
        .unwrap();
    assert!(!compiler_output.status.success());
    let compiler_stderr = String::from_utf8_lossy(&compiler_output.stderr);
    assert!(
        compiler_stderr.contains("required executable") && compiler_stderr.contains("missing-cc"),
        "stderr: {compiler_stderr}"
    );

    let cargo_output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            dir.join("program").to_str().unwrap(),
        ])
        .env("PATH", "")
        .env_remove("YAR_RUNTIME_BUNDLE")
        .output()
        .unwrap();
    assert!(!cargo_output.status.success());
    let cargo_stderr = String::from_utf8_lossy(&cargo_output.stderr);
    assert!(
        cargo_stderr.contains("required executable") && cargo_stderr.contains("cargo"),
        "stderr: {cargo_stderr}"
    );

    let git_project = dir.join("git-project");
    fs::create_dir(&git_project).unwrap();
    let git_output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "dep", "https://example.com/dep.git", "--tag=v1"])
        .current_dir(&git_project)
        .env("PATH", "")
        .env("YAR_CACHE", dir.join("cache"))
        .output()
        .unwrap();
    assert!(!git_output.status.success());
    let git_stderr = String::from_utf8_lossy(&git_output.stderr);
    assert!(
        git_stderr.contains("required executable") && git_stderr.contains("git"),
        "stderr: {git_stderr}"
    );
}

#[cfg(unix)]
#[test]
fn git_timeout_applies_to_the_whole_dependency_operation() {
    let dir = temp_dir("yar-cli-git-timeout");
    let project = dir.join("project");
    let tools = dir.join("tools");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&tools).unwrap();
    write_executable(
        &tools.join("git"),
        r#"#!/bin/sh
set -eu
if [ "$1" = "clone" ]; then
  sleep 2
  for arg in "$@"; do destination="$arg"; done
  mkdir -p "$destination/.git"
  printf 'package dep\n' > "$destination/dep.yar"
  exit 0
fi
if [ "$1" = "-C" ] && [ "$3" = "rev-parse" ]; then
  sleep 9
  printf '1111111111111111111111111111111111111111\n'
  exit 0
fi
exit 1
"#,
    );
    let path = format!("{}:/bin:/usr/bin", tools.display());

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "dep", "https://example.com/dep.git", "--tag=v1"])
        .current_dir(&project)
        .env("PATH", path)
        .env("YAR_CACHE", dir.join("cache"))
        .env("YAR_GIT_TIMEOUT_SECS", "10")
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected git timeout");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("git rev-parse"), "stderr: {stderr}");
    assert!(stderr.contains("timed out after 10s"), "stderr: {stderr}");
}

#[cfg(unix)]
#[test]
fn fetch_preserves_interrupted_process_exit_status() {
    let dir = temp_dir("yar-cli-fetch-interrupt");
    let project = dir.join("project");
    let tools = dir.join("tools");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&tools).unwrap();
    fs::write(
        project.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
dep = { git = "https://example.com/dep.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        project.join("yar.lock"),
        write_lock_file(&[LockEntry {
            name: "dep".to_string(),
            git: "https://example.com/dep.git".to_string(),
            tag: "v1".to_string(),
            commit: "1".repeat(40),
            hash: format!("sha256:{}", "1".repeat(64)),
            ..LockEntry::default()
        }]),
    )
    .unwrap();
    write_executable(
        &tools.join("git"),
        "#!/bin/sh\n: > \"$(dirname \"$0\")/started\"\nsleep 30\n",
    );

    let path = format!("{}:/bin:/usr/bin", tools.display());
    let child = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("fetch")
        .current_dir(&project)
        .env("PATH", path)
        .env("YAR_CACHE", dir.join("cache"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    wait_for_file(&tools.join("started"));
    let signal = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(signal.success());
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(143),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn build_allows_cross_target_with_explicit_runtime_bundle() {
    let dir = temp_dir("yar-cli-cross-runtime-archive");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    let cc = fake_cc(&dir);
    let output_path = dir.join("program");
    let (target_os, target_arch, target_triple) = non_host_unix_target();
    write_runtime_bundle_manifest(&dir, target_triple);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            output_path.to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("PATH", &dir)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .env("YAR_OS", target_os)
        .env("YAR_ARCH", target_arch)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output_path.is_file());
    let cc_args = fs::read_to_string(dir.join("cc-args")).unwrap();
    assert!(
        cc_args.contains(&format!("--target={target_triple}")),
        "cc args did not include cross target: {cc_args}"
    );
    assert!(
        cc_args.contains(archive.to_str().unwrap()),
        "cc args did not include explicit runtime archive: {cc_args}"
    );
}

#[cfg(unix)]
#[test]
fn build_rejects_cross_target_without_explicit_runtime_bundle() {
    let dir = temp_dir("yar-cli-cross-missing-runtime-archive");
    let cc = fake_cc(&dir);
    let output_path = dir.join("program");
    let (target_os, target_arch, _target_triple) = non_host_unix_target();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            output_path.to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("PATH", &dir)
        .env_remove("YAR_RUNTIME_BUNDLE")
        .env("YAR_OS", target_os)
        .env("YAR_ARCH", target_arch)
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected cross build to fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("requires an installed") && stderr.contains("YAR_RUNTIME_BUNDLE"),
        "stderr did not explain runtime archive requirement: {stderr}"
    );
    assert!(!output_path.exists());
    assert!(!dir.join("cc-args").exists());
}

#[cfg(unix)]
#[test]
fn build_wasi_target_links_a_self_contained_module() {
    let dir = temp_dir("yar-cli-wasi-target");
    fs::write(dir.join("libyar_runtime.a"), b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, "wasm32-wasip1");
    let cc = fake_cc(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
        ])
        .current_dir(&dir)
        .env("CC", &cc)
        .env("PATH", &dir)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .env("YAR_OS", "wasi")
        .env("YAR_ARCH", "wasm")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.join("a.wasm").is_file());
    let cc_args = fs::read_to_string(dir.join("cc-args")).unwrap();
    for arg in ["--target=wasm32-wasip1", "-nostdlib", "-Wl,--stack-first"] {
        assert!(cc_args.contains(arg), "cc args have no {arg}: {cc_args}");
    }
}

#[cfg(unix)]
#[test]
fn build_windows_target_uses_gnu_triple_and_windows_link_flags() {
    let dir = temp_dir("yar-cli-windows-target");
    let archive = dir.join("libyar_runtime.a");
    fs::write(&archive, b"not a real archive").unwrap();
    write_runtime_bundle_manifest(&dir, "x86_64-pc-windows-gnu");
    let cc = fake_cc(&dir);
    let output_path = dir.join("program.exe");

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/hello/main.yar").to_str().unwrap(),
            "-o",
            output_path.to_str().unwrap(),
        ])
        .env("CC", &cc)
        .env("PATH", &dir)
        .env("YAR_RUNTIME_BUNDLE", &dir)
        .env("YAR_OS", "windows")
        .env("YAR_ARCH", "amd64")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output_path.is_file());
    let cc_args = fs::read_to_string(dir.join("cc-args")).unwrap();
    assert!(
        cc_args.contains("--target=x86_64-pc-windows-gnu"),
        "cc args did not use the release-compatible GNU Windows target: {cc_args}"
    );
    assert!(
        cc_args.contains("-lws2_32"),
        "cc args did not link Winsock for Windows target: {cc_args}"
    );
    assert!(
        !cc_args.contains("-pthread"),
        "cc args should not include POSIX pthread for Windows target: {cc_args}"
    );
    assert_args_in_order(
        &cc_args,
        &[
            archive.to_str().unwrap(),
            "-lkernel32",
            "-lntdll",
            "-luserenv",
            "-lws2_32",
            "-ldbghelp",
            "-lsynchronization",
        ],
    );
}

#[cfg(unix)]
#[test]
fn build_process_env_fixture_runs_with_rust_runtime() {
    let dir = temp_dir("yar-cli-process-env");
    let capture_script = dir.join("capture.sh");
    let inherit_script = dir.join("inherit.sh");
    let timeout_script = dir.join("timeout.sh");
    let limit_script = dir.join("limit.sh");
    let cancel_script = dir.join("cancel.sh");
    write_executable(
        &capture_script,
        "#!/bin/sh\nprintf 'captured stdout\\n'\nprintf 'captured stderr\\n' >&2\nexit 7\n",
    );
    write_executable(
        &inherit_script,
        "#!/bin/sh\nprintf 'inherit stdout\\n'\nprintf 'inherit stderr\\n' >&2\nexit 3\n",
    );
    write_executable(&timeout_script, "#!/bin/sh\nsleep 1\n");
    write_executable(&limit_script, "#!/bin/sh\nprintf 'four'\n");
    write_executable(&cancel_script, "#!/bin/sh\nsleep 1\n");
    let runtime_bundle = build_runtime_bundle(&dir);

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("run")
        .arg(fixture("testdata/stdlib_process_env/main.yar"))
        .arg("--")
        .arg(&capture_script)
        .arg(&inherit_script)
        .arg(&timeout_script)
        .arg(&limit_script)
        .arg(&cancel_script)
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .env("YAR_MEMORY_CHECK", "1")
        .env("YAR_PROCESS_ENV_TEST", "env ok")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for expected in [
        "stdio stderr\n",
        "inherit stdout\n",
        "inherit stderr\n",
        "process_env ok\n",
    ] {
        assert!(
            combined.contains(expected),
            "expected {expected:?} in output {combined:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn build_net_fixture_runs_with_rust_runtime() {
    let dir = temp_dir("yar-cli-net");
    let runtime_bundle = build_runtime_bundle(&dir);
    let program = dir.join("net");

    let build = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            fixture("testdata/stdlib_net/main.yar").to_str().unwrap(),
            "-o",
            program.to_str().unwrap(),
        ])
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();

    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let output = Command::new(&program).output().unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "net ok\n");
}

#[cfg(unix)]
#[test]
fn http_server_enforces_framing_limits_and_fixed_deadlines() {
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let dir = temp_dir("yar-cli-http-adversarial");
    let runtime_bundle = build_runtime_bundle(&dir);
    let source = dir.join("main.yar");
    let program = dir.join("http-server");
    fs::write(
        &source,
        r#"package main

import "std/conv"
import "std/http"
import "std/net"
import "std/env"
import "std/strings"

fn handle(req http.Request) !http.Response {
    if req.target == "/invalid-response" {
        response := http.text(200, "unsafe")?
        return response.with_header("x-test", "safe\r\ninjected: yes")
    }
    if req.target == "/head" {
        return http.text(200, "hidden")
    }
    if strings.has_suffix(req.target, "/host") {
        return http.text(200, req.header("host")?)
    }
    if req.target == "/no-content" {
        return http.response(204, "")
    }
    if req.target == "/reset-content" {
        return http.response(205, "")
    }
    if req.target == "/not-modified" {
        return http.response(304, "")
    }
    if req.target == "/invalid-reset" {
        return http.response(205, "invalid")
    }
    if req.target == "/large-response-head" {
        response := http.text(200, "too many headers")?
        for i := 0; i < 100; i += 1 {
            response = response.add_header("x-field-" + to_str(i), "0123456789abcdef")?
        }
        return response
    }
    response := http.text(200, req.body)?
    response = response.with_header("x-method", req.method)?
    response = response.add_header("set-cookie", "first=1")?
    return response.add_header("set-cookie", "second=2")
}

fn main() !i32 needs { env.Read, net.Listen } {
    args := env.Read.args()
    if len(args) != 3 {
        return 2
    }
    port := conv.to_i32(strings.parse_i64(args[1])?)
    exchanges := conv.to_i32(strings.parse_i64(args[2])?)
    server := http.listen(
        net.Addr{host: "127.0.0.1", port: port},
        http.limits(1024, 16, 150, 1000)?,
    )?

    for i := 0; i < exchanges; i += 1 {
        connection := server.accept()?
        connection.serve(fn(req http.Request) !http.Response {
            return handle(req)
        }) or |err| {
        }
    }
    server.close()?
    print("http adversarial ok\n")
    return 0
}
"#,
    )
    .unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            source.to_str().unwrap(),
            "-o",
            program.to_str().unwrap(),
        ])
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let expected_connections = 38;
    let child = Command::new(&program)
        .arg(port.to_string())
        .arg(expected_connections.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = TestChild::new(child);

    let response = http_exchange(
        port,
        &[
            b"POST /ok HTTP/1.1\r\nHost: local",
            b"host\r\nContent-Length: 5\r\n\r\nhe",
            b"llo",
        ],
        Duration::from_millis(15),
    );
    assert!(response.starts_with("HTTP/1.1 200 \r\n"), "{response:?}");
    assert!(response.ends_with("\r\n\r\nhello"), "{response:?}");
    assert_eq!(response.matches("set-cookie:").count(), 2, "{response:?}");

    let response = http_exchange(
        port,
        &[b"POST /chunk HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n4;part=one\r\nWiki\r\n5 ; part=\"two\"\r\npedia\r\n0\r\nX-Done: yes\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.ends_with("\r\n\r\nWikipedia"), "{response:?}");

    for (request, status) in [
        (
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n",
            400,
        ),
        (
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\nx",
            400,
        ),
        ("GET / HTTP/1.1\r\n\r\n", 400),
        ("GET / HTTP/1.1\r\nHost: first\r\nHost: second\r\n\r\n", 400),
        ("GET / HTTP/1.1\r\nHost: bad host\r\n\r\n", 400),
        ("GET / HTTP/1.1\r\nHost: [::::]\r\n\r\n", 400),
        ("GET / HTTP/1.1\r\nHost: [1.2.3.4::]\r\n\r\n", 400),
        (
            "GET / HTTP/1.1\r\nHost: localhost\r\n folded: value\r\n\r\n",
            400,
        ),
        (
            "POST / HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: gzip\r\n\r\n",
            501,
        ),
        (
            "POST / HTTP/1.1\r\nHost: localhost\r\nExpect: something-else\r\nContent-Length: 0\r\n\r\n",
            417,
        ),
        ("GET / HTTP/1.0\r\nHost: localhost\r\n\r\n", 505),
        ("GET / GARBAGE\r\nHost: localhost\r\n\r\n", 400),
        ("GET * HTTP/1.1\r\nHost: localhost\r\n\r\n", 400),
        ("GET /bad#fragment HTTP/1.1\r\nHost: localhost\r\n\r\n", 400),
        (
            "POST / HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n4;=bad\r\ntest\r\n0\r\n\r\n",
            400,
        ),
        (
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 17\r\n\r\n",
            413,
        ),
        (
            "CONNECT localhost:80 HTTP/1.1\r\nHost: localhost\r\n\r\n",
            501,
        ),
    ] {
        let response = http_exchange(port, &[request.as_bytes()], Duration::ZERO);
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status} \r\n")),
            "request: {request:?}\nresponse: {response:?}"
        );
    }

    let exact_head_prefix = "GET / HTTP/1.1\r\nHost: localhost\r\nX-Pad: ";
    let exact_head_suffix = "\r\n\r\n";
    let exact_head = format!(
        "{exact_head_prefix}{}{exact_head_suffix}",
        "x".repeat(1024 - exact_head_prefix.len() - exact_head_suffix.len())
    );
    assert_eq!(exact_head.len(), 1024);
    let response = http_exchange(port, &[exact_head.as_bytes()], Duration::ZERO);
    assert!(response.starts_with("HTTP/1.1 200 \r\n"), "{response:?}");

    let oversized = format!(
        "GET / HTTP/1.1\r\nHost: localhost\r\nX-Large: {}\r\n\r\n",
        "x".repeat(1024)
    );
    let response = http_exchange(port, &[oversized.as_bytes()], Duration::ZERO);
    assert!(response.starts_with("HTTP/1.1 431 \r\n"), "{response:?}");

    let long_target = format!("GET /{}", "x".repeat(1024));
    let response = http_exchange(port, &[long_target.as_bytes()], Duration::ZERO);
    assert!(response.starts_with("HTTP/1.1 414 \r\n"), "{response:?}");

    let response = http_exchange(
        port,
        &[b"POST /exact HTTP/1.1\r\nHost: localhost\r\nContent-Length: 16\r\n\r\n0123456789abcdef"],
        Duration::ZERO,
    );
    assert!(
        response.ends_with("\r\n\r\n0123456789abcdef"),
        "{response:?}"
    );

    let response = http_exchange(
        port,
        &[b"POST /binary HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\n\r\na\0b"],
        Duration::ZERO,
    );
    assert!(
        response.as_bytes().ends_with(b"\r\n\r\na\0b"),
        "{response:?}"
    );

    let response = http_exchange(
        port,
        &[b"OPTIONS * HTTP/1.1\r\nHost: localhost\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.starts_with("HTTP/1.1 200 \r\n"), "{response:?}");

    let response = http_exchange(
        port,
        &[b"GET http://target.example/host HTTP/1.1\r\nHost: attacker.example\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.ends_with("\r\n\r\ntarget.example"), "{response:?}");

    let response = http_exchange(
        port,
        &[b"GET http://[::1]:8080/host HTTP/1.1\r\nHost: ignored.example\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.ends_with("\r\n\r\n[::1]:8080"), "{response:?}");

    let mut expect = connect_http(port);
    expect
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    expect
        .write_all(b"POST /expect HTTP/1.1\r\nHost: localhost\r\nExpect: 100-continue\r\nContent-Length: 5\r\n\r\n")
        .unwrap();
    assert_eq!(read_http_head(&mut expect), "HTTP/1.1 100 Continue\r\n\r\n");
    expect.write_all(b"hello").unwrap();
    expect.shutdown(Shutdown::Write).unwrap();
    let mut final_response = String::new();
    expect.read_to_string(&mut final_response).unwrap();
    assert!(
        final_response.ends_with("\r\n\r\nhello"),
        "{final_response:?}"
    );

    let response = http_exchange(
        port,
        &[b"HEAD /head HTTP/1.1\r\nHost: localhost\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.contains("content-length: 6\r\n"), "{response:?}");
    assert!(response.ends_with("\r\n\r\n"), "{response:?}");

    for (path, status, content_length) in [
        ("/no-content", 204, None),
        ("/reset-content", 205, Some(0)),
        ("/not-modified", 304, None),
    ] {
        let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let response = http_exchange(port, &[request.as_bytes()], Duration::ZERO);
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status} \r\n")),
            "{response:?}"
        );
        match content_length {
            Some(length) => assert!(
                response.contains(&format!("content-length: {length}\r\n")),
                "{response:?}"
            ),
            None => assert!(!response.contains("content-length:"), "{response:?}"),
        }
        assert!(response.ends_with("\r\n\r\n"), "{response:?}");
    }

    let response = http_exchange(
        port,
        &[b"GET /invalid-reset HTTP/1.1\r\nHost: localhost\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.starts_with("HTTP/1.1 500 \r\n"), "{response:?}");
    assert!(response.contains("content-length: 0\r\n"), "{response:?}");

    let response = http_exchange(
        port,
        &[b"GET /large-response-head HTTP/1.1\r\nHost: localhost\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.starts_with("HTTP/1.1 500 \r\n"), "{response:?}");
    assert!(response.contains("content-length: 0\r\n"), "{response:?}");
    assert!(response.ends_with("\r\n\r\n"), "{response:?}");

    let response = http_exchange(
        port,
        &[b"GET /invalid-response HTTP/1.1\r\nHost: localhost\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.starts_with("HTTP/1.1 500 \r\n"), "{response:?}");
    assert!(!response.contains("injected: yes"), "{response:?}");
    assert!(response.contains("content-length: 0\r\n"), "{response:?}");

    let response = http_exchange(
        port,
        &[b"HEAD /invalid-response HTTP/1.1\r\nHost: localhost\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.starts_with("HTTP/1.1 500 \r\n"), "{response:?}");
    assert!(response.contains("content-length: 0\r\n"), "{response:?}");
    assert!(response.ends_with("\r\n\r\n"), "{response:?}");

    let response = http_exchange(
        port,
        &[b"GET /first HTTP/1.1\r\nHost: localhost\r\n\r\nGET /second HTTP/1.1\r\nHost: localhost\r\n\r\n"],
        Duration::ZERO,
    );
    assert!(response.starts_with("HTTP/1.1 200 \r\n"), "{response:?}");
    assert_eq!(response.matches("HTTP/1.1").count(), 1, "{response:?}");

    let started = Instant::now();
    let mut slow = connect_http(port);
    slow.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    for byte in [b"G", b"E", b"T", b" "] {
        if slow.write_all(byte).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    let _ = slow.shutdown(Shutdown::Write);
    let mut closed = Vec::new();
    if let Err(err) = slow.read_to_end(&mut closed) {
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset);
    }
    assert!(
        started.elapsed() < Duration::from_millis(700),
        "fixed request deadline reset between reads"
    );
    assert!(
        closed.is_empty(),
        "timeout unexpectedly produced a response"
    );

    let output = child.wait_with_output(Duration::from_secs(5));
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "http adversarial ok\n"
    );
}

#[cfg(unix)]
#[test]
fn todo_api_example_serves_json_crud_over_http() {
    use std::net::TcpListener;
    use std::process::Stdio;
    use std::time::Duration;

    let dir = temp_dir("yar-cli-todo-api");
    let runtime_bundle = build_runtime_bundle(&dir);
    let program = dir.join("todo-api");
    let build = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "build",
            repo_root()
                .join("examples/todo_api/main.yar")
                .to_str()
                .unwrap(),
            "-o",
            program.to_str().unwrap(),
        ])
        .env("YAR_RUNTIME_BUNDLE", &runtime_bundle)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let child = Command::new(&program)
        .env("PORT", port.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _child = TestChild::new(child);

    let exchange = |method: &str, path: &str, body: &str| {
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        http_exchange(port, &[request.as_bytes()], Duration::ZERO)
    };
    let expect = |method: &str, path: &str, body: &str, status: &str, response_body: &str| {
        let response = exchange(method, path, body);
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status} \r\n")),
            "{method} {path}: {response:?}"
        );
        assert!(
            response.ends_with(&format!("\r\n\r\n{response_body}")),
            "{method} {path}: {response:?}"
        );
    };

    expect("GET", "/todos", "", "200", "[]");
    expect(
        "POST",
        "/todos",
        r#"{"title":"write docs"}"#,
        "201",
        r#"{"id":1,"title":"write docs","done":false}"#,
    );
    expect(
        "POST",
        "/todos",
        r#"{"title":"ship é"}"#,
        "201",
        "{\"id\":2,\"title\":\"ship \u{e9}\",\"done\":false}",
    );
    expect(
        "POST",
        "/todos",
        r#"{"name":"x"}"#,
        "400",
        r#"{"error":"body must be {\"title\": \"...\"}"}"#,
    );
    expect(
        "PATCH",
        "/todos/1",
        r#"{"done":true}"#,
        "200",
        r#"{"id":1,"title":"write docs","done":true}"#,
    );
    expect("DELETE", "/todos/2", "", "204", "");
    expect(
        "DELETE",
        "/todos/2",
        "",
        "404",
        r#"{"error":"todo not found"}"#,
    );
    expect(
        "GET",
        "/todos",
        "",
        "200",
        r#"[{"id":1,"title":"write docs","done":true}]"#,
    );
    expect("GET", "/todos/abc", "", "400", r#"{"error":"invalid id"}"#);
    expect("GET", "/missing", "", "404", "");

    let not_allowed = exchange("PUT", "/todos", "");
    assert!(
        not_allowed.starts_with("HTTP/1.1 405 \r\n")
            && not_allowed.contains("\r\nallow: GET, HEAD, POST\r\n"),
        "{not_allowed:?}"
    );
}

#[test]
fn http_opaque_values_cannot_be_fabricated_outside_the_package() {
    let dir = temp_dir("yar-cli-http-private-values");
    let source = dir.join("main.yar");
    fs::write(
        &source,
        r#"package main

import "std/http"

fn main() i32 {
    limits := http.Limits{}
    response := http.Response{}
    server := http.Server{}
    connection := http.Connection{}
    return 0
}
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", source.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    for type_name in [
        "http.Limits",
        "http.Response",
        "http.Server",
        "http.Connection",
    ] {
        assert!(
            stderr.contains(&format!(
                "struct literal for {type_name:?} is not allowed outside package \"http\" because it has package-private fields"
            )),
            "stderr: {stderr}"
        );
    }
}

#[test]
fn time_domains_cannot_be_mixed_or_forged() {
    let dir = temp_dir("yar-cli-time-domains");
    let source = dir.join("main.yar");
    fs::write(
        &source,
        r#"package main

import "std/time"

fn main() !i32 needs { time.Clock } {
    start := time.Clock.instant()
    stamp := time.Clock.now()?
    time.Clock.sleep(stamp)?
    span := time.instant_difference(start, stamp)?
    forged := time.Timestamp{}
    var zero time.Duration
    return 0
}
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", source.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    for message in [
        "argument 1 to \"sleep\" must be time.Duration, got time.Timestamp",
        "argument 2 to \"time.instant_difference\" must be time.Instant, got time.Timestamp",
        "struct literal for \"time.Timestamp\" is not allowed outside package \"time\" because it has package-private fields",
        "local \"zero\" requires an initializer because type \"time.Duration\" has no accessible zero value",
    ] {
        assert!(stderr.contains(message), "stderr: {stderr}");
    }
}

#[test]
fn test_runs_passing_tests() {
    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["test", fixture("testdata/testing_basic").to_str().unwrap()])
        .env("YAR_CACHE", temp_dir("yar-cli-cache"))
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("PASS: test_add"));
    assert!(stdout.contains("5 passed, 0 failed"));
}

fn yar_in(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(args)
        .current_dir(dir)
        .env("YAR_CACHE", temp_dir("yar-cli-cache"))
        .output()
        .unwrap()
}

#[test]
fn test_skips_passed_tests_until_code_that_they_reach_changes() {
    let dir = temp_dir("yar-cli-test-cache");
    let cache = dir.join("cache");
    let project = dir.join("project");
    fs::create_dir(&project).unwrap();
    let source = r#"package main

import "std/fs"

fn double(n i32) i32 { return n * 2 }
fn triple(n i32) i32 { return n * 3 }
fn main() i32 { return 0 }

test "double" { assert double(2) == 4 }
test "triple" (n i32) { assert triple(n) == n + n + n }
test "disk" needs { fs.Read } { assert len(fs.Read.read_dir(".")?) >= 0 }
test "both" { assert double(triple(1)) == 6 }
"#;
    let test = |source: &str, args: &[&str], code: i32, summary: &str| {
        fs::write(project.join("main.yar"), source).unwrap();
        let output = run_yar(&project, &cache, args);
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(code), "{stdout}{stderr}");
        assert!(stderr.is_empty(), "{stderr}");
        assert!(stdout.contains(summary), "{stdout}");
        ["double", "triple", "disk", "both"]
            .into_iter()
            .filter(|name| stdout.contains(&format!("PASS: {name} (cached)\n")))
            .collect::<Vec<_>>()
    };

    let passed = "4 passed, 0 failed";
    let none: [&str; 0] = [];
    let pure = ["double", "triple", "both"];
    assert_eq!(test(source, &["test"], 0, passed), none);
    assert_eq!(test(source, &["test"], 0, passed), pure);
    assert_eq!(test(source, &["test", "--fresh"], 0, passed), none);

    let moved = source.replace(
        "fn double",
        "\n\nfn unused() str { return \"new\" }\nfn double",
    );
    assert_eq!(test(&moved, &["test"], 0, passed), pure);

    let rewritten = moved.replace("n * 3", "n + n * 2");
    assert_eq!(test(&rewritten, &["test"], 0, passed), ["double"]);

    let broken = rewritten.replace("n * 2 }\nfn triple", "n * 5 }\nfn triple");
    let failed = "2 passed, 2 failed";
    assert_eq!(test(&broken, &["test"], 1, failed), ["triple"]);
    assert_eq!(test(&broken, &["test"], 1, failed), ["triple"]);

    let no_disk = source.replace(
        "test \"disk\" needs { fs.Read } { assert len(fs.Read.read_dir(\".\")?) >= 0 }\n",
        "",
    );
    let no_disk = no_disk.replace("import \"std/fs\"\n", "");
    let passed = "3 passed, 0 failed";
    test(&no_disk, &["test"], 0, passed);
    assert_eq!(test(&no_disk, &["test"], 0, passed), pure);
}

#[test]
fn test_runs_when_saved_results_cannot_be_used() {
    let dir = temp_dir("yar-cli-test-cache-unusable");
    let cache = dir.join("cache");
    fs::write(&cache, "a file").unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n\ntest \"one\" { assert 1 + 1 == 2 }\n",
    )
    .unwrap();

    let output = run_yar(&dir, &cache, &["test"]);

    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("PASS: one\n"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("saved test results"));
}

struct Editor {
    server: std::process::Child,
    output: BufReader<std::process::ChildStdout>,
    diagnostics: BTreeMap<String, Vec<String>>,
}

impl Editor {
    fn start() -> Self {
        let mut server = Command::new(env!("CARGO_BIN_EXE_yar"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(server.stdout.take().unwrap());
        let mut editor = Self {
            server,
            output,
            diagnostics: BTreeMap::new(),
        };
        editor.request("initialize", json!({}));
        editor
    }

    fn send(&mut self, message: Value) {
        let body = message.to_string();
        let input = self.server.stdin.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}));
        loop {
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert_ne!(
                    self.output.read_line(&mut line).unwrap(),
                    0,
                    "server stopped"
                );
                match line.trim_end().strip_prefix("Content-Length: ") {
                    Some(value) => length = value.parse().unwrap(),
                    None => break,
                }
            }
            let mut body = vec![0; length];
            self.output.read_exact(&mut body).unwrap();
            let message: Value = serde_json::from_slice(&body).unwrap();
            if message.get("id").is_some() {
                return message;
            }
            let uri = message["params"]["uri"].as_str().unwrap().to_string();
            let found = message["params"]["diagnostics"].as_array().unwrap();
            let messages = found
                .iter()
                .map(|found| found["message"].as_str().unwrap().to_string())
                .collect();
            self.diagnostics.insert(uri, messages);
        }
    }

    /// Sends a request for the place just after `before` in the text.
    fn ask(&mut self, method: &str, uri: &str, text: &str, before: &str) -> Value {
        let end = text.find(before).unwrap() + before.len();
        let line_start = text[..end].rfind('\n').map_or(0, |at| at + 1);
        let params = json!({
            "textDocument": {"uri": uri},
            "position": {
                "line": text[..end].matches('\n').count(),
                "character": text[line_start..end].encode_utf16().count(),
            },
        });
        self.request(&format!("textDocument/{method}"), params)["result"].take()
    }
}

#[test]
fn lsp_answers_an_editor_while_the_code_is_broken() {
    let dir = fs::canonicalize(temp_dir("yar-cli-lsp")).unwrap();
    fs::create_dir(dir.join("geo")).unwrap();
    fs::write(dir.join("yar.toml"), "[package]\nname = \"app\"\n").unwrap();
    let geo = "package geo\n\n// Point is a place.\npub struct Point {\n    pub x i32\n    hidden i32\n}\n\npub fn (p Point) add(dx i32) Point {\n    return Point{x: p.x + dx, hidden: 0}\n}\n\npub fn origin() Point { return Point{x: 0, hidden: 0} }\n";
    fs::write(dir.join("geo/geo.yar"), geo).unwrap();
    let saved = "package main\n";
    fs::write(dir.join("main.yar"), saved).unwrap();
    let uri = format!("file://{}/main.yar", dir.display());
    let geo_uri = format!("file://{}/geo/geo.yar", dir.display());
    let text = "package main\n\nimport \"geo\"\n\nfn main() i32 {\n    start := geo.origin()\n    print(\"𝒳é\" + to_str(start.x))\n    return start.add(3).x\n}\n";

    let mut editor = Editor::start();
    editor.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "yar", "version": 1, "text": text}}),
    );

    let hover = editor.ask("hover", &uri, text, "+ to_str(start.x");
    assert_eq!(hover["contents"]["value"], "```yar\nx i32\n```\n");
    let hover = editor.ask("hover", &uri, text, "to_str(sta");
    assert_eq!(hover["contents"]["value"], "```yar\nstart geo.Point\n```\n");
    assert_eq!(editor.ask("hover", &uri, text, "retur"), Value::Null);
    let definition = editor.ask("definition", &uri, text, "start.ad");
    assert_eq!(definition["uri"], json!(geo_uri));
    assert_eq!(
        definition["range"],
        json!({"start": {"line": 8, "character": 17}, "end": {"line": 8, "character": 20}})
    );
    let references = editor.ask("references", &uri, text, "    sta");
    let lines = references.as_array().unwrap().iter();
    let lines = lines.map(|found| &found["range"]["start"]["line"]);
    assert_eq!(lines.collect::<Vec<_>>(), [5, 6, 7]);
    assert_eq!(editor.diagnostics[&uri], [""; 0]);

    let broken = text.replace("start.add(3).x", "start.\n    if");
    editor.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": broken}]}),
    );
    let completion = editor.ask("completion", &uri, &broken, "return start.");
    let names = completion.as_array().unwrap().iter();
    let names = names.map(|item| item["label"].as_str().unwrap());
    assert_eq!(names.collect::<Vec<_>>(), ["add", "x"]);
    editor.ask("hover", &uri, &broken, "start");
    assert!(!editor.diagnostics[&uri].is_empty());
    assert_eq!(fs::read_to_string(dir.join("main.yar")).unwrap(), saved);

    let unknown = editor.request("textDocument/unknown", json!({}));
    assert_eq!(unknown["error"]["code"], -32601);
    editor.request("shutdown", Value::Null);
    editor.notify("exit", Value::Null);
    assert!(editor.server.wait().unwrap().success());
}

#[test]
fn test_blocks_pass_with_generated_inputs() {
    for (dir, summary) in [
        ("testdata/test_blocks", "5 passed, 0 failed"),
        ("testdata/verify", "7 passed, 0 failed"),
        ("testdata/stdlib_sql", "13 passed, 0 failed"),
        ("testdata/simulated_clock", "8 passed, 0 failed"),
        ("testdata/derive_cli", "6 passed, 0 failed"),
        ("testdata/bit_operators", "6 passed, 0 failed"),
        ("testdata/derive_http", "5 passed, 0 failed"),
        ("testdata/derive_json", "3 passed, 0 failed"),
        ("testdata/stdlib_crypto", "11 passed, 0 failed"),
    ] {
        let output = yar_in(&fixture(dir), &["test"]);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains(summary),
            "{dir}: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn a_server_speaks_https_to_a_client_that_trusts_it() {
    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("test")
        .current_dir(fixture("testdata/stdlib_http_tls"))
        .env("YAR_CACHE", temp_dir("yar-cli-cache"))
        .env(
            "SSL_CERT_FILE",
            fixture("crates/yar-runtime/testdata/tls_test_ca.pem"),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("8 passed, 0 failed"),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_blocks_report_operands_and_minimal_counterexamples() {
    let output = yar_in(&fixture("testdata/test_blocks_fail"), &["test"]);

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "FAIL: shows \"both\" ${sides}\n    main.yar:35: assertion failed: left + \"!\" == right\n      left:  a!\n      right: b\n",
        "FAIL: unexpected error\n    unexpected error: error.Broken\n",
        "assertion failed: node == nil\n      left:  <*main.Node>\n",
        "shrunk to:\n      rows = 1\n",
        "shrunk to:\n      items = [0, -1]\n",
        "shrunk to:\n      value = 5000000000\n",
        "shrunk to:\n      text = \"\\\"\"\n      unrelated = 0\n",
        "assertion failed: text == \"a  c\"\n      left:  a  b\n",
        "0 passed, 8 failed",
    ] {
        assert!(stdout.contains(expected), "missing {expected:?}: {stdout}");
    }
}

#[test]
fn check_loads_the_files_and_imports_that_tests_use() {
    let dir = temp_dir("yar-cli-check-test-files");
    fs::write(
        dir.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n\ntest \"gen\" (gen *testing.Gen) { assert gen.range_i32(\"a\", 0, 3) < 4 }\n",
    )
    .unwrap();
    assert!(yar_in(&dir, &["check"]).status.success());

    fs::write(
        dir.join("main_test.yar"),
        "package main\n\ntest \"broken\" { assert missing() }\n",
    )
    .unwrap();
    let output = yar_in(&dir, &["check"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("main_test.yar:3:"), "stderr: {stderr}");
}

#[test]
fn check_covers_test_blocks_that_builds_omit() {
    let dir = temp_dir("yar-cli-check-test-blocks");
    fs::write(
        dir.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n\ntest \"broken\" { assert missing() }\n",
    )
    .unwrap();

    let check = yar_in(&dir, &["check"]);
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("main.yar:5:24"));
    assert!(yar_in(&dir, &["run"]).status.success());
}

#[test]
fn race_returns_the_first_result_and_cancels_the_others() {
    let start = std::time::Instant::now();
    let output = yar_in(&fixture("testdata/race"), &["run"]);

    assert!(output.status.success());
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "primary error.Canceled\nwinner replica\n",
        "stuck error.Closed\n",
        "inner error.Canceled\n",
        "late error.Timeout fast true\n",
        "accept error.Timeout\n",
    ] {
        assert!(stdout.contains(expected), "missing {expected:?}: {stdout}");
    }
}

#[test]
fn a_task_ends_with_the_value_that_owns_it() {
    let output = yar_in(&fixture("testdata/tasks_owned"), &["run"]);

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "-- scope\nfirst started\nsecond started\nfirst and second\nsecond canceled\n\
         first canceled\n\
         -- error\nearly started\nfailed\nearly canceled\n\
         -- assignment\nold started\nnew started\nold canceled\n\
         -- clone\nnew copied\nnew canceled\nreplaced\n\
         -- collection\nsame started\nsame started\nsame started\nsame canceled\n\
         same canceled\nsame canceled\n\
         -- interface and closure\nnamed started\nnamed\ncaptured started\ncaptured\n\
         captured canceled\nnamed canceled\n\
         -- buffered values\nwrote 5 lines\n\
         -- service\nticked\n\
         -- other tasks\nshared started\nshared canceled\n"
    );
}

#[test]
fn a_task_that_owns_itself_stops_the_program() {
    let dir = temp_dir("yar-cli-task-owns-itself");
    fs::write(
        dir.join("main.yar"),
        "package main\n\nfn wait(own chan[task], done chan[bool]) void {\n    \
         if true {\n        self := chan_recv(own) or |err| {\n            return\n        }\n    }\n    \
         chan_close(done)\n}\n\nfn main() i32 {\n    own := chan_new[task](1)\n    \
         done := chan_new[bool](1)\n    chan_send(own, spawn wait(own, done)) or |err| {}\n    \
         chan_recv(done) or |err| {\n        return 0\n    }\n    return 0\n}\n",
    )
    .unwrap();

    assert!(yar_in(&dir, &["check"]).status.success());
    let output = yar_in(&dir, &["run"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

#[test]
fn new_creates_a_project_that_passes_its_tests_and_runs() {
    let dir = temp_dir("yar-cli-new");

    let created = yar_in(&dir, &["new", "nested/hello"]);
    assert!(created.status.success());
    let project = dir.join("nested/hello");
    assert!(
        fs::read_to_string(project.join("yar.toml"))
            .unwrap()
            .contains("name = \"hello\"")
    );
    for file in [
        "AGENTS.md",
        ".agents/skills/yar/SKILL.md",
        ".claude/skills/yar/SKILL.md",
    ] {
        let text = fs::read_to_string(project.join(file)).unwrap();
        assert!(text.contains("`yar docs`"), "{file}: {text}");
    }
    assert_eq!(
        fs::read_to_string(project.join("CLAUDE.md")).unwrap(),
        "@AGENTS.md\n"
    );

    let tested = yar_in(&project, &["test"]);
    assert!(tested.status.success());
    assert!(String::from_utf8_lossy(&tested.stdout).contains("2 passed, 0 failed"));
    let ran = yar_in(&project, &["run"]);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "hello, world\n");

    let source = project.join("main.yar");
    fs::write(&source, "edited").unwrap();
    let repeated = yar_in(&dir, &["new", "nested/hello"]);
    assert!(!repeated.status.success());
    assert!(String::from_utf8_lossy(&repeated.stderr).contains("already exists"));
    assert_eq!(fs::read_to_string(source).unwrap(), "edited");
}

#[test]
fn test_reports_failing_tests() {
    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["test", fixture("testdata/testing_fail").to_str().unwrap()])
        .env("YAR_CACHE", temp_dir("yar-cli-cache"))
        .output()
        .unwrap();

    assert!(!output.status.success(), "expected failing test command");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("FAIL: test_wrong_sum"));
    assert!(stdout.contains("got 4, want 5"));
    assert!(stdout.contains("PASS: test_pass"));
    assert!(stdout.contains("1 passed, 2 failed"));
}

#[test]
fn test_reports_malformed_test_declarations_before_building() {
    let dir = temp_dir("yar-cli-malformed-test");
    fs::write(
        dir.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main_test.yar"),
        r#"package main

import "std/testing"

fn test_bad() void { return }
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["test", dir.to_str().unwrap()])
        .env("YAR_CACHE", temp_dir("yar-cli-cache"))
        .env("YAR_CC", dir.join("compiler-must-not-run"))
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("main_test.yar:5:4:"), "stderr: {stderr}");
    assert!(
        stderr.contains("test function \"test_bad\" must have exactly one parameter"),
        "stderr: {stderr}"
    );
    assert!(
        !stderr.contains("compiler-must-not-run"),
        "stderr: {stderr}"
    );
}

#[test]
fn init_creates_manifest() {
    let dir = temp_dir("yar-cli-init");
    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("init")
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "created yar.toml\ncreated AGENTS.md\ncreated CLAUDE.md\ncreated .agents/skills/yar/SKILL.md\ncreated .claude/skills/yar/SKILL.md\n"
    );
    let content = fs::read_to_string(dir.join("yar.toml")).unwrap();
    let manifest = parse_manifest(&content).unwrap();
    assert!(!manifest.package.name.is_empty());
    assert!(manifest.dependencies.is_empty());
}

#[test]
fn init_keeps_agent_instructions_that_exist() {
    let dir = temp_dir("yar-cli-init-agents");
    fs::write(dir.join("AGENTS.md"), "mine").unwrap();
    let output = yar_in(&dir, &["init"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("AGENTS.md exists"));
    assert_eq!(fs::read_to_string(dir.join("AGENTS.md")).unwrap(), "mine");
    assert!(dir.join(".claude/skills/yar/SKILL.md").is_file());
}

#[test]
fn init_ignores_ancestor_discovery_and_supports_an_explicit_target() {
    let dir = temp_dir("yar-cli-init-project-selection");
    let parent = dir.join("parent");
    let child = parent.join("child");
    let explicit = dir.join("explicit_project");
    fs::create_dir_all(&child).unwrap();
    fs::create_dir_all(&explicit).unwrap();
    fs::write(parent.join("yar.toml"), "[package]\nname = \"parent\"\n").unwrap();

    let nested = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("init")
        .current_dir(&child)
        .output()
        .unwrap();
    assert!(
        nested.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&nested.stderr)
    );
    assert!(child.join("yar.toml").is_file());

    let explicit_manifest = explicit.join("yar.toml");
    let selected = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "--manifest-path",
            explicit_manifest.to_str().unwrap(),
            "init",
        ])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        selected.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&selected.stderr)
    );
    let manifest = parse_manifest(&fs::read_to_string(&explicit_manifest).unwrap()).unwrap();
    assert_eq!(manifest.package.name, "explicit_project");
}

#[test]
fn nested_dependency_commands_mutate_the_nearest_ancestor_project() {
    let root = temp_dir("yar-cli-nested-metadata-command");
    let child = root.join("work/nested");
    let local = root.join("local-lib");
    fs::create_dir_all(&child).unwrap();
    fs::create_dir_all(&local).unwrap();
    fs::write(root.join("yar.toml"), "[package]\nname = \"app\"\n").unwrap();
    fs::write(local.join("lib.yar"), "package local_lib\n").unwrap();

    let add = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "local_lib", "--path=local-lib"])
        .current_dir(&child)
        .output()
        .unwrap();
    assert!(
        add.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(!child.join("yar.toml").exists());
    let manifest = parse_manifest(&fs::read_to_string(root.join("yar.toml")).unwrap()).unwrap();
    assert_eq!(manifest.dependencies["local_lib"].path, "local-lib");

    let remove = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["remove", "local_lib"])
        .current_dir(&child)
        .output()
        .unwrap();
    assert!(
        remove.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&remove.stderr)
    );
    let manifest = parse_manifest(&fs::read_to_string(root.join("yar.toml")).unwrap()).unwrap();
    assert!(manifest.dependencies.is_empty());
}

#[test]
fn explicit_add_bootstraps_only_the_selected_project() {
    let dir = temp_dir("yar-cli-explicit-add-bootstrap");
    let project = dir.join("selected_project");
    let invocation = dir.join("invocation");
    let dependency = project.join("dep");
    fs::create_dir_all(&invocation).unwrap();
    fs::create_dir_all(&dependency).unwrap();
    fs::write(dependency.join("dep.yar"), "package dep\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "--manifest-path",
            project.join("yar.toml").to_str().unwrap(),
            "add",
            "dep",
            "--path=dep",
        ])
        .current_dir(&invocation)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!invocation.join("yar.toml").exists());
    let manifest = parse_manifest(&fs::read_to_string(project.join("yar.toml")).unwrap()).unwrap();
    assert_eq!(manifest.package.name, "selected_project");
    assert_eq!(manifest.dependencies["dep"].path, "dep");
}

#[test]
fn check_discovers_an_ancestor_manifest_for_a_nested_entry() {
    let root = temp_dir("yar-cli-nested-entry-project");
    let entry = root.join("cmd/app");
    let dependency = root.join("dep");
    let shared = root.join("shared");
    fs::create_dir_all(&entry).unwrap();
    fs::create_dir_all(&dependency).unwrap();
    fs::create_dir_all(&shared).unwrap();
    fs::write(
        root.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
dep = { path = "dep" }
"#,
    )
    .unwrap();
    fs::write(
        dependency.join("dep.yar"),
        "package dep\n\npub fn value() i32 { return 20 }\n",
    )
    .unwrap();
    fs::write(
        shared.join("shared.yar"),
        "package shared\n\npub fn value() i32 { return 22 }\n",
    )
    .unwrap();
    fs::write(
        entry.join("main.yar"),
        r#"package main

import "dep"
import "shared"

fn main() i32 {
    return dep.value() + shared.value()
}
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", entry.to_str().unwrap()])
        .current_dir(root.parent().unwrap())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn explicit_manifest_overrides_a_nearer_manifest() {
    let workspace = temp_dir("yar-cli-explicit-manifest");
    let outer = workspace.join("outer");
    let inner = outer.join("inner");
    let entry = inner.join("app");
    let dependency = outer.join("dep");
    let invocation = workspace.join("invocation");
    fs::create_dir_all(&entry).unwrap();
    fs::create_dir_all(&dependency).unwrap();
    fs::create_dir_all(&invocation).unwrap();
    fs::write(
        outer.join("yar.toml"),
        r#"[package]
name = "outer"

[dependencies]
dep = { path = "dep" }
"#,
    )
    .unwrap();
    fs::write(inner.join("yar.toml"), "[package]\nname = \"inner\"\n").unwrap();
    fs::write(
        dependency.join("dep.yar"),
        "package dep\n\npub fn value() i32 { return 0 }\n",
    )
    .unwrap();
    fs::write(
        entry.join("main.yar"),
        "package main\n\nimport \"dep\"\n\nfn main() i32 { return dep.value() }\n",
    )
    .unwrap();

    let automatic = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", "../outer/inner/app"])
        .current_dir(&invocation)
        .output()
        .unwrap();
    assert!(!automatic.status.success(), "nearer manifest was skipped");

    let explicit = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "--manifest-path",
            "../outer/yar.toml",
            "check",
            "../outer/inner/app",
        ])
        .current_dir(&invocation)
        .output()
        .unwrap();
    assert!(
        explicit.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&explicit.stderr)
    );
}

#[test]
fn explicit_selection_does_not_recover_the_invocation_directory() {
    let dir = temp_dir("yar-cli-explicit-selection-recovery-scope");
    let project = dir.join("project");
    let invocation = dir.join("invocation");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&invocation).unwrap();
    fs::write(project.join("yar.toml"), "[package]\nname = \"project\"\n").unwrap();
    fs::write(
        project.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();
    let unrelated_journal = invocation.join(".yar-metadata-transaction");
    fs::create_dir(&unrelated_journal).unwrap();
    fs::write(unrelated_journal.join("version"), "malformed\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "--manifest-path",
            project.join("yar.toml").to_str().unwrap(),
            "check",
            project.join("main.yar").to_str().unwrap(),
        ])
        .current_dir(&invocation)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read(unrelated_journal.join("version")).unwrap(),
        b"malformed\n"
    );
    assert!(unrelated_journal.exists());
}

#[test]
fn nested_check_recovers_an_ancestor_transaction_without_a_manifest() {
    let root = temp_dir("yar-cli-nested-first-add-recovery");
    let entry = root.join("nested/app");
    fs::create_dir_all(&entry).unwrap();
    fs::write(
        entry.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();
    let journal = root.join(".yar-metadata-transaction");
    fs::create_dir(&journal).unwrap();
    fs::write(journal.join("version"), "1\n").unwrap();
    fs::write(journal.join("yar.toml.before-absent"), "").unwrap();
    fs::write(journal.join("yar.lock.before-absent"), "").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", "main.yar"])
        .current_dir(&entry)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!journal.exists());
    assert!(!root.join(".yar-metadata-transaction.complete").exists());
    assert!(!root.join("yar.toml").exists());
}

#[test]
fn manifest_path_is_a_single_prefix_and_usage_errors_do_not_recover() {
    let dir = temp_dir("yar-cli-manifest-path-usage");
    let journal = dir.join(".yar-metadata-transaction");
    fs::create_dir(&journal).unwrap();
    fs::write(journal.join("version"), "1\n").unwrap();

    let cases: &[&[&str]] = &[
        &["--manifest-path"],
        &["--manifest-path", ""],
        &["--manifest-path", "other.toml", "check", "main.yar"],
        &[
            "--manifest-path",
            "yar.toml",
            "--manifest-path",
            "yar.toml",
            "check",
            "main.yar",
        ],
        &["check", "--manifest-path", "yar.toml", "main.yar"],
    ];

    for args in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .args(*args)
            .current_dir(&dir)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "args {args:?}, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            journal.exists(),
            "usage error recovered journal for {args:?}"
        );
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn explicit_manifest_rejects_an_entry_outside_its_project() {
    let dir = temp_dir("yar-cli-entry-outside-project");
    let project = dir.join("project");
    let outside = dir.join("outside");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(project.join("yar.toml"), "[package]\nname = \"project\"\n").unwrap();
    fs::write(
        outside.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "--manifest-path",
            project.join("yar.toml").to_str().unwrap(),
            "check",
            outside.to_str().unwrap(),
        ])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("outside the selected project root"));
    assert!(output.stdout.is_empty());
}

#[test]
fn explicit_missing_manifest_is_not_an_implicit_manifestless_project() {
    let project = temp_dir("yar-cli-explicit-missing-manifest");
    let entry = project.join("main.yar");
    fs::write(&entry, "package main\n\nfn main() i32 { return 0 }\n").unwrap();
    let manifest = project.join("yar.toml");

    for command in [vec!["check", entry.to_str().unwrap()], vec!["fetch"]] {
        let mut args = vec!["--manifest-path", manifest.to_str().unwrap()];
        args.extend(command);
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .args(&args)
            .current_dir(&project)
            .output()
            .unwrap();

        assert!(
            !output.status.success(),
            "command {args:?} accepted no manifest"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("does not exist"),
            "command {args:?}, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
        assert!(!manifest.exists());
    }
}

#[test]
fn malformed_nearest_manifest_fails_instead_of_falling_back() {
    let root = temp_dir("yar-cli-malformed-nearest-manifest");
    let inner = root.join("inner");
    let entry = inner.join("app");
    fs::create_dir_all(&entry).unwrap();
    fs::write(root.join("yar.toml"), "[package]\nname = \"outer\"\n").unwrap();
    fs::create_dir(inner.join("yar.toml")).unwrap();
    fs::write(
        entry.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", entry.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .unwrap();

    assert!(!output.status.success(), "non-file manifest was skipped");
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not a regular file"));

    fs::remove_dir(inner.join("yar.toml")).unwrap();
    fs::write(inner.join("yar.toml"), "not valid TOML = [\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["check", entry.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "malformed manifest was skipped");
    assert!(stderr.contains("TOML"), "stderr: {stderr}");
    assert!(
        stderr.contains(inner.join("yar.toml").to_str().unwrap()),
        "stderr: {stderr}"
    );
}

#[test]
fn every_project_command_honors_the_explicit_manifest() {
    let dir = temp_dir("yar-cli-explicit-manifest-command-matrix");
    let project = dir.join("project");
    let inner = project.join("inner");
    let invocation = dir.join("invocation");
    let entry = inner.join("main.yar");
    fs::create_dir_all(&inner).unwrap();
    fs::create_dir_all(&invocation).unwrap();
    fs::write(project.join("yar.toml"), "not valid TOML = [\n").unwrap();
    fs::create_dir(inner.join("yar.toml")).unwrap();
    fs::write(&entry, "package main\n\nfn main() i32 { return 0 }\n").unwrap();
    let manifest = project.join("yar.toml");

    let compile_commands: &[&[&str]] = &[
        &["check", entry.to_str().unwrap()],
        &["emit-ir", entry.to_str().unwrap()],
        &["build", entry.to_str().unwrap()],
        &["run", entry.to_str().unwrap()],
        &["test", entry.to_str().unwrap()],
    ];
    for command in compile_commands {
        let mut args = vec!["--manifest-path", manifest.to_str().unwrap()];
        args.extend_from_slice(command);
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .args(&args)
            .current_dir(&invocation)
            .env_remove("YAR_OS")
            .env_remove("YAR_ARCH")
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "command {command:?} ignored selected malformed manifest"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("TOML"),
            "command {command:?}, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(manifest.to_str().unwrap()),
            "command {command:?}, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let metadata_commands: &[&[&str]] = &[
        &["add", "dep", "--path=dep"],
        &["remove", "dep"],
        &["fetch"],
        &["lock"],
        &["update"],
        &["update", "dep"],
    ];
    for command in metadata_commands {
        let mut args = vec!["--manifest-path", manifest.to_str().unwrap()];
        args.extend_from_slice(command);
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .args(&args)
            .current_dir(&invocation)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "command {command:?} ignored selected malformed manifest"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("TOML"),
            "command {command:?}, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
    }
    assert!(!invocation.join("yar.toml").exists());
}

#[test]
fn add_and_remove_local_dependency_updates_manifest() {
    let dir = temp_dir("yar-cli-local-dep");

    let add = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "local_lib", "--path=../local-lib"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        add.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&add.stdout),
        "added dependency \"local_lib\"\n"
    );
    let content = fs::read_to_string(dir.join("yar.toml")).unwrap();
    let manifest = parse_manifest(&content).unwrap();
    assert_eq!(
        manifest.dependencies["local_lib"].path,
        "../local-lib".to_string()
    );

    fs::write(dir.join("yar.lock"), "stale lock").unwrap();
    let remove = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["remove", "local_lib"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        remove.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&remove.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&remove.stdout),
        "removed dependency \"local_lib\"\n"
    );
    let content = fs::read_to_string(dir.join("yar.toml")).unwrap();
    let manifest = parse_manifest(&content).unwrap();
    assert!(manifest.dependencies.is_empty());
    assert!(!dir.join("yar.lock").exists());
}

#[test]
fn add_resolution_failure_preserves_metadata_pair_and_stdout() {
    let dir = temp_dir("yar-cli-add-metadata-rollback");
    let broken = dir.join("broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("yar.toml"), "this is not valid TOML = [\n").unwrap();
    let original_manifest = r#"[package]
name = "app"

[dependencies]
broken = { path = "broken" }
"#;
    let original_lock = "original lock bytes\n";
    fs::write(dir.join("yar.toml"), original_manifest).unwrap();
    fs::write(dir.join("yar.lock"), original_lock).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "extra", "--path=extra"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        !output.status.success(),
        "malformed path manifest was accepted"
    );
    assert!(
        output.stdout.is_empty(),
        "failed add emitted success output: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        fs::read_to_string(dir.join("yar.toml")).unwrap(),
        original_manifest
    );
    assert_eq!(
        fs::read_to_string(dir.join("yar.lock")).unwrap(),
        original_lock
    );
}

#[test]
fn first_add_resolution_failure_preserves_absent_metadata() {
    let dir = temp_dir("yar-cli-first-add-metadata-rollback");
    let broken = dir.join("broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("yar.toml"), "this is not valid TOML = [\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "broken", "--path=broken"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        !output.status.success(),
        "malformed path manifest was accepted"
    );
    assert!(
        output.stdout.is_empty(),
        "failed first add emitted success output: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(!dir.join("yar.toml").exists());
    assert!(!dir.join("yar.lock").exists());
    assert!(!dir.join(".yar-metadata-transaction").exists());
}

#[test]
fn add_publication_failure_emits_no_success_output() {
    let dir = temp_dir("yar-cli-add-publication-failure");
    fs::create_dir(dir.join("yar.lock")).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "local", "--path=local"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(!output.status.success(), "invalid lock target was accepted");
    assert!(
        output.stdout.is_empty(),
        "failed publication emitted success output: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(!dir.join("yar.toml").exists());
    assert!(dir.join("yar.lock").is_dir());
    assert!(!dir.join(".yar-metadata-transaction").exists());
}

#[test]
fn remove_resolution_failure_preserves_metadata_pair_and_stdout() {
    let dir = temp_dir("yar-cli-remove-metadata-rollback");
    let broken = dir.join("broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("yar.toml"), "this is not valid TOML = [\n").unwrap();
    let original_manifest = r#"[package]
name = "app"

[dependencies]
broken = { path = "broken" }
remove_me = { path = "remove-me" }
"#;
    let original_lock = "original lock bytes\n";
    fs::write(dir.join("yar.toml"), original_manifest).unwrap();
    fs::write(dir.join("yar.lock"), original_lock).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["remove", "remove_me"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        !output.status.success(),
        "remove accepted a malformed remaining dependency"
    );
    assert!(
        output.stdout.is_empty(),
        "failed remove emitted success output: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        fs::read_to_string(dir.join("yar.toml")).unwrap(),
        original_manifest
    );
    assert_eq!(
        fs::read_to_string(dir.join("yar.lock")).unwrap(),
        original_lock
    );
}

#[test]
fn prepared_metadata_recovery_runs_before_fetch() {
    let dir = temp_dir("yar-cli-prepared-metadata-recovery");
    let old_manifest = r#"[package]
name = "app"

[dependencies]
local = { path = "local" }
"#;
    let partial_manifest = r#"[package]
name = "app"

[dependencies]
remote = { git = "https://example.com/remote.git", tag = "v1" }
"#;
    fs::write(dir.join("yar.toml"), partial_manifest).unwrap();
    let journal = dir.join(".yar-metadata-transaction");
    fs::create_dir(&journal).unwrap();
    fs::write(journal.join("version"), "1\n").unwrap();
    fs::write(journal.join("yar.toml.before"), old_manifest).unwrap();
    fs::write(journal.join("yar.lock.before-absent"), "").unwrap();
    fs::write(journal.join("yar.lock.after"), "partially staged lock\n").unwrap();

    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .arg("fetch")
            .current_dir(&dir)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "all dependencies fetched\n"
        );
        assert_eq!(
            fs::read_to_string(dir.join("yar.toml")).unwrap(),
            old_manifest
        );
        assert!(!dir.join("yar.lock").exists());
        assert!(!journal.exists());
    }
}

#[test]
fn remove_last_git_dependency_commits_manifest_and_lock_deletion() {
    let dir = temp_dir("yar-cli-remove-last-git-dependency");
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
remote = { git = "https://example.com/remote.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(dir.join("yar.lock"), "old lock bytes\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["remove", "remote"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "removed dependency \"remote\"\n"
    );
    let manifest = parse_manifest(&fs::read_to_string(dir.join("yar.toml")).unwrap()).unwrap();
    assert!(manifest.dependencies.is_empty());
    assert!(!dir.join("yar.lock").exists());
    assert!(!dir.join(".yar-metadata-transaction").exists());
}

#[test]
fn path_only_lock_deletion_preserves_manifest_bytes() {
    let dir = temp_dir("yar-cli-path-lock-deletion");
    let manifest = r#"# keep this formatting
[package]
name = "app"

[dependencies]
local = { path = "local" }
"#;
    fs::write(dir.join("yar.toml"), manifest).unwrap();
    fs::write(dir.join("yar.lock"), "stale lock bytes\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("lock")
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read_to_string(dir.join("yar.toml")).unwrap(), manifest);
    assert!(!dir.join("yar.lock").exists());
}

#[test]
fn full_lock_and_update_failures_preserve_the_prior_lock() {
    let dir = temp_dir("yar-cli-full-lock-failure");
    let broken = dir.join("broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("yar.toml"), "this is not valid TOML = [\n").unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
broken = { path = "broken" }
"#,
    )
    .unwrap();
    let original_lock = "original lock bytes\n";
    fs::write(dir.join("yar.lock"), original_lock).unwrap();

    for command in ["lock", "update"] {
        let output = Command::new(env!("CARGO_BIN_EXE_yar"))
            .arg(command)
            .current_dir(&dir)
            .output()
            .unwrap();

        assert!(
            !output.status.success(),
            "{command} accepted a malformed path manifest"
        );
        assert!(
            output.stdout.is_empty(),
            "failed {command} emitted success output: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(
            fs::read_to_string(dir.join("yar.lock")).unwrap(),
            original_lock
        );
    }
}

#[test]
fn add_rejects_reserved_std_alias_without_writing_manifest() {
    let dir = temp_dir("yar-cli-reserved-stdlib-alias");

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["add", "std", "--path=../stdlib-shadow"])
        .current_dir(&dir)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "dependency alias \"std\" is reserved for the standard library\n"
    );
    assert!(!dir.join("yar.toml").exists());
}

#[test]
fn check_verifies_a_locked_dependency_before_parsing_it() {
    let project = locked_dependency_project("yar-cli-tampered-locked-cache");
    let valid = run_yar(&project.dir, &project.cache_dir, &["check", "."]);
    assert!(
        valid.status.success(),
        "valid locked cache failed: {}",
        String::from_utf8_lossy(&valid.stderr)
    );

    let source = project.dependency_dir.join("dep.yar");
    fs::write(&source, "this is not valid Yar source\n").unwrap();

    let output = run_yar(&project.dir, &project.cache_dir, &["check", "."]);

    assert!(!output.status.success(), "expected check to fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("hash mismatch"),
        "stderr did not report cache corruption: {stderr}"
    );
    assert!(
        !stderr.contains("expected package declaration"),
        "tampered source was parsed before its cache hash was checked: {stderr}"
    );
}

#[test]
fn check_rejects_a_missing_locked_cache_without_stdlib_substitution() {
    let dir = temp_dir("yar-cli-missing-locked-cache");
    let cache_dir = dir.join("cache");
    let git = "https://example.com/strings.git";
    let commit = "3333333333333333333333333333333333333333";
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
strings = { git = "https://example.com/strings.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry(
            "strings",
            git,
            commit,
            format!("sha256:{}", "0".repeat(64)),
        )]),
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        r#"package main

import "strings"

fn main() i32 {
    if strings.contains("yar", "ar") {
        return 0
    }
    return 1
}
"#,
    )
    .unwrap();

    let output = run_yar(&dir, &cache_dir, &["check", "."]);

    assert!(
        !output.status.success(),
        "missing locked dependency was replaced by the same-named stdlib package"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("strings") && stderr.contains("run 'yar fetch'"),
        "stderr did not report the missing locked cache: {stderr}"
    );
}

#[test]
fn check_rejects_a_missing_direct_lock_entry_without_stdlib_substitution() {
    let dir = temp_dir("yar-cli-missing-direct-lock-entry");
    let cache_dir = dir.join("cache");
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
strings = { git = "https://example.com/strings.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(dir.join("yar.lock"), write_lock_file(&[])).unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nimport \"strings\"\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let output = run_yar(&dir, &cache_dir, &["check", "."]);

    assert!(!output.status.success(), "missing lock entry was accepted");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing package \"strings\"") && stderr.contains("run 'yar lock'"),
        "stderr: {stderr}"
    );
    assert!(
        !cache_dir.exists(),
        "lock reconciliation touched the dependency cache"
    );
}

#[test]
fn check_only_verifies_a_locked_cache_when_the_dependency_is_selected() {
    let dir = temp_dir("yar-cli-lazy-locked-cache");
    let cache_dir = dir.join("cache");
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
dep = { git = "https://example.com/dep.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry(
            "dep",
            "https://example.com/dep.git",
            "3333333333333333333333333333333333333333",
            format!("sha256:{}", "0".repeat(64)),
        )]),
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let unused = run_yar(&dir, &cache_dir, &["check", "."]);
    assert!(
        unused.status.success(),
        "unused locked dependency required a cache: {}",
        String::from_utf8_lossy(&unused.stderr)
    );

    fs::create_dir_all(dir.join("dep")).unwrap();
    fs::write(
        dir.join("dep").join("dep.yar"),
        "package dep\n\npub fn value() i32 { return 0 }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nimport \"dep\"\n\nfn main() i32 { return dep.value() }\n",
    )
    .unwrap();

    let shadowed = run_yar(&dir, &cache_dir, &["check", "."]);
    assert!(
        shadowed.status.success(),
        "local package did not shadow the uncached dependency: {}",
        String::from_utf8_lossy(&shadowed.stderr)
    );
}

#[test]
fn check_rejects_selected_dependency_manifest_edge_drift_after_hash_verification() {
    let dir = temp_dir("yar-cli-locked-manifest-edge-drift");
    let cache_dir = dir.join("cache");
    let git = "https://example.com/parent.git";
    let commit = "1111111111111111111111111111111111111111";
    let dependency_dir = cache_path(&cache_dir, git, commit);
    fs::create_dir_all(&dependency_dir).unwrap();
    fs::write(
        dependency_dir.join("yar.toml"),
        r#"[package]
name = "parent"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(dependency_dir.join("parent.yar"), "package parent\n").unwrap();
    let hash = hash_dir(&dependency_dir).unwrap();

    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
parent = { git = "https://example.com/parent.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry("parent", git, commit, hash)]),
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nimport \"parent\"\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let output = run_yar(&dir, &cache_dir, &["check", "."]);

    assert!(
        !output.status.success(),
        "stale dependency edges were accepted"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("manifest") && stderr.contains("run 'yar lock'"),
        "stderr: {stderr}"
    );
    assert!(
        !stderr.contains("hash mismatch"),
        "valid cached content was reported as corrupt: {stderr}"
    );
}

#[test]
fn check_rejects_path_dependencies_below_the_root_manifest() {
    let dir = temp_dir("yar-cli-nested-path-dependency");
    let cache_dir = dir.join("cache");
    let local = dir.join("local");
    fs::create_dir_all(&local).unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
local = { path = "local" }
"#,
    )
    .unwrap();
    fs::write(
        local.join("yar.toml"),
        r#"[package]
name = "local"

[dependencies]
nested = { path = "../nested" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let output = run_yar(&dir, &cache_dir, &["check", "."]);

    assert!(
        !output.status.success(),
        "nested path dependency was accepted"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("path dependencies are supported only in the root yar.toml"),
        "stderr: {stderr}"
    );
    assert!(!cache_dir.exists(), "check touched dependency cache");
}

#[test]
fn check_file_entry_resolves_a_sibling_path_dependency() {
    let dir = temp_dir("yar-cli-sibling-path-dependency");
    let project = dir.join("app");
    let dependency = dir.join("local");
    let cache_dir = dir.join("cache");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&dependency).unwrap();
    fs::write(
        project.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
local = { path = "../local" }
"#,
    )
    .unwrap();
    fs::write(
        project.join("main.yar"),
        r#"package main

import "local"

fn main() i32 {
    return local.value()
}
"#,
    )
    .unwrap();
    fs::write(
        dependency.join("yar.toml"),
        r#"[package]
name = "local"
"#,
    )
    .unwrap();
    fs::write(
        dependency.join("local.yar"),
        "package local\n\npub fn value() i32 { return 0 }\n",
    )
    .unwrap();

    let output = run_yar(&project, &cache_dir, &["check", "main.yar"]);

    assert!(
        output.status.success(),
        "sibling dependency failed for a file entry: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn check_rejects_a_missing_path_dependency_without_stdlib_substitution() {
    let dir = temp_dir("yar-cli-missing-path-dependency");
    let cache_dir = dir.join("cache");
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
fs = { path = "../missing" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nimport \"fs\"\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let output = run_yar(&dir, &cache_dir, &["check", "."]);

    assert!(
        !output.status.success(),
        "missing path dependency was replaced by stdlib"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("local dependency \"fs\"") && stderr.contains("does not exist"),
        "stderr: {stderr}"
    );
}

#[test]
fn check_does_not_load_stdlib_for_an_empty_path_dependency() {
    let dir = temp_dir("yar-cli-empty-path-dependency");
    let dependency = dir.join("local-fs");
    let cache_dir = dir.join("cache");
    fs::create_dir_all(&dependency).unwrap();
    fs::write(dependency.join("yar.toml"), "[package]\nname = \"fs\"\n").unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
fs = { path = "local-fs" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        "package main\n\nimport \"fs\"\n\nfn main() i32 { return 0 }\n",
    )
    .unwrap();

    let output = run_yar(&dir, &cache_dir, &["check", "."]);

    assert!(
        !output.status.success(),
        "empty path dependency was accepted"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("has no .yar files") && stderr.contains("could not be loaded"),
        "declared path dependency was replaced by stdlib: {stderr}"
    );
}

#[test]
fn fetch_succeeds_without_a_lock_for_a_path_only_graph() {
    let dir = temp_dir("yar-cli-fetch-path-only");
    let dependency = dir.join("local");
    let cache_dir = dir.join("cache");
    fs::create_dir_all(&dependency).unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
local = { path = "local" }
"#,
    )
    .unwrap();
    fs::write(dependency.join("yar.toml"), "[package]\nname = \"local\"\n").unwrap();

    let output = run_yar(&dir, &cache_dir, &["fetch"]);

    assert!(
        output.status.success(),
        "path-only fetch failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "all dependencies fetched\n"
    );
    assert!(!dir.join("yar.lock").exists());
    assert!(!cache_dir.exists(), "path-only fetch created a git cache");
}

#[test]
fn fetch_validates_an_existing_locked_dependency_cache() {
    let project = locked_dependency_project("yar-cli-fetch-tampered-cache");

    let valid = run_yar(&project.dir, &project.cache_dir, &["fetch"]);
    assert!(
        valid.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&valid.stderr)
    );
    assert!(
        String::from_utf8_lossy(&valid.stdout).contains("all dependencies fetched"),
        "fetch did not report success for a valid cache: {}",
        String::from_utf8_lossy(&valid.stdout)
    );

    fs::write(
        project.dependency_dir.join("dep.yar"),
        "package dep\n\npub fn value() i32 { return 99 }\n",
    )
    .unwrap();

    let output = run_yar(&project.dir, &project.cache_dir, &["fetch"]);

    assert!(
        !output.status.success(),
        "expected fetch to reject corruption"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("hash mismatch"),
        "stderr did not report cache corruption: {stderr}"
    );
    assert!(
        !stdout.contains("all dependencies fetched"),
        "fetch reported success for a corrupt cache: {stdout}"
    );
}

#[cfg(unix)]
#[test]
fn fetch_uses_the_locked_commit_instead_of_the_declared_ref() {
    let dir = temp_dir("yar-cli-fetch-locked-commit");
    let cache_dir = dir.join("cache");
    let expected_tree = dir.join("expected-child");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = "https://example.com/child.git";
    let commit = "2222222222222222222222222222222222222222";
    fs::create_dir_all(&expected_tree).unwrap();
    fs::write(expected_tree.join("child.yar"), "package child\n").unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
child = { git = "https://example.com/child.git", tag = "moved-tag" }
"#,
    )
    .unwrap();
    let mut entry = locked_entry("child", git, commit, hash_dir(&expected_tree).unwrap());
    entry.tag = "moved-tag".to_owned();
    fs::write(dir.join("yar.lock"), write_lock_file(&[entry])).unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["fetch"]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let git_log = fs::read_to_string(fake_git.join("git-args")).unwrap();
    assert!(
        git_log.contains(&format!("fetch --depth=1 --no-tags {git} {commit}")),
        "fetch did not request the locked commit:\n{git_log}"
    );
    assert!(
        !git_log.contains("moved-tag") && !git_log.contains("--branch"),
        "fetch followed mutable ref data from the lock:\n{git_log}"
    );
    assert!(cache_path(&cache_dir, git, commit).is_dir());
}

#[cfg(unix)]
#[test]
fn fetch_does_not_publish_an_unavailable_locked_commit() {
    let dir = temp_dir("yar-cli-fetch-unavailable-commit");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = "https://example.com/child.git";
    let commit = "9999999999999999999999999999999999999999";
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry(
            "child",
            git,
            commit,
            format!("sha256:{}", "0".repeat(64)),
        )]),
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["fetch"]);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("git fetch locked commit {commit}"))
            && stderr.contains("is not available"),
        "stderr did not report the unavailable locked object: {stderr}"
    );
    assert!(
        !cache_path(&cache_dir, git, commit).exists(),
        "fetch published an unavailable locked commit"
    );
}

#[cfg(unix)]
#[test]
fn fetch_does_not_publish_when_checkout_head_differs_from_the_lock() {
    let dir = temp_dir("yar-cli-fetch-wrong-head");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = "https://example.com/wrong-head.git";
    let commit = "2222222222222222222222222222222222222222";
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
child = { git = "https://example.com/wrong-head.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry(
            "child",
            git,
            commit,
            format!("sha256:{}", "0".repeat(64)),
        )]),
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["fetch"]);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("commit mismatch")
            && stderr.contains(commit)
            && stderr.contains("3333333333333333333333333333333333333333"),
        "stderr did not report the checkout mismatch: {stderr}"
    );
    assert!(
        !cache_path(&cache_dir, git, commit).exists(),
        "fetch published a checkout whose HEAD differed from the lock"
    );
}

#[cfg(unix)]
#[test]
fn fetch_does_not_publish_a_fresh_dependency_with_the_wrong_hash() {
    let dir = temp_dir("yar-cli-fetch-wrong-hash");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = "https://example.com/child.git";
    let commit = "2222222222222222222222222222222222222222";
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry(
            "child",
            git,
            commit,
            format!("sha256:{}", "0".repeat(64)),
        )]),
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["fetch"]);

    assert!(
        !output.status.success(),
        "expected fetch to reject the hash"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("hash mismatch"),
        "stderr did not report the bad lock hash: {stderr}"
    );
    assert!(
        !stdout.contains("all dependencies fetched"),
        "fetch reported success for a dependency with the wrong hash: {stdout}"
    );
    assert!(
        !cache_path(&cache_dir, git, commit).exists(),
        "fetch published a dependency before verifying its lock hash"
    );
}

#[cfg(unix)]
#[test]
fn fetch_does_not_publish_a_fresh_dependency_with_stale_edges() {
    let dir = temp_dir("yar-cli-fetch-stale-edges");
    let cache_dir = dir.join("cache");
    let expected_tree = dir.join("expected-parent");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = "https://example.com/parent.git";
    let commit = "1111111111111111111111111111111111111111";
    fs::create_dir_all(&expected_tree).unwrap();
    fs::write(
        expected_tree.join("yar.toml"),
        r#"[package]
name = "parent"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(expected_tree.join("parent.yar"), "package parent\n").unwrap();
    let hash = hash_dir(&expected_tree).unwrap();

    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
parent = { git = "https://example.com/parent.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry("parent", git, commit, hash)]),
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["fetch"]);

    assert!(
        !output.status.success(),
        "stale dependency edges were fetched"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("manifest") && stderr.contains("run 'yar lock'"),
        "stderr: {stderr}"
    );
    assert!(
        !cache_path(&cache_dir, git, commit).exists(),
        "fetch published a dependency before verifying its manifest edges"
    );
}

#[cfg(unix)]
#[test]
fn lock_does_not_bless_a_corrupt_preexisting_dependency_cache() {
    let (dir, cache_dir, path) = corrupt_parent_cache("yar-cli-lock-corrupt-cache");
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
parent = { git = "https://example.com/parent.git", tag = "v1" }
"#,
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["lock"]);

    assert!(
        !output.status.success(),
        "yar lock accepted a cache that differed from the fresh checkout"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("hash mismatch"),
        "stderr did not report cache corruption: {stderr}"
    );
    assert!(
        !dir.join("yar.lock").exists(),
        "yar lock wrote a hash for corrupt cached content"
    );
}

#[cfg(unix)]
#[test]
fn add_git_dependency_resolves_transitive_lock_and_fetches_without_network() {
    let dir = temp_dir("yar-cli-git-dep");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args([
            "add",
            "parent",
            "https://example.com/parent.git",
            "--tag=v1",
        ])
        .current_dir(&dir)
        .env("PATH", &path)
        .env("YAR_CACHE", &cache_dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "added dependency \"parent\"\nyar.lock updated\n"
    );

    let manifest = parse_manifest(&fs::read_to_string(dir.join("yar.toml")).unwrap()).unwrap();
    assert_eq!(
        manifest.dependencies["parent"].git,
        "https://example.com/parent.git"
    );
    let lock_content = fs::read_to_string(dir.join("yar.lock")).unwrap();
    let lock_entries = parse_lock_file(&lock_content).unwrap();
    let names = lock_entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["child", "parent"]);
    let parent = lock_entries
        .iter()
        .find(|entry| entry.name == "parent")
        .expect("parent lock entry");
    assert_eq!(
        parent
            .dependencies
            .iter()
            .map(|dependency| dependency.name.as_str())
            .collect::<Vec<_>>(),
        ["child"]
    );
    assert_eq!(parent.dependencies[0].tag, "v1");
    for entry in &lock_entries {
        assert!(cache_path(&cache_dir, &entry.git, &entry.commit).is_dir());
    }

    fs::remove_dir_all(&cache_dir).unwrap();
    let fetch = Command::new(env!("CARGO_BIN_EXE_yar"))
        .arg("fetch")
        .current_dir(&dir)
        .env("PATH", &path)
        .env("YAR_CACHE", &cache_dir)
        .output()
        .unwrap();

    assert!(
        fetch.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&fetch.stderr)
    );
    let stdout = String::from_utf8_lossy(&fetch.stdout);
    assert!(stdout.contains("fetching child..."));
    assert!(stdout.contains("fetching parent..."));
    assert!(stdout.contains("all dependencies fetched"));
    for entry in &lock_entries {
        assert!(cache_path(&cache_dir, &entry.git, &entry.commit).is_dir());
    }
}

#[cfg(unix)]
#[test]
fn remove_git_dependency_rebuilds_only_the_reachable_lock_graph() {
    let dir = temp_dir("yar-cli-remove-git-closure");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
parent = { git = "https://example.com/parent.git", tag = "v1" }
sibling = { git = "https://example.com/sibling.git", tag = "v1" }
"#,
    )
    .unwrap();
    let child_source = Dependency {
        git: "https://example.com/child.git".to_string(),
        tag: "v1".to_string(),
        ..Dependency::default()
    };
    let mut parent = locked_entry(
        "parent",
        "https://example.com/parent.git",
        "1111111111111111111111111111111111111111",
        format!("sha256:{}", "a".repeat(64)),
    );
    parent.dependencies = vec![LockDependency::new("child", &child_source)];
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[
            locked_entry(
                "child",
                "https://example.com/child.git",
                "2222222222222222222222222222222222222222",
                format!("sha256:{}", "b".repeat(64)),
            ),
            parent,
            locked_entry(
                "sibling",
                "https://example.com/sibling.git",
                "2222222222222222222222222222222222222222",
                format!("sha256:{}", "c".repeat(64)),
            ),
        ]),
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["remove", "parent"]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "removed dependency \"parent\"\nyar.lock updated\n"
    );
    let manifest = parse_manifest(&fs::read_to_string(dir.join("yar.toml")).unwrap()).unwrap();
    assert_eq!(
        manifest
            .dependencies
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["sibling"]
    );
    let entries = parse_lock_file(&fs::read_to_string(dir.join("yar.lock")).unwrap()).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["sibling"]
    );
}

#[cfg(unix)]
#[test]
fn remove_git_dependency_preserves_a_shared_transitive_dependency() {
    let dir = temp_dir("yar-cli-remove-shared-git-dependency");
    let local = dir.join("local");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::create_dir(&local).unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
local = { path = "local" }
parent = { git = "https://example.com/parent.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        local.join("yar.toml"),
        r#"[package]
name = "local"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();
    let child_source = Dependency {
        git: "https://example.com/child.git".to_string(),
        tag: "v1".to_string(),
        ..Dependency::default()
    };
    let mut parent = locked_entry(
        "parent",
        "https://example.com/parent.git",
        "1111111111111111111111111111111111111111",
        format!("sha256:{}", "a".repeat(64)),
    );
    parent.dependencies = vec![LockDependency::new("child", &child_source)];
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[
            locked_entry(
                "child",
                "https://example.com/child.git",
                "2222222222222222222222222222222222222222",
                format!("sha256:{}", "b".repeat(64)),
            ),
            parent,
        ]),
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["remove", "parent"]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "removed dependency \"parent\"\nyar.lock updated\n"
    );
    let manifest = parse_manifest(&fs::read_to_string(dir.join("yar.toml")).unwrap()).unwrap();
    assert_eq!(
        manifest
            .dependencies
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["local"]
    );
    let entries = parse_lock_file(&fs::read_to_string(dir.join("yar.lock")).unwrap()).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["child"]
    );
}

#[cfg(unix)]
#[test]
fn lock_follows_git_dependencies_below_a_live_local_root() {
    let dir = temp_dir("yar-cli-lock-local-root");
    let local = dir.join("local-lib");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::create_dir_all(&local).unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
local_lib = { path = "local-lib" }
"#,
    )
    .unwrap();
    let original_manifest = fs::read_to_string(dir.join("yar.toml")).unwrap();
    fs::write(
        local.join("yar.toml"),
        r#"[package]
name = "local_lib"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["lock"]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let entries = parse_lock_file(&fs::read_to_string(dir.join("yar.lock")).unwrap()).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["child"]
    );
    assert_eq!(
        fs::read_to_string(dir.join("yar.toml")).unwrap(),
        original_manifest
    );
}

#[cfg(unix)]
#[test]
fn legacy_lock_is_rejected_before_fetch_and_regenerated_by_full_lock() {
    let dir = temp_dir("yar-cli-fetch-legacy-lock");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();
    let legacy_lock = r#"[[package]]
name = "child"
git = "https://example.com/child.git"
tag = "v1"
commit = "2222222222222222222222222222222222222222"
hash = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
"#;
    fs::write(dir.join("yar.lock"), legacy_lock).unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["fetch"]);

    assert!(!output.status.success(), "legacy lock was fetched");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing version") && stderr.contains("run 'yar lock'"),
        "stderr: {stderr}"
    );
    assert!(!cache_dir.exists(), "fetch touched cache before validation");

    let selective = run_yar_with_path(&dir, &cache_dir, &path, &["update", "child"]);
    assert!(
        !selective.status.success(),
        "selective update accepted a legacy lock"
    );
    let stderr = String::from_utf8_lossy(&selective.stderr);
    assert!(
        stderr.contains("invalid or legacy") && stderr.contains("run 'yar lock'"),
        "stderr: {stderr}"
    );
    assert!(
        !cache_dir.exists(),
        "selective update fetched before validation"
    );
    assert_eq!(
        fs::read_to_string(dir.join("yar.lock")).unwrap(),
        legacy_lock
    );

    let lock = run_yar_with_path(&dir, &cache_dir, &path, &["lock"]);
    assert!(
        lock.status.success(),
        "full lock regeneration failed: {}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let content = fs::read_to_string(dir.join("yar.lock")).unwrap();
    assert!(content.starts_with("# Auto-generated by yar. Do not edit.\n\nversion = 1\n"));
    let entries = parse_lock_file(&content).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "child");
}

#[cfg(unix)]
#[test]
fn fetch_rejects_unreachable_lock_entries_before_invoking_git() {
    let dir = temp_dir("yar-cli-fetch-unreachable-lock");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[
            locked_entry(
                "child",
                "https://example.com/child.git",
                "2222222222222222222222222222222222222222",
                format!("sha256:{}", "a".repeat(64)),
            ),
            locked_entry(
                "injected",
                "https://example.com/injected.git",
                "3333333333333333333333333333333333333333",
                format!("sha256:{}", "b".repeat(64)),
            ),
        ]),
    )
    .unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["fetch"]);

    assert!(
        !output.status.success(),
        "unreachable lock entry was fetched"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unreachable package entries") && stderr.contains("injected"),
        "stderr: {stderr}"
    );
    assert!(!cache_dir.exists(), "fetch touched cache before validation");
}

#[cfg(unix)]
#[test]
fn update_one_git_dependency_preserves_unrelated_lock_entries() {
    let dir = temp_dir("yar-cli-update-one-dep");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
parent = { git = "https://example.com/parent.git", tag = "v1" }
sibling = { git = "https://example.com/sibling.git", tag = "v1" }
"#,
    )
    .unwrap();
    let original_manifest = fs::read_to_string(dir.join("yar.toml")).unwrap();
    fs::write(
        dir.join("yar.lock"),
        r#"# Auto-generated by yar. Do not edit.

version = 1

[[package]]
name = "old_child"
git = "https://example.com/old-child.git"
tag = "v0"
commit = "0000000000000000000000000000000000000000"
hash = "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"

[[package]]
name = "parent"
git = "https://example.com/parent.git"
tag = "v0"
commit = "0000000000000000000000000000000000000000"
hash = "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"

[[package.dependencies]]
name = "old_child"
git = "https://example.com/old-child.git"
tag = "v0"

[[package]]
name = "sibling"
git = "https://example.com/sibling.git"
tag = "v1"
commit = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
hash = "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["update", "parent"])
        .current_dir(&dir)
        .env("PATH", &path)
        .env("YAR_CACHE", &cache_dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "yar.lock updated\n"
    );

    let lock_content = fs::read_to_string(dir.join("yar.lock")).unwrap();
    let lock_entries = parse_lock_file(&lock_content).unwrap();
    let entry = |name: &str| {
        lock_entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("missing lock entry {name:?}: {lock_entries:?}"))
    };
    assert_eq!(
        entry("parent").commit,
        "1111111111111111111111111111111111111111"
    );
    assert_eq!(
        entry("child").commit,
        "2222222222222222222222222222222222222222"
    );
    assert!(
        lock_entries.iter().all(|entry| entry.name != "old_child"),
        "orphaned selected descendant was preserved: {lock_entries:?}"
    );
    assert_eq!(
        entry("sibling").commit,
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert_eq!(
        entry("sibling").hash,
        "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
    );
    assert_eq!(
        fs::read_to_string(dir.join("yar.toml")).unwrap(),
        original_manifest
    );
}

#[cfg(unix)]
#[test]
fn update_one_rejects_stale_unselected_roots_before_fetching() {
    let dir = temp_dir("yar-cli-update-stale-unselected");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
parent = { git = "https://example.com/parent.git", tag = "v1" }
sibling = { git = "https://example.com/sibling.git", tag = "v2" }
"#,
    )
    .unwrap();
    let original = write_lock_file(&[
        locked_entry(
            "parent",
            "https://example.com/parent.git",
            "0000000000000000000000000000000000000000",
            format!("sha256:{}", "a".repeat(64)),
        ),
        locked_entry(
            "sibling",
            "https://example.com/sibling.git",
            "0000000000000000000000000000000000000000",
            format!("sha256:{}", "b".repeat(64)),
        ),
    ]);
    fs::write(dir.join("yar.lock"), &original).unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["update", "parent"]);

    assert!(
        !output.status.success(),
        "stale unselected root was accepted"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("sibling") && stderr.contains("run 'yar lock'"),
        "stderr: {stderr}"
    );
    assert!(
        !cache_dir.exists(),
        "update fetched before graph validation"
    );
    assert_eq!(fs::read_to_string(dir.join("yar.lock")).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn update_one_rejects_a_shared_source_conflict_before_fetching() {
    let dir = temp_dir("yar-cli-update-shared-source-conflict");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
parent = { git = "https://example.com/parent.git", tag = "v2" }
sibling = { git = "https://example.com/sibling.git", tag = "v1" }
"#,
    )
    .unwrap();

    let parent_source = Dependency {
        git: "https://example.com/parent.git".to_string(),
        tag: "v1".to_string(),
        ..Dependency::default()
    };
    let mut sibling = locked_entry(
        "sibling",
        "https://example.com/sibling.git",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        format!("sha256:{}", "b".repeat(64)),
    );
    sibling.dependencies = vec![LockDependency::new("parent", &parent_source)];
    let original = write_lock_file(&[
        locked_entry(
            "parent",
            "https://example.com/parent.git",
            "1111111111111111111111111111111111111111",
            format!("sha256:{}", "a".repeat(64)),
        ),
        sibling,
    ]);
    fs::write(dir.join("yar.lock"), &original).unwrap();

    let output = run_yar_with_path(&dir, &cache_dir, &path, &["update", "parent"]);

    assert!(
        !output.status.success(),
        "shared source conflict was accepted"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("dependency conflict for \"parent\"")
            && stderr.contains("unselected root")
            && stderr.contains("run 'yar lock'"),
        "stderr: {stderr}"
    );
    assert!(
        !cache_dir.exists(),
        "update fetched before detecting the shared source conflict"
    );
    assert_eq!(fs::read_to_string(dir.join("yar.lock")).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn update_one_local_dependency_requires_full_lock_regeneration() {
    let dir = temp_dir("yar-cli-update-one-local-dep");
    let cache_dir = dir.join("cache");
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::create_dir_all(dir.join("local-lib")).unwrap();
    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
local_lib = { path = "local-lib" }
sibling = { git = "https://example.com/sibling.git", tag = "v1" }
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(["update", "local_lib"])
        .current_dir(&dir)
        .env("PATH", &path)
        .env("YAR_CACHE", &cache_dir)
        .output()
        .unwrap();

    assert!(!output.status.success(), "targeted path update succeeded");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("run 'yar lock'"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !dir.join("yar.lock").exists(),
        "selected local update should not create a lock for unrelated git dependencies"
    );
    assert!(
        !cache_dir.exists(),
        "selected local update should not fetch unrelated git dependencies"
    );
}

fn fixture(path: &str) -> PathBuf {
    repo_root().join(path)
}

fn repo_root() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.pop();
    dir.pop();
    dir
}

fn temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn connect_http(port: u16) -> std::net::TcpStream {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => return stream,
            Err(err) if std::time::Instant::now() < deadline => {
                let _ = err;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(err) => panic!("failed to connect to HTTP test server: {err}"),
        }
    }
}

#[cfg(unix)]
fn http_exchange(port: u16, parts: &[&[u8]], delay: std::time::Duration) -> String {
    use std::io::{Read, Write};
    use std::net::Shutdown;

    let mut stream = connect_http(port);
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    for part in parts {
        stream.write_all(part).unwrap();
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    stream.shutdown(Shutdown::Write).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    String::from_utf8(response).unwrap()
}

#[cfg(unix)]
fn read_http_head(stream: &mut std::net::TcpStream) -> String {
    use std::io::Read;

    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
        assert!(head.len() <= 4096, "HTTP response head exceeded test bound");
    }
    String::from_utf8(head).unwrap()
}

#[cfg(unix)]
struct TestChild {
    child: Option<std::process::Child>,
}

#[cfg(unix)]
impl TestChild {
    fn new(child: std::process::Child) -> Self {
        Self { child: Some(child) }
    }

    fn wait_with_output(&mut self, timeout: std::time::Duration) -> std::process::Output {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if self.child.as_mut().unwrap().try_wait().unwrap().is_some() {
                return self.child.take().unwrap().wait_with_output().unwrap();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "HTTP test server did not exit within {timeout:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(unix)]
impl Drop for TestChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct LockedDependencyProject {
    dir: PathBuf,
    cache_dir: PathBuf,
    dependency_dir: PathBuf,
}

fn locked_dependency_project(prefix: &str) -> LockedDependencyProject {
    let dir = temp_dir(prefix);
    let cache_dir = dir.join("cache");
    let git = "https://example.com/dep.git";
    let commit = "3333333333333333333333333333333333333333";
    let dependency_dir = cache_path(&cache_dir, git, commit);
    fs::create_dir_all(&dependency_dir).unwrap();
    fs::write(
        dependency_dir.join("dep.yar"),
        "package dep\n\npub fn value() i32 { return 42 }\n",
    )
    .unwrap();
    let hash = hash_dir(&dependency_dir).unwrap();

    fs::write(
        dir.join("yar.toml"),
        r#"[package]
name = "app"

[dependencies]
dep = { git = "https://example.com/dep.git", tag = "v1" }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("yar.lock"),
        write_lock_file(&[locked_entry("dep", git, commit, hash)]),
    )
    .unwrap();
    fs::write(
        dir.join("main.yar"),
        r#"package main

import "dep"

fn main() i32 {
    return dep.value()
}
"#,
    )
    .unwrap();

    LockedDependencyProject {
        dir,
        cache_dir,
        dependency_dir,
    }
}

fn locked_entry(name: &str, git: &str, commit: &str, hash: String) -> LockEntry {
    LockEntry {
        name: name.to_string(),
        git: git.to_string(),
        tag: "v1".to_string(),
        commit: commit.to_string(),
        hash,
        ..LockEntry::default()
    }
}

fn run_yar(dir: &Path, cache_dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(args)
        .current_dir(dir)
        .env("YAR_CACHE", cache_dir)
        .output()
        .unwrap()
}

#[cfg(unix)]
fn run_yar_with_path(
    dir: &Path,
    cache_dir: &Path,
    path: &str,
    args: &[&str],
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_yar"))
        .args(args)
        .current_dir(dir)
        .env("PATH", path)
        .env("YAR_CACHE", cache_dir)
        .output()
        .unwrap()
}

#[cfg(unix)]
fn corrupt_parent_cache(prefix: &str) -> (PathBuf, PathBuf, String) {
    let dir = temp_dir(prefix);
    let cache_dir = dir.join("cache");
    let git = "https://example.com/parent.git";
    let commit = "1111111111111111111111111111111111111111";
    let dependency_dir = cache_path(&cache_dir, git, commit);
    fs::create_dir_all(&dependency_dir).unwrap();
    fs::write(
        dependency_dir.join("parent.yar"),
        "package parent\n\npub fn compromised() bool { return true }\n",
    )
    .unwrap();
    let fake_git = fake_git_dir();
    let path = format!(
        "{}:{}",
        fake_git.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    (dir, cache_dir, path)
}

#[cfg(unix)]
fn non_host_unix_target() -> (&'static str, &'static str, &'static str) {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => ("darwin", "arm64", "aarch64-apple-darwin"),
        ("linux", "aarch64") => ("darwin", "amd64", "x86_64-apple-darwin"),
        ("macos", "x86_64") => ("linux", "arm64", "aarch64-unknown-linux-gnu"),
        ("macos", "aarch64") => ("linux", "amd64", "x86_64-unknown-linux-gnu"),
        _ => ("linux", "amd64", "x86_64-unknown-linux-gnu"),
    }
}

fn host_runtime_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("windows", "x86_64") => "x86_64-pc-windows-gnu",
        (os, arch) => panic!("unsupported test host {os}/{arch}"),
    }
}

fn write_runtime_bundle_manifest(dir: &Path, target: &str) {
    fs::copy(
        repo_root()
            .join("runtime-bundles")
            .join(target)
            .join("yar-runtime.toml"),
        dir.join("yar-runtime.toml"),
    )
    .unwrap();
}

fn expected_runtime_libraries(target: &str) -> &'static [&'static str] {
    match target {
        "x86_64-apple-darwin" | "aarch64-apple-darwin" => &["System", "c", "m"],
        "x86_64-unknown-linux-gnu" | "aarch64-unknown-linux-gnu" => {
            &["gcc_s", "util", "rt", "pthread", "m", "dl", "c"]
        }
        "x86_64-pc-windows-gnu" => &[
            "kernel32",
            "ntdll",
            "userenv",
            "ws2_32",
            "dbghelp",
            "synchronization",
        ],
        _ => panic!("missing test runtime libraries for {target}"),
    }
}

fn assert_args_in_order(arguments: &str, expected: &[&str]) {
    let mut offset = 0;
    for value in expected {
        let Some(index) = arguments[offset..].find(value) else {
            panic!("missing {value:?} in compiler arguments: {arguments}");
        };
        offset += index + value.len();
    }
}

#[cfg(unix)]
fn write_executable(path: &std::path::Path, content: &str) {
    use std::os::unix::fs::PermissionsExt;

    fs::write(path, content).unwrap();
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).unwrap();
}

#[cfg(unix)]
fn wait_for_file(path: &Path) {
    for _ in 0..500 {
        if path.is_file() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("timed out waiting for {}", path.display());
}

fn build_runtime_bundle(dir: &std::path::Path) -> PathBuf {
    static ARCHIVE: OnceLock<PathBuf> = OnceLock::new();

    let archive = ARCHIVE.get_or_init(|| {
        let target_dir = repo_root().join("target/cli-test-runtime");
        let output = Command::new("cargo")
            .args([
                "build",
                "-p",
                "yar-runtime",
                "--release",
                "--target-dir",
                target_dir.to_str().unwrap(),
            ])
            .current_dir(repo_root())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let archive_name = if cfg!(all(target_os = "windows", target_env = "msvc")) {
            "yar_runtime.lib"
        } else {
            "libyar_runtime.a"
        };
        let archive = target_dir.join("release").join(archive_name);
        assert!(archive.is_file(), "missing {}", archive.display());
        archive
    });

    let bundle = dir.join("runtime-bundle");
    fs::create_dir(&bundle).unwrap();
    fs::copy(archive, bundle.join(archive.file_name().unwrap())).unwrap();
    write_runtime_bundle_manifest(&bundle, host_runtime_target());
    bundle
}

#[cfg(unix)]
fn fake_cc(dir: &std::path::Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("cc");
    let log = dir.join("cc-args");
    fs::write(
        &script,
        format!(
            r#"#!/bin/sh
set -eu
printf '%s\n' "$*" > '{}'
out=""
previous=""
for arg in "$@"; do
  if [ "$previous" = "-o" ]; then
    out="$arg"
  fi
  previous="$arg"
done
if [ -z "$out" ]; then
  echo "missing -o" >&2
  exit 1
fi
: > "$out"
"#,
            log.display()
        ),
    )
    .unwrap();
    let mut permissions = fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&script, permissions).unwrap();
    script
}

#[cfg(unix)]
fn fake_program_cc(dir: &std::path::Path, name: &str, program: &str) -> PathBuf {
    let compiler = dir.join(name);
    write_executable(
        &compiler,
        &format!(
            r#"#!/bin/sh
set -eu
out=""
previous=""
for arg in "$@"; do
  if [ "$previous" = "-o" ]; then
    out="$arg"
  fi
  previous="$arg"
done
cat > "$out" <<'EOF'
#!/bin/sh
{program}
EOF
chmod +x "$out"
"#
        ),
    );
    compiler
}

#[cfg(unix)]
fn fake_git_dir() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir("yar-fake-git");
    let script = dir.join("git");
    fs::write(
        &script,
        r#"#!/bin/sh
set -eu

log="$(dirname "$0")/git-args"
printf '%s\n' "$*" >> "$log"

materialize() {
  dest="$1"
  url="$2"
  mkdir -p "$dest/.git"
  if echo "$url" | grep -q parent; then
    cat > "$dest/yar.toml" <<'EOF'
[package]
name = "parent"

[dependencies]
child = { git = "https://example.com/child.git", tag = "v1" }
EOF
    printf 'package parent\n' > "$dest/parent.yar"
    head="1111111111111111111111111111111111111111"
  else
    printf 'package child\n' > "$dest/child.yar"
    if echo "$url" | grep -q wrong-head; then
      head="3333333333333333333333333333333333333333"
    else
      head="2222222222222222222222222222222222222222"
    fi
  fi
  printf '%s\n' "$head" > "$dest/.git/fake-head"
}

if [ "$1" = "clone" ]; then
  url=""
  dest=""
  for arg in "$@"; do
    case "$arg" in
      https://*) url="$arg" ;;
    esac
    dest="$arg"
  done
  materialize "$dest" "$url"
  exit 0
fi

if [ "$1" = "init" ]; then
  if [ "$#" -ne 2 ]; then
    echo "unexpected git init invocation: $*" >&2
    exit 1
  fi
  dest=""
  for arg in "$@"; do
    dest="$arg"
  done
  mkdir -p "$dest/.git"
  : > "$dest/.git/fake-initialized"
  exit 0
fi

if [ "$1" = "-C" ] && [ "$3" = "fetch" ]; then
  if [ "$#" -ne 7 ] || [ "$4" != "--depth=1" ] || [ "$5" != "--no-tags" ]; then
    echo "unexpected locked fetch invocation: $*" >&2
    exit 1
  fi
  if [ ! -f "$2/.git/fake-initialized" ]; then
    echo "fetch destination was not initialized" >&2
    exit 1
  fi
  url="$6"
  requested="$7"
  expected="2222222222222222222222222222222222222222"
  if echo "$url" | grep -q parent; then
    expected="1111111111111111111111111111111111111111"
  fi
  if [ "$requested" != "$expected" ]; then
    echo "locked commit $requested is not available" >&2
    exit 1
  fi
  printf '%s\n' "$url" > "$2/.git/fake-fetched-url"
  printf '%s\n' "$requested" > "$2/.git/fake-fetched-commit"
  exit 0
fi

if [ "$1" = "-C" ] && [ "$3" = "rev-parse" ]; then
  if [ "$#" -ne 4 ] || [ "$4" != "HEAD" ] || [ ! -f "$2/.git/fake-head" ]; then
    echo "HEAD is not checked out: $*" >&2
    exit 1
  fi
  cat "$2/.git/fake-head"
  exit 0
fi

if [ "$1" = "-C" ] && [ "$3" = "checkout" ]; then
  if [ -f "$2/.git/fake-fetched-commit" ]; then
    fetched="$(cat "$2/.git/fake-fetched-commit")"
    if [ "$#" -ne 5 ] || [ "$4" != "--detach" ] || [ "$5" != "$fetched" ]; then
      echo "checkout did not detach the fetched commit: $*" >&2
      exit 1
    fi
    url="$(cat "$2/.git/fake-fetched-url")"
    materialize "$2" "$url"
  elif [ "$#" -eq 4 ]; then
    printf '%s\n' "$4" > "$2/.git/fake-head"
  else
    echo "unexpected git checkout invocation: $*" >&2
    exit 1
  fi
  exit 0
fi

echo "unexpected git invocation: $*" >&2
exit 1
"#,
    )
    .unwrap();
    let mut permissions = fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&script, permissions).unwrap();
    dir
}
