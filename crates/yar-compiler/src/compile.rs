use std::{
    error::Error,
    fmt,
    path::{Path, PathBuf},
};

use crate::{
    ast::{FunctionDecl, PackageGraph, PackageImport, Program, SourceId, TypeRefKind},
    checker::{Info, check_program},
    codegen::{CodegenError, emit_llvm_with_options},
    diag::{Diagnostic, List},
    fingerprint::Module,
    lower::lower_package_graph,
    mono::monomorphize_program,
    package::{LoadError, load_package_graph_with_root},
    parser::parse_file,
};

pub(crate) const TESTING_IMPORT_PATH: &str = "std/testing";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CompileOptions {
    pub target_triple: Option<String>,
    pub project_root: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CheckedProgram {
    program: Program,
    info: Info,
}

impl CheckedProgram {
    pub fn emit_llvm(&self, target_triple: Option<&str>) -> Result<Unit, CodegenError> {
        let ir = emit_llvm_with_options(&self.program, &self.info, target_triple)?;
        Ok(Unit { ir })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unit {
    pub ir: String,
}

#[derive(Debug)]
pub enum CompileError {
    Load(LoadError),
    Codegen(CodegenError),
    Internal(String),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::Load(err) => write!(f, "{err}"),
            CompileError::Codegen(err) => write!(f, "{err}"),
            CompileError::Internal(message) => f.write_str(message),
        }
    }
}

impl Error for CompileError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            CompileError::Load(err) => Some(err),
            CompileError::Codegen(err) => Some(err),
            CompileError::Internal(_) => None,
        }
    }
}

impl From<LoadError> for CompileError {
    fn from(value: LoadError) -> Self {
        CompileError::Load(value)
    }
}

impl From<CodegenError> for CompileError {
    fn from(value: CodegenError) -> Self {
        CompileError::Codegen(value)
    }
}

pub fn compile_path(
    path: impl AsRef<Path>,
    options: &CompileOptions,
) -> Result<(Option<Unit>, Vec<Diagnostic>), CompileError> {
    let (checked, diagnostics) = check_path(path, options.project_root.as_deref())?;
    let Some(checked) = checked else {
        return Ok((None, diagnostics));
    };

    let unit = checked.emit_llvm(options.target_triple.as_deref())?;
    Ok((Some(unit), diagnostics))
}

pub fn check_path(
    path: impl AsRef<Path>,
    project_root: Option<&Path>,
) -> Result<(Option<CheckedProgram>, Vec<Diagnostic>), LoadError> {
    let (graph, diagnostics) = load_package_graph_with_root(path, project_root, false)?;
    if !diagnostics.is_empty() {
        return Ok((None, diagnostics));
    }

    Ok(check_graph(&graph))
}

/// Checks the entry package including its tests, which builds omit. A package
/// other than `main` needs no `main`.
pub fn check_path_with_tests(
    path: impl AsRef<Path>,
    project_root: Option<&Path>,
) -> Result<(Option<CheckedProgram>, Vec<Diagnostic>), LoadError> {
    let (mut graph, diagnostics) = load_package_graph_with_root(path, project_root, true)?;
    if !diagnostics.is_empty() {
        return Ok((None, diagnostics));
    }
    let (_, diagnostics) = discover_test_functions(&graph);
    if !diagnostics.is_empty() {
        return Ok((None, diagnostics));
    }
    let (_, diagnostics) = take_test_blocks(&mut graph);
    if !diagnostics.is_empty() {
        return Ok((None, diagnostics));
    }
    add_library_main(&mut graph);

    Ok(check_graph(&graph))
}

/// The tests of an entry package, ready to compile into a runner.
#[derive(Clone, Debug)]
pub struct TestProgram {
    graph: PackageGraph,
    tests: Vec<TestFunction>,
    blocks: Vec<TestBlock>,
}

/// Finds the tests of the entry package.
pub fn load_tests(
    path: impl AsRef<Path>,
    project_root: Option<&Path>,
) -> Result<(Option<TestProgram>, Vec<Diagnostic>), CompileError> {
    let (mut graph, diagnostics) = load_package_graph_with_root(path, project_root, true)?;
    if !diagnostics.is_empty() {
        return Ok((None, diagnostics));
    }

    let (tests, diagnostics) = discover_test_functions(&graph);
    if !diagnostics.is_empty() {
        return Ok((None, diagnostics));
    }

    let (blocks, diagnostics) = take_test_blocks(&mut graph);
    if !diagnostics.is_empty() {
        return Ok((None, diagnostics));
    }
    if tests.is_empty() && blocks.is_empty() {
        return Err(CompileError::Internal("no tests found".to_string()));
    }

    Ok((
        Some(TestProgram {
            graph,
            tests,
            blocks,
        }),
        Vec::new(),
    ))
}

impl TestProgram {
    /// The names of the tests in the order in which they run.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let tests = self.tests.iter().map(|test| test.name.as_str());
        tests.chain(self.blocks.iter().map(|block| block.name.as_str()))
    }

    /// Compiles a program that runs the tests and saves which of them passed in
    /// `results`. A test that is `cached` is only reported.
    pub fn compile(
        &self,
        target_triple: Option<&str>,
        cached: &[bool],
        results: &Path,
    ) -> Result<(Option<Unit>, Vec<Diagnostic>), CompileError> {
        let Some(results) = results.to_str() else {
            return Err(CompileError::Internal(format!(
                "the path {results:?} is not valid UTF-8"
            )));
        };
        let mut graph = self.graph.clone();
        inject_test_runner(&mut graph, |package| {
            generate_test_main(package, &self.tests, &self.blocks, cached, results)
        })?;
        compile_graph(&graph, target_triple)
    }

    /// A fingerprint for each test, from the IR of a runner without cached
    /// tests. Equal fingerprints mean equal results. `None` marks a test whose
    /// result can change without a change to the program.
    pub fn fingerprints(&self, unit: &Unit) -> Vec<Option<String>> {
        let module = Module::parse(&unit.ir);
        let package = self
            .graph
            .packages
            .get(&self.graph.entry)
            .map_or("", |package| package.name.as_str());
        let tests = self.tests.iter().map(|test| {
            module.fingerprint(&[
                format!("yar.{package}.{}", test.name),
                "yar.testing.new".to_string(),
                "yar.testing.T.has_failed".to_string(),
            ])
        });
        let blocks = self
            .blocks
            .iter()
            .map(|block| module.fingerprint(&[format!("yar.{package}.{}_run", block.function)]));
        tests.chain(blocks).collect()
    }
}

fn compile_graph(
    graph: &PackageGraph,
    target_triple: Option<&str>,
) -> Result<(Option<Unit>, Vec<Diagnostic>), CompileError> {
    let (checked, diagnostics) = check_graph(graph);
    let Some(checked) = checked else {
        return Ok((None, diagnostics));
    };

    let unit = checked.emit_llvm(target_triple)?;
    Ok((Some(unit), diagnostics))
}

/// Gives a package other than `main` the function that the checker expects.
pub(crate) fn add_library_main(graph: &mut PackageGraph) {
    let Some(entry) = graph.packages.get_mut(&graph.entry) else {
        return;
    };
    if entry.name == "main" {
        return;
    }
    let (program, _) = parse_file("", "package main\nfn main() i32 { return 0 }\n");
    entry.functions.extend(program.functions.clone());
    if let Some(file) = entry.files.first_mut() {
        file.functions.extend(program.functions);
    }
}

fn check_graph(graph: &PackageGraph) -> (Option<CheckedProgram>, Vec<Diagnostic>) {
    let (lowered, diagnostics) = lower_package_graph(graph);
    if !diagnostics.is_empty() {
        return (None, diagnostics);
    }

    let (mono, diagnostics) = monomorphize_program(&lowered);
    if !diagnostics.is_empty() {
        return (None, diagnostics);
    }

    let (info, diagnostics) = check_program(&mono);
    if !diagnostics.is_empty() {
        return (None, diagnostics);
    }

    (
        Some(CheckedProgram {
            program: mono,
            info,
        }),
        Vec::new(),
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TestFunction {
    name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TestBlock {
    name: String,
    function: String,
    inputs: Vec<TestInput>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TestInput {
    name: String,
    generator: Option<&'static str>,
}

/// Moves the entry package's `test` blocks into its functions so that the
/// ordinary pipeline checks and compiles them.
pub(crate) fn take_test_blocks(graph: &mut PackageGraph) -> (Vec<TestBlock>, Vec<Diagnostic>) {
    let mut blocks = Vec::new();
    let mut diagnostics = List::default();
    let Some(entry) = graph.packages.get_mut(&graph.entry) else {
        return (blocks, Vec::new());
    };
    for file in &mut entry.files {
        for mut test in std::mem::take(&mut file.tests) {
            if blocks
                .iter()
                .any(|block: &TestBlock| block.name == test.name)
            {
                diagnostics.add(
                    test.name_pos.clone(),
                    format!("test {:?} is already declared", test.name),
                );
            }
            let mut inputs = Vec::new();
            for param in &mut test.function.params {
                let type_name = param.type_ref.to_string();
                let generator = match type_name.as_str() {
                    "i32" => Some("any_i32"),
                    "i64" => Some("any_i64"),
                    "bool" => Some("any_bool"),
                    "str" => Some("any_str"),
                    "[]i32" => Some("any_i32s"),
                    "[]i64" => Some("any_i64s"),
                    "[]str" => Some("any_strs"),
                    "*testing.Gen" => None,
                    _ => {
                        diagnostics.add(
                            param.type_ref.pos.clone(),
                            format!(
                                "cannot generate test input of type {type_name}; use bool, i32, i64, str, []i32, []i64, []str, or *testing.Gen"
                            ),
                        );
                        continue;
                    }
                };
                param.moved = generator.is_some();
                inputs.push(TestInput {
                    name: param.name.clone(),
                    generator,
                });
            }
            test.function.name = format!("yar_test_block_{}", blocks.len());
            blocks.push(TestBlock {
                name: test.name,
                function: test.function.name.clone(),
                inputs,
            });
            file.functions.push(test.function.clone());
            entry.functions.push(test.function);
        }
    }
    (blocks, diagnostics.items())
}

fn yar_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub(crate) fn discover_test_functions(
    graph: &PackageGraph,
) -> (Vec<TestFunction>, Vec<Diagnostic>) {
    let Some(entry) = graph.packages.get(&graph.entry) else {
        return (Vec::new(), Vec::new());
    };
    let has_testing_import = entry.imports.iter().any(is_testing_import);

    let mut tests = Vec::new();
    let mut diagnostics = List::default();
    for file in &entry.files {
        if !is_test_file(file) {
            continue;
        }
        for function in &file.functions {
            if !function.name.starts_with("test_") {
                continue;
            }
            if validate_test_function(function, has_testing_import, &mut diagnostics) {
                tests.push(TestFunction {
                    name: function.name.clone(),
                });
            }
        }
    }
    (tests, diagnostics.items())
}

fn is_testing_import(import: &PackageImport) -> bool {
    import.path == TESTING_IMPORT_PATH
        && matches!(&import.target.source, SourceId::Stdlib)
        && import.target.subpath == "testing"
}

pub(crate) fn is_test_file(program: &Program) -> bool {
    program.package_pos.file.ends_with("_test.yar")
}

fn validate_test_function(
    function: &FunctionDecl,
    has_testing_import: bool,
    diagnostics: &mut List,
) -> bool {
    let mut valid = true;
    let diagnostic = |message: String, diagnostics: &mut List| {
        diagnostics.add(function.name_pos.clone(), message);
    };
    if function.receiver.is_some() {
        valid = false;
        diagnostic(
            format!("test function {:?} must not have a receiver", function.name),
            diagnostics,
        );
    }
    if !function.type_params.is_empty() {
        valid = false;
        diagnostic(
            format!(
                "test function {:?} must not have type parameters",
                function.name
            ),
            diagnostics,
        );
    }
    if function.params.len() != 1 {
        valid = false;
        diagnostic(
            format!(
                "test function {:?} must have exactly one parameter",
                function.name
            ),
            diagnostics,
        );
    } else if !is_testing_parameter(&function.params[0].type_ref) {
        valid = false;
        diagnostic(
            format!(
                "test function {:?} parameter must have type *testing.T",
                function.name
            ),
            diagnostics,
        );
    }
    if !is_void_type(&function.return_type) {
        valid = false;
        diagnostic(
            format!("test function {:?} must return void", function.name),
            diagnostics,
        );
    }
    if function.return_is_bang {
        valid = false;
        diagnostic(
            format!("test function {:?} must not be errorable", function.name),
            diagnostics,
        );
    }
    if !has_testing_import {
        valid = false;
        diagnostic(
            format!(
                "test function {:?} requires import \"std/testing\"",
                function.name
            ),
            diagnostics,
        );
    }
    valid
}

fn is_testing_parameter(param_type: &crate::ast::TypeRef) -> bool {
    if param_type.kind != TypeRefKind::Pointer {
        return false;
    }
    let Some(elem) = param_type.elem.as_deref() else {
        return false;
    };
    elem.kind == TypeRefKind::Named && elem.name == "testing.T" && elem.type_args.is_empty()
}

fn is_void_type(return_type: &crate::ast::TypeRef) -> bool {
    return_type.kind == TypeRefKind::Named
        && return_type.name == "void"
        && return_type.type_args.is_empty()
}

pub(crate) const TEST_RUNNER_FILE: &str = "<generated test runner>";

fn generate_test_main(
    package_name: &str,
    tests: &[TestFunction],
    blocks: &[TestBlock],
    cached: &[bool],
    results: &str,
) -> String {
    let mut src = format!("package {package_name}\n\nimport \"{TESTING_IMPORT_PATH}\"\n\n");
    let is_cached = |index: usize| cached.get(index).copied().unwrap_or_default();
    let report_cached = |name: &str| {
        let line = yar_string(&format!("PASS: {name} (cached)\n"));
        format!("\n    print({line})\n    passed = passed + 1\n")
    };

    for (index, block) in blocks.iter().enumerate() {
        if is_cached(tests.len() + index) {
            continue;
        }
        let function = &block.function;
        if block.inputs.is_empty() {
            src.push_str(&format!(
                r#"fn {function}_run() str {{
    failure := {function}() or |err| {{
        return "unexpected error: " + to_str(err)
    }}
    return failure
}}

"#
            ));
            continue;
        }
        let mut args = Vec::new();
        let mut draws = String::new();
        for (index, input) in block.inputs.iter().enumerate() {
            let Some(generator) = input.generator else {
                args.push("gen".to_string());
                continue;
            };
            draws.push_str(&format!(
                "    input{index} := gen.{generator}({})\n",
                yar_string(&input.name)
            ));
            args.push(format!("input{index}"));
        }
        src.push_str(&format!(
            r#"fn {function}_property(gen *testing.Gen) !str {{
{draws}    return {function}({})
}}

fn {function}_run() str {{
    return testing.falsify({function}_property)
}}

"#,
            args.join(", ")
        ));
    }

    src.push_str("fn main() i32 {\n    passed := 0\n    failed := 0\n    results := \"\"\n");
    for (index, test) in tests.iter().enumerate() {
        let name = &test.name;
        if is_cached(index) {
            src.push_str(&report_cached(name));
            continue;
        }
        src.push_str(&format!(
            r#"
    t{index} := testing.new("{name}")
    {name}(t{index})
    if t{index}.has_failed() {{
        print("FAIL: {name}\n")
        i{index} := 0
        for i{index} < t{index}.message_count() {{
            print("    " + t{index}.message(i{index}) + "\n")
            i{index} = i{index} + 1
        }}
        failed = failed + 1
        results = results + "0"
    }} else {{
        print("PASS: {name}\n")
        passed = passed + 1
        results = results + "1"
    }}
"#
        ));
    }
    for (index, block) in blocks.iter().enumerate() {
        let function = &block.function;
        if is_cached(tests.len() + index) {
            src.push_str(&report_cached(&block.name));
            continue;
        }
        let name = yar_string(&block.name);
        src.push_str(&format!(
            r#"
    b{index} := {function}_run()
    if b{index} == "" {{
        print("PASS: " + {name} + "\n")
        passed = passed + 1
        results = results + "1"
    }} else {{
        print("FAIL: " + {name} + "\n    " + b{index} + "\n")
        failed = failed + 1
        results = results + "0"
    }}
"#
        ));
    }
    src.push_str(&format!(
        "\n    testing.system_save_results({}, results)",
        yar_string(results)
    ));
    src.push_str(
        r#"
    print("\n" + to_str(passed) + " passed, " + to_str(failed) + " failed\n")
    if failed > 0 {
        return 1
    }
    return 0
}
"#,
    );
    src
}

fn inject_test_runner(
    graph: &mut PackageGraph,
    generate: impl FnOnce(&str) -> String,
) -> Result<(), CompileError> {
    let entry_path = graph.entry.clone();
    let Some(entry_package) = graph.packages.get(&entry_path) else {
        return Err(CompileError::Internal(format!(
            "entry package {entry_path:?} not found"
        )));
    };
    let runner_src = generate(&entry_package.name);
    let (runner, diagnostics) = parse_file(TEST_RUNNER_FILE, &runner_src);
    if !diagnostics.is_empty() {
        return Err(CompileError::Internal(format!(
            "generated test runner failed to parse: {diagnostics:?}"
        )));
    }

    let runner_imports = runner.imports.clone();
    let new_imports = runner_imports
        .iter()
        .filter_map(|decl| {
            entry_package
                .imports
                .iter()
                .find(|import| import.path == decl.path && is_testing_import(import))
                .map(|import| PackageImport {
                    name: import.name.clone(),
                    path: decl.path.clone(),
                    target: import.target.clone(),
                    decl: decl.clone(),
                })
        })
        .collect::<Vec<_>>();

    let Some(entry_package) = graph.packages.get_mut(&entry_path) else {
        return Err(CompileError::Internal(format!(
            "entry package {entry_path:?} not found"
        )));
    };

    for file in &mut entry_package.files {
        file.functions
            .retain(|function| function.name != "main" || function.receiver.is_some());
    }
    entry_package
        .functions
        .retain(|function| function.name != "main" || function.receiver.is_some());

    for import in new_imports {
        if entry_package
            .imports
            .iter()
            .any(|existing| existing.path == import.path)
        {
            continue;
        }
        entry_package.imports.push(import);
    }

    entry_package.functions.extend(runner.functions.clone());
    entry_package.files.push(runner);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::load_package_graph;

    #[test]
    fn compiles_entry_path_to_ir() {
        let root = repo_root();
        let (unit, diagnostics) = compile_path(
            root.join("testdata/hello/main.yar"),
            &CompileOptions::default(),
        )
        .unwrap();

        assert_eq!(diagnostics, Vec::new());
        let unit = unit.unwrap();
        assert!(unit.ir.contains("define i32 @main(i32 %argc, ptr %argv)"));
    }

    #[test]
    fn compile_options_emit_target_triple() {
        let root = repo_root();
        let options = CompileOptions {
            target_triple: Some("x86_64-unknown-linux-gnu".to_string()),
            project_root: None,
        };
        let (unit, diagnostics) =
            compile_path(root.join("testdata/hello/main.yar"), &options).unwrap();

        assert_eq!(diagnostics, Vec::new());
        let unit = unit.unwrap();
        assert!(
            unit.ir
                .contains("target triple = \"x86_64-unknown-linux-gnu\"")
        );
    }

    #[test]
    fn wasm_programs_use_the_wasm_entry_symbol_and_32_bit_pointers() {
        let entry = temp_dir("yar-rust-wasm-layout").join("main.yar");
        std::fs::write(
            &entry,
            "package main\n\nstruct Item {\n    n i32\n}\n\nfn main() i32 {\n    items := map[i32]*Item{}\n    items[1] = &Item{n: 0}\n    return len(items) - 1\n}\n",
        )
        .unwrap();
        let ir = |target: &str| {
            let options = CompileOptions {
                target_triple: Some(target.to_string()),
                project_root: None,
            };
            let (unit, diagnostics) = compile_path(&entry, &options).unwrap();
            assert_eq!(diagnostics, Vec::new());
            unit.unwrap().ir
        };

        let wasm = ir("wasm32-wasip1");
        assert!(wasm.contains("define i32 @__main_argc_argv(i32 %argc, ptr %argv)"));
        assert!(!wasm.contains("define i32 @main("));
        assert!(wasm.contains("@yar_map_new(i32 1, i32 4, i32 4,"));
        assert!(ir("x86_64-unknown-linux-gnu").contains("@yar_map_new(i32 1, i32 4, i32 8,"));
    }

    #[test]
    fn compile_options_select_an_explicit_project_root() {
        let root = temp_dir("yar-rust-explicit-project-root");
        let inner = root.join("inner");
        let entry = inner.join("app");
        write_source(
            &root.join("yar.toml"),
            r#"[package]
name = "outer"
"#,
        );
        write_source(
            &inner.join("yar.toml"),
            r#"[package]
name = "inner"
"#,
        );
        write_source(
            &root.join("shared/shared.yar"),
            "package shared\n\npub fn value() i32 { return 0 }\n",
        );
        write_source(
            &entry.join("main.yar"),
            "package main\n\nimport \"shared\"\n\nfn main() i32 { return shared.value() }\n",
        );
        let options = CompileOptions {
            project_root: Some(root),
            ..CompileOptions::default()
        };

        let (unit, diagnostics) = compile_path(&entry, &options).unwrap();

        assert_eq!(diagnostics, Vec::new());
        assert!(unit.is_some());
    }

    #[test]
    fn discovers_test_functions_for_fixture() {
        let root = repo_root();
        let (graph, diagnostics) =
            load_package_graph(root.join("testdata/testing_basic"), true).unwrap();

        assert_eq!(diagnostics, Vec::new());
        let names = discover_test_functions(&graph)
            .0
            .into_iter()
            .map(|test| test.name)
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            vec![
                "test_add",
                "test_greet",
                "test_divide",
                "test_divide_by_zero",
                "test_bool_assertions",
            ]
        );
    }

    #[test]
    fn does_not_discover_tests_bound_to_a_local_testing_package() {
        let root = temp_dir("yar-rust-local-testing-package");
        write_source(
            &root.join("main.yar"),
            r#"package main

fn main() i32 {
    return 0
}
"#,
        );
        write_source(
            &root.join("main_test.yar"),
            r#"package main

import "testing"

fn test_local(t *testing.T) void {
    return
}
"#,
        );
        write_source(
            &root.join("testing/testing.yar"),
            r#"package testing

pub struct T {}
"#,
        );

        let (graph, diagnostics) = load_package_graph(&root, true).unwrap();

        assert_eq!(diagnostics, Vec::new());
        let (tests, diagnostics) = discover_test_functions(&graph);
        assert!(tests.is_empty());
        assert_eq!(
            diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>(),
            vec!["test function \"test_local\" requires import \"std/testing\""]
        );
    }

    #[test]
    fn generates_test_runner_source() {
        let source = generate_test_main(
            "main",
            &[
                TestFunction {
                    name: "test_add".to_string(),
                },
                TestFunction {
                    name: "test_sub".to_string(),
                },
            ],
            &[],
            &[true, false],
            "/tmp/results",
        );

        assert!(source.contains("package main"));
        assert!(source.contains("import \"std/testing\""));
        assert!(source.contains("PASS: test_add (cached)"));
        assert!(!source.contains("test_add(t0)"));
        assert!(source.contains("test_sub(t1)"));
    }

    fn compile_tests(path: &Path) -> (Option<Unit>, Vec<Diagnostic>) {
        let (tests, diagnostics) = load_tests(path, None).unwrap();
        match tests {
            Some(tests) => tests.compile(None, &[], Path::new("/tmp/results")).unwrap(),
            None => (None, diagnostics),
        }
    }

    #[test]
    fn compiles_test_path_to_ir() {
        let root = repo_root();
        let (unit, diagnostics) = compile_tests(&root.join("testdata/testing_basic"));

        assert_eq!(diagnostics, Vec::new());
        let unit = unit.unwrap();
        assert!(unit.ir.contains("define i32 @main(i32 %argc, ptr %argv)"));
        assert!(unit.ir.contains("PASS: test_add"));
    }

    #[test]
    fn diagnoses_every_malformed_test_declaration() {
        let root = temp_dir("yar-rust-malformed-tests");
        write_source(
            &root.join("main.yar"),
            "package main\n\nstruct Suite {}\n\nfn main() i32 { return 0 }\n",
        );
        write_source(
            &root.join("main_test.yar"),
            r#"package main

import "std/testing"

fn test_valid(t *testing.T) void { return }
fn (s *Suite) test_method(t *testing.T) void { return }
fn test_generic[V](t *testing.T) void { return }
fn test_no_parameter() void { return }
fn test_wrong_parameter(value i32) void { return }
fn test_generic_parameter(t *testing.T[i32]) void { return }
fn test_wrong_return(t *testing.T) i32 { return 0 }
fn test_generic_return(t *testing.T) void[i32] { return }
fn test_errorable(t *testing.T) !void { return error.Failed }
fn (s *Suite) test_many_problems[V]() !i32 { return error.Failed }
"#,
        );

        let (unit, diagnostics) = compile_tests(&root);

        assert!(unit.is_none());
        assert_eq!(
            diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>(),
            vec![
                "test function \"test_method\" must not have a receiver",
                "test function \"test_generic\" must not have type parameters",
                "test function \"test_no_parameter\" must have exactly one parameter",
                "test function \"test_wrong_parameter\" parameter must have type *testing.T",
                "test function \"test_generic_parameter\" parameter must have type *testing.T",
                "test function \"test_wrong_return\" must return void",
                "test function \"test_generic_return\" must return void",
                "test function \"test_errorable\" must not be errorable",
                "test function \"test_many_problems\" must not have a receiver",
                "test function \"test_many_problems\" must not have type parameters",
                "test function \"test_many_problems\" must have exactly one parameter",
                "test function \"test_many_problems\" must return void",
                "test function \"test_many_problems\" must not be errorable",
            ]
        );
        assert!(diagnostics.iter().all(|diagnostic| {
            diagnostic.pos.file.ends_with("main_test.yar") && diagnostic.pos.column > 0
        }));
    }

    fn check_messages(name: &str, source: &str) -> Vec<String> {
        let root = temp_dir(name);
        write_source(&root.join("main.yar"), source);
        let (_, diagnostics) = check_path_with_tests(&root, None).unwrap();
        diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect()
    }

    #[test]
    fn diagnoses_unbound_and_invalid_services() {
        assert_eq!(
            check_messages(
                "yar-rust-service-diagnostics",
                r#"package main

interface A { a() i32 }
struct S {}
fn (s S) a() i32 { return 1 }
fn use_a() i32 needs { A } { return A.a() }
fn twice() i32 needs { A, A } { return A.a() }
fn concrete() i32 needs { S } { return 1 }
fn unbound_value() i32 { f := use_a return f() }
fn ended() i32 { provide { A = S{} } { use_a() } return use_a() }
pub fn unlisted() i32 { return unbound_value() }
fn partly() i32 needs { B } { return A.a() + B.b() }
interface B { b() i32 }
fn main() i32 { provide { A = S{} } { ended() } return ended() }
"#,
            ),
            [
                "service \"A\" is already declared",
                "service \"S\" must be an interface",
                "function \"unlisted\" must declare needs { A }: unlisted -> unbound_value -> use_a -> main.A",
                "function \"partly\" must declare needs { B, A }: partly -> main.A",
                "service \"main.A\" has no provider here: main -> ended -> use_a -> main.A; bind it with provide",
            ]
        );
        assert_eq!(
            check_messages(
                "yar-rust-service-type-diagnostics",
                r#"package main

interface A { a() i32 }
fn use_a() i32 needs { A } { return A.a() }
fn main() i32 { provide { A = 3 } { return use_a() } }
"#,
            ),
            ["type \"untyped-int\" does not satisfy interface \"A\" (missing method \"a\")"]
        );
        assert_eq!(
            check_messages(
                "yar-rust-service-method-diagnostics",
                "package main\n\ninterface A { a() i32 }\nstruct S {}\nfn (s S) b() i32 needs { A } { return 1 }\nfn main() i32 { return 0 }\n",
            ),
            [
                "methods cannot declare needs; keep the service in a struct field or take it as a parameter"
            ]
        );
    }

    #[test]
    fn services_have_no_back_door() {
        let root = temp_dir("yar-service-back-doors");
        write_source(
            &root.join("lib/lib.yar"),
            r#"package lib

import "std/sql"

pub fn write() void {
    var files fs.Write = fs.DiskWrite{}
    var out stdio.Out = stdio.SystemOut{}
}

fn show() void { print("x") }
"#,
        );
        write_source(
            &root.join("main.yar"),
            r#"package main

import "lib"
import "std/testing"

pub fn again() i32 { return main() }
fn main() i32 { lib.write() return 0 }
"#,
        );
        write_source(
            &root.join("a_test.yar"),
            r#"package main

import "std/testing"

fn test_real(t *testing.T) void { return }
pub fn borrowed(t *testing.T) void { test_real(t) }
"#,
        );
        let (_, found) = check_path_with_tests(&root, None).unwrap();
        let found = found
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect::<Vec<_>>();
        for expected in [
            "unknown type \"fs.Write\"",
            "unknown type \"fs.DiskWrite\"",
            "unknown type \"stdio.Out\"",
            "unknown type \"stdio.SystemOut\"",
            "function \"main\" cannot be called, because it receives the real services; move its code to another function",
            "function \"test_real\" cannot be called, because it receives the real services; move its code to another function",
        ] {
            assert!(
                found.iter().any(|message| message == expected),
                "{expected}\n{found:?}"
            );
        }
    }

    #[test]
    fn a_library_can_have_a_main_that_prints() {
        let root = temp_dir("yar-library-main");
        write_source(
            &root.join("lib/lib.yar"),
            "package lib\n\nfn main() i32 { print(\"x\") return 0 }\npub fn one() i32 { return 1 }\n",
        );
        write_source(
            &root.join("main.yar"),
            "package main\n\nimport \"lib\"\n\nfn main() i32 { return lib.one() }\n",
        );
        assert_eq!(check_path_with_tests(&root, None).unwrap().1, Vec::new());
    }

    #[test]
    fn a_package_can_have_the_name_of_a_library_package() {
        let root = temp_dir("yar-package-stdio");
        write_source(
            &root.join("stdio.yar"),
            "package stdio\n\npub interface Out { other() void }\nfn show() void { print(\"x\") }\n",
        );
        assert_eq!(check_path_with_tests(&root, None).unwrap().1, Vec::new());
    }

    #[test]
    fn messages_hide_the_service_arguments() {
        assert_eq!(
            check_messages(
                "yar-service-arguments",
                r#"package main

interface Store { put(s str) void }
struct Mem { items []str }
fn (m Mem) put(s str) void { return }
fn add(s str) void { Store.put(s) }
fn show(n i32) void { print("${n}") }
fn background() void { t := spawn fn() void { add("x") }() }
fn main() i32 {
    show()
    show("a")
    provide { Store = Mem{items: []str{}} } { background() }
    return 0
}
"#,
            ),
            [
                "function \"show\" expects 1 arguments, got 0",
                "argument 1 to \"show\" must be i32, got str",
                "spawned closure capture \"main.Store\" cannot cross a task boundary: type \"Store\" is not share-safe, because \"Mem\" can have state that a copy does not share",
            ]
        );
    }

    #[test]
    fn the_outside_is_out_of_reach_without_a_service() {
        assert_eq!(
            check_messages(
                "yar-rust-direct-access",
                r#"package main

import "std/crypto"
import "std/fs"
import "std/process"
import "std/testing"
import "std/time"

struct Box {}
fn (b Box) show() void { print("x") }
fn (b Box) through() void { hello() }
fn hello() void { print("hello") }
fn round(n i32) i32 {
    if n > 0 { return trip(n - 1) }
    fs.Read.read_file("a") or |err| { return 1 }
    return 0
}
fn trip(n i32) i32 { return round(n) }
fn main() i32 {
    fs.write_file("a", "b")
    value := fs.remove_all
    time.sleep(time.nanoseconds(1))
    clock := time.system_clock()
    process.args()
    crypto.system_random()
    testing.system_save_results("a", "b")
    hello()
    return round(1)
}
"#,
            ),
            [
                "a method cannot use service \"stdio.Out\"; keep the service in a struct field or take it as a parameter, and bind it with provide",
                "a method cannot use service \"stdio.Out\", which hello needs; keep the service in a struct field or take it as a parameter, and bind it with provide",
                "fs.write_file is not available, because it reaches outside the program without a service; call fs.Write.write_file",
                "fs.remove_all is not available, because it reaches outside the program without a service; call fs.Write.remove_all",
                "time.sleep is not available, because it reaches outside the program without a service; call time.Clock.sleep",
                "time.system_clock is not available, because it reaches outside the program without a service; use time.Clock",
                "process.args is only for the library; call env.Read.args",
                "crypto.system_random is not available, because it reaches outside the program without a service; use crypto.Random",
                "testing.system_save_results is only for the library",
                "function \"main\" must declare needs { fs.Read }: main -> round -> fs.Read",
            ]
        );
    }

    #[test]
    fn a_test_lists_the_real_services_that_it_uses() {
        let root = temp_dir("yar-rust-test-needs");
        let check = |clause: &str| {
            write_source(
                &root.join("main.yar"),
                &format!(
                    "package main\n\nimport \"std/fs\"\n\nfn main() i32 {{ return 0 }}\ntest \"a\" (n i32) {clause}{{ print(\"a\") assert len(fs.Read.read_file(\"a\")?) == n }}\n"
                ),
            );
            let (_, found) = check_path_with_tests(&root, None).unwrap();
            found
                .into_iter()
                .map(|diagnostic| diagnostic.message)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            check(""),
            ["this test must declare needs { fs.Read }: test -> fs.Read"]
        );
        assert_eq!(check("needs { fs.Read } "), Vec::<String>::new());
    }

    #[test]
    fn diagnoses_invalid_test_blocks_races_and_derives() {
        for (source, message) in [
            (
                "test \"a\" { return 1 }",
                "a test block cannot return a value",
            ),
            (
                "test \"a\" { return }\ntest \"a\" { return }",
                "test \"a\" is already declared",
            ),
            (
                "test \"a\" (m map[str]i32) { return }",
                "cannot generate test input of type map[str]i32; use bool, i32, i64, str, []i32, []i64, []str, or *testing.Gen",
            ),
            (
                "fn f() void { return }\nfn g() void { x := race void { spawn f() } }",
                "race requires a result type; use !void for tasks without a value",
            ),
            (
                "test \"a ${1}\" { return }",
                "a test name must be a string literal without interpolation",
            ),
            (
                "@derive(json)\nstruct A {}",
                "@derive(json) requires import \"std/json\"",
            ),
            (
                "@derive(toml)\nstruct A {}",
                "unknown attribute @derive(toml); the supported attributes are @derive(json), @derive(cli), @derive(sql), and @derive(http)",
            ),
            (
                "@derive(json)\nfn f() void { return }",
                "@derive applies only to a struct declaration",
            ),
        ] {
            let messages = check_messages(
                "yar-rust-new-syntax-diagnostics",
                &format!("package main\n\n{source}\nfn main() i32 {{ return 0 }}\n"),
            );
            assert_eq!(messages, [message], "{source}");
        }
        assert_eq!(
            check_messages(
                "yar-rust-derive-named-type-diagnostics",
                "package main\nimport \"std/json\"\nenum Color { Red Green }\n@derive(json)\nstruct A { colors []Color }\nfn main() i32 { return 0 }\n",
            ),
            [
                "@derive(json) does not support field \"colors\" of type []Color; Color needs a to_json method and a color_from_json function",
            ]
        );
        assert_eq!(
            check_messages(
                "yar-rust-derive-type-diagnostics",
                "package main\nimport \"std/json\"\n@derive(json)\nstruct A { f fn() void }\n@derive(json)\nstruct B[T] { t T }\nfn main() i32 { return 0 }\n",
            ),
            [
                "@derive(json) does not support field \"f\" of type fn() void",
                "@derive(json) does not support generic structs",
            ]
        );
        assert_eq!(
            check_messages(
                "yar-rust-derive-cli-diagnostics",
                "package main\nimport \"std/cli\"\n@derive(cli)\nstruct A { tags [][]str }\n@derive(cli)\nstruct B { files []str name str }\n@derive(cli)\nstruct C { help bool }\n@derive(cli)\nstruct D { quiet *bool }\nfn main() i32 { return 0 }\n",
            ),
            [
                "@derive(cli) does not support field \"tags\" of type [][]str",
                "@derive(cli) does not support field \"name\" of type str; no argument can follow a slice, which takes all that are left",
                "@derive(cli) does not support field \"help\" of type bool; --help is built in",
                "@derive(cli) does not support field \"quiet\" of type *bool",
            ]
        );
        for (source, message) in [
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\na() !void\n}\nfn main() i32 { return 0 }\n",
                "@derive(http) needs a route for method \"a\", such as @get(\"/a\")",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"a\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "route \"a\" must start with \"/\"",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/a b\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "route \"/a b\" has the invalid segment \"a b\"",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/{x...}/b\")\na(x str) !void\n}\nfn main() i32 { return 0 }\n",
                "route \"/{x...}/b\" can have \"...\" only in the last segment",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/{x}\")\na(x str) !void\n@get(\"/{y}\")\nb(y i32) !void\n}\nfn main() i32 { return 0 }\n",
                "@get(\"/{y}\") matches the same requests as an earlier route",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/{x}\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "the route of method \"a\" has {x}, but the method has no parameter \"x\"",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/{x}\")\na(x bool) !void\n}\nfn main() i32 { return 0 }\n",
                "@derive(http) does not support parameter \"x\" of type bool; a path has text and integers",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/\")\na(x []str) !void\n}\nfn main() i32 { return 0 }\n",
                "@derive(http) does not support parameter \"x\" of type []str; a GET request has no body",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@post(\"/\")\na(x []str, y []str) !void\n}\nfn main() i32 { return 0 }\n",
                "@derive(http) does not support parameter \"y\" of type []str; a request has only one body",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/\")\na() i32\n}\nfn main() i32 { return 0 }\n",
                "@derive(http) needs an error result for method \"a\": a call can fail, so use !i32",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/\")\na() !chan[i32]\n}\nfn main() i32 { return 0 }\n",
                "@derive(http) does not support result type chan[i32] of method \"a\"",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@get(\"/\")\n@post(\"/\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "a method can have only one route",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\ninterface A {\n@head(\"/\")\n@get(\"/\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "unknown attribute @head; a method can have @get, @post, @put, @patch, or @delete",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\n@status(200, error.E)\ninterface A {\n@get(\"/\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "@status needs a code from 400 to 599, but has 200",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@derive(http)\n@status(404, error.E)\n@status(409, error.E)\ninterface A {\n@get(\"/\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "error.E already has a status",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n\ninterface A {\n@get(\"/\")\na() !void\n}\nfn main() i32 { return 0 }\n",
                "@get requires @derive(http) on the interface",
            ),
            (
                "package main\nimport \"std/http\"\nimport \"std/json\"\nerror E\nenum Color { Red Green }\n@status(404, error.E)\ninterface A {\na() !void\n}\nfn main() i32 { return 0 }\n",
                "@status requires @derive(http)",
            ),
        ] {
            assert_eq!(
                check_messages("yar-rust-derive-http-diagnostics", source),
                [message],
                "{source}"
            );
        }
        assert_eq!(
            check_messages(
                "yar-rust-derive-sql-diagnostics",
                "package main\nimport \"std/sql\"\n@derive(sql)\nstruct A { tags []str }\nfn main() i32 { return 0 }\n",
            ),
            ["@derive(sql) does not support field \"tags\" of type []str"]
        );
    }

    #[test]
    fn compiles_character_literals_to_i32_constants() {
        let root = temp_dir("yar-rust-char-literals");
        write_source(
            &root.join("main.yar"),
            r#"package main

fn main() i32 {
    if 'a' != 97 { return 1 }
    if '\n' != 10 { return 2 }
    if '\t' != 9 { return 3 }
    if '\\' != 92 { return 4 }
    if '\'' != 39 { return 5 }
    var x i32 = 'z'
    if x != 122 { return 6 }
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert_eq!(diagnostics, Vec::new());
        let ir = unit.unwrap().ir;
        assert!(ir.contains("icmp ne i32 97, 97"));
        assert!(ir.contains("icmp ne i32 10, 10"));
        assert!(ir.contains("icmp ne i32 9, 9"));
        assert!(ir.contains("icmp ne i32 92, 92"));
        assert!(ir.contains("icmp ne i32 39, 39"));
        assert!(ir.contains("store i32 122"));
    }

    #[test]
    fn compile_path_rejects_unexported_imported_function() {
        let root = temp_dir("yar-rust-unexported-function");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "lib"

fn main() i32 {
    return lib.hidden()
}
"#,
        );
        write_source(
            &root.join("lib/lib.yar"),
            r#"package lib

fn hidden() i32 {
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "package \"lib\" does not export function \"hidden\"",
        );
    }

    #[test]
    fn compile_path_enforces_error_declarations_and_visibility() {
        let root = temp_dir("yar-rust-error-visibility");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "lib"

fn unknown_local() error {
    return error.Typo
}

fn private_import() error {
    return lib.PrivateFailure
}

fn missing_import() error {
    return lib.MissingFailure
}

fn public_import() error {
    return lib.PublicFailure
}

fn main() i32 {
    return 0
}
"#,
        );
        write_source(
            &root.join("lib/lib.yar"),
            r#"package lib

error PrivateFailure
pub error PublicFailure
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        let messages = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>();
        assert!(messages.contains(&"error \"Typo\" is not declared in package \"main\""));
        assert!(messages.contains(&"package \"lib\" does not export error \"PrivateFailure\""));
        assert!(messages.contains(&"package \"lib\" does not declare error \"MissingFailure\""));
        assert_eq!(messages.len(), 3, "unexpected diagnostics: {diagnostics:?}");
    }

    #[test]
    fn compile_path_rejects_spawning_embedded_resource_values() {
        let root = temp_dir("yar-rust-spawn-resource");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "std/fs"

fn consume(file fs.File) void {
    return
}

fn main() i32 needs { fs.Read } {
    file := fs.Read.open_read("missing") or |_| {
        return 0
    }
    taskgroup []void {
        spawn consume(file)
    }
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "spawn argument 1 cannot cross a task boundary: resource type \"fs.File\" is not share-safe",
        );
    }

    #[test]
    fn compile_path_rejects_raw_stdlib_network_handles() {
        let root = temp_dir("yar-rust-private-net-handles");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "std/net"

fn main() !i32 {
    listener := net.listen("127.0.0.1", 0)?
    net.close_listener(listener)?
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "package \"net\" does not export function \"listen\"",
        );
        assert_diag_contains(
            &diagnostics,
            "package \"net\" does not export function \"close_listener\"",
        );
    }

    #[test]
    fn compile_path_allows_typed_network_handles_across_task_boundaries() {
        let root = temp_dir("yar-rust-share-safe-net-handles");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "std/net"

fn inspect_listener(listener net.Listener) i32 {
    return 0
}

fn inspect_conn(conn net.Conn) i32 {
    return 0
}

fn main() !i32 needs { net.Connect, net.Listen } {
    listener := net.Listen.listen_stream("127.0.0.1", 0)?
    conn := net.Connect.connect_stream("127.0.0.1", 1) or |_| {
        return 0
    }
    taskgroup []i32 {
        spawn inspect_listener(listener)
        spawn inspect_conn(conn)
    }
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_some(), "unexpected diagnostics: {diagnostics:?}");
        assert_eq!(diagnostics, Vec::new());
    }

    #[test]
    fn compile_path_rejects_external_private_resource_fields_and_literals() {
        let root = temp_dir("yar-rust-private-resource-handles");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "std/fs"
import "std/net"

fn main() i32 needs { fs.Read } {
    file := fs.Read.open_read("missing") or |_| {
        return 0
    }
    raw := file.handle
    file.handle = 1
    file.handle += 1
    ptr := &file.handle
    forged := fs.File{handle: raw}
    var conn net.Conn
    conn_raw := conn.handle
    forged_conn := net.Conn{handle: conn_raw}
    forged_listener := net.Listener{}
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "field \"handle\" of struct \"fs.File\" is not exported by package \"fs\"",
        );
        assert_eq!(
            diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.message.contains(
                    "field \"handle\" of struct \"fs.File\" is not exported by package \"fs\""
                ))
                .count(),
            4,
        );
        assert_diag_contains(
            &diagnostics,
            "struct literal for \"fs.File\" is not allowed outside package \"fs\" because it has package-private fields",
        );
        assert_diag_contains(
            &diagnostics,
            "field \"handle\" of struct \"net.Conn\" is not exported by package \"net\"",
        );
        assert_diag_contains(
            &diagnostics,
            "local \"conn\" requires an initializer because type \"net.Conn\" has no accessible zero value",
        );
        assert_diag_contains(
            &diagnostics,
            "struct literal for \"net.Conn\" is not allowed outside package \"net\" because it has package-private fields",
        );
        assert_diag_contains(
            &diagnostics,
            "struct literal for \"net.Listener\" is not allowed outside package \"net\" because it has package-private fields",
        );
    }

    #[test]
    fn compile_path_allows_exported_imported_struct_fields() {
        let root = temp_dir("yar-rust-transparent-imported-struct");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "model"

fn main() i32 {
    var zero model.Value
    value := model.Value{number: 7}
    reader := model.secret_reader(4)
    return zero.number + value.number + reader()
}
"#,
        );
        write_source(
            &root.join("model/model.yar"),
            r#"package model

pub struct Value {
    pub number i32
}

struct Secret {
    value i32
}

pub fn secret_reader(value i32) fn() i32 {
    return fn() i32 {
        secret := Secret{value: value}
        return secret.value
    }
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_some(), "unexpected diagnostics: {diagnostics:?}");
        assert_eq!(diagnostics, Vec::new());
    }

    #[test]
    fn compile_path_enforces_package_owned_struct_fields_and_construction() {
        let root = temp_dir("yar-rust-package-owned-fields");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "model"

fn main() i32 {
    open := model.Open{value: 1}
    open.value = 2
    open.value += 3
    open_ptr := &open.value

    mixed := model.make_mixed("ok", 7)
    mixed.label = "changed"
    label_ptr := &mixed.label
    hidden := mixed.secret
    mixed.secret = hidden
    mixed.secret += 1
    hidden_ptr := &mixed.secret
    hidden_reader := fn() i32 { return mixed.secret }
    forged_mixed := model.Mixed{label: "forged"}
    forged_secret := model.Secret{}
    return *open_ptr + len(*label_ptr)
}
"#,
        );
        write_source(
            &root.join("model/model.yar"),
            r#"package model

pub struct Open {
    pub value i32
}

pub struct Mixed {
    pub label str
    secret i32
}

pub struct Secret {
    value i32
}

pub fn make_mixed(label str, secret i32) Mixed {
    value := Mixed{label: label, secret: secret}
    value.secret += 1
    return value
}

pub fn make_secret(value i32) Secret {
    return Secret{value: value}
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_eq!(
            diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.message ==
                    "field \"secret\" of struct \"model.Mixed\" is not exported by package \"model\"")
                .count(),
            5,
            "unexpected diagnostics: {diagnostics:?}",
        );
        assert_diag_contains(
            &diagnostics,
            "struct literal for \"model.Mixed\" is not allowed outside package \"model\" because it has package-private fields",
        );
        assert_diag_contains(
            &diagnostics,
            "struct literal for \"model.Secret\" is not allowed outside package \"model\" because it has package-private fields",
        );
    }

    #[test]
    fn compile_path_rejects_implicit_zeros_that_bypass_package_ownership() {
        let root = temp_dir("yar-rust-package-owned-zero-values");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "model"

fn main() i32 {
    var direct model.Secret
    var array [2]model.Secret
    var wrapped model.Box[model.Secret]
    var private_generic model.PrivateBox[i32]
    omitted := model.Box[model.Secret]{}
    partial := [2]model.Secret{model.make_secret(1)}
    complete := [2]model.Secret{model.make_secret(2), model.make_secret(3)}
    explicit := model.Box[model.Secret]{value: model.make_secret(4)}
    return len(complete) + len(partial)
}
"#,
        );
        write_source(
            &root.join("model/model.yar"),
            r#"package model

pub struct Secret { value i32 }
pub struct Box[T] { pub value T }
pub struct PrivateBox[T] { value T }

pub fn make_secret(value i32) Secret {
    return Secret{value: value}
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "local \"direct\" requires an initializer because type \"model.Secret\" has no accessible zero value",
        );
        assert_diag_contains(
            &diagnostics,
            "local \"array\" requires an initializer because type \"model.Secret\" has no accessible zero value",
        );
        assert_diag_contains(
            &diagnostics,
            "local \"wrapped\" requires an initializer because type \"model.Secret\" has no accessible zero value",
        );
        assert_diag_contains(
            &diagnostics,
            "local \"private_generic\" requires an initializer because type \"model.PrivateBox[i32]\" has no accessible zero value",
        );
        assert_diag_contains(
            &diagnostics,
            "field \"value\" must be initialized because type \"model.Secret\" has no accessible zero value",
        );
        assert_diag_contains(
            &diagnostics,
            "array literal must initialize all elements because type \"model.Secret\" has no accessible zero value",
        );
        assert!(!diagnostics.iter().any(|diagnostic| {
            diagnostic.message.contains("complete") || diagnostic.message.contains("explicit")
        }));
    }

    #[test]
    fn compile_path_allows_share_safe_local_stdlib_shadows() {
        let root = temp_dir("yar-rust-spawn-local-stdlib-shadow");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "fs"

fn inspect(file fs.File) i64 {
    return file.handle
}

fn main() i32 {
    results := taskgroup []i64 {
        spawn inspect(fs.make_file(7))
    }
    numbers := taskgroup []i32 {
        spawn fs.read_file(8)
    }
    if results[0] != 7 || numbers[0] != 9 {
        return 1
    }
    return 0
}
"#,
        );
        write_source(
            &root.join("fs/fs.yar"),
            r#"package fs

pub struct File {
    pub handle i64
}

pub fn make_file(handle i64) File {
    return File{handle: handle}
}

pub fn read_file(value i32) i32 {
    return value + 1
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        let unit = unit.unwrap_or_else(|| panic!("unexpected diagnostics: {diagnostics:?}"));
        assert_eq!(diagnostics, Vec::new());
        assert!(unit.ir.contains(".fs.read_file(i32 %arg.0)"));
        assert!(!unit.ir.contains("call i32 @yar.fs.read_file(i32 %arg.0)"));
        assert!(!unit.ir.contains("call i32 @yar_fs_read_file"));
    }

    #[test]
    fn compile_path_rejects_unexported_imported_method() {
        let root = temp_dir("yar-rust-unexported-method");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "lib"

fn main() i32 {
    box := lib.make_box(3)
    return box.secret()
}
"#,
        );
        write_source(
            &root.join("lib/lib.yar"),
            r#"package lib

pub struct Box {
    value i32
}

pub fn make_box(value i32) Box {
    return Box{value: value}
}

fn (b Box) secret() i32 {
    return b.value
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "package \"lib\" does not export method \"secret\"",
        );
    }

    #[test]
    fn compile_path_rejects_exported_api_with_hidden_types() {
        let root = temp_dir("yar-rust-exported-hidden-types");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "lib"

fn main() i32 {
    return 0
}
"#,
        );
        write_source(
            &root.join("lib/lib.yar"),
            r#"package lib

struct hidden {
    id i32
}

enum hiddenEnum {
    A
}

pub struct Wrapper {
    pub inner hidden
    private hidden
}

pub struct PrivateWrapper {
    inner hidden
}

pub fn make() hidden {
    return hidden{id: 1}
}

pub fn make_enum() hiddenEnum {
    return hiddenEnum.A
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "exported struct \"Wrapper\" cannot use non-exported type \"hidden\"",
        );
        assert_diag_contains(
            &diagnostics,
            "exported function \"make\" cannot use non-exported type \"hidden\"",
        );
        assert_diag_contains(
            &diagnostics,
            "exported function \"make_enum\" cannot use non-exported type \"hiddenEnum\"",
        );
        assert_eq!(
            diagnostics.len(),
            3,
            "unexpected diagnostics: {diagnostics:?}"
        );
    }

    #[test]
    fn compile_path_rejects_builtin_function_shadowing() {
        let root = temp_dir("yar-rust-builtin-shadowing");
        write_source(
            &root.join("main.yar"),
            r#"package main

fn append(values []i32, value i32) []i32 {
    return values
}

fn len(value i32) i32 {
    return value
}

fn main() i32 {
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(&diagnostics, "function \"append\" is already declared");
        assert_diag_contains(&diagnostics, "function \"len\" is already declared");
    }

    #[test]
    fn compile_path_reports_source_names_for_local_generic_function_errors() {
        let root = temp_dir("yar-rust-generic-diagnostics");
        write_source(
            &root.join("main.yar"),
            r#"package main

fn id[T](value T) T {
    return value
}

fn main() i32 {
    missing := id(1)
    wrong := id[i32, i64](1)
    return missing + wrong
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "generic function \"id\" requires explicit type arguments",
        );
        assert_diag_contains(
            &diagnostics,
            "generic function \"id\" expects 1 type arguments, got 2",
        );
    }

    #[test]
    fn compile_path_hides_internal_package_identity_in_imported_diagnostics() {
        let root = temp_dir("yar-rust-imported-package-diagnostics");
        write_source(
            &root.join("main.yar"),
            r#"package main

import "users"

fn main() i32 {
    return users.value()
}
"#,
        );
        write_source(
            &root.join("users/users.yar"),
            r#"package users

pub struct User {}

pub fn value() i32 {
    return User{}
}

pub fn incomplete() User {
    if true {
        return User{}
    }
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "cannot return users.User from function returning i32",
        );
        assert_diag_contains(
            &diagnostics,
            "function \"users.incomplete\" must return a value on all paths",
        );
        assert_diag_not_contains(&diagnostics, "$yar$");
    }

    #[test]
    fn compile_path_reports_source_names_for_entry_package_method_errors() {
        let root = temp_dir("yar-rust-method-diagnostics");
        write_source(
            &root.join("main.yar"),
            r#"package main

struct Counter {
    value i32
}

fn (c Counter) current() i32 {
    return c.value
}

fn main() i32 {
    counter := &Counter{value: 2}
    return counter.current()
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(&diagnostics, "type \"*Counter\" has no method \"current\"");
        assert_diag_not_contains(
            &diagnostics,
            "type \"*main.Counter\" has no method \"current\"",
        );
    }

    #[test]
    fn compile_path_reports_source_names_for_entry_package_interface_errors() {
        let root = temp_dir("yar-rust-interface-diagnostics");
        write_source(
            &root.join("main.yar"),
            r#"package main

interface Writer {
    write(msg str) !void
}

struct Buffer {
    prefix str
}

fn main() !i32 {
    writer := Buffer{prefix: "hi "}
    consume(writer)?
    return 0
}

fn consume(w Writer) !void {
    return w.write("yar")
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "type \"Buffer\" does not satisfy interface \"Writer\" (missing method \"write\")",
        );
        assert_diag_not_contains(
            &diagnostics,
            "type \"main.Buffer\" does not satisfy interface \"main.Writer\" (missing method \"write\")",
        );
    }

    #[test]
    fn compile_path_reports_source_names_for_entry_package_type_errors() {
        let root = temp_dir("yar-rust-type-diagnostics");
        write_source(
            &root.join("main.yar"),
            r#"package main

struct User {
    id i32
}

fn main() i32 {
    user := User{id: 1}
    var other User = true
    users := []User{}
    append(users, true)
    map[str]User{"ok": true}
    return user.name
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(&diagnostics, "cannot assign bool to User");
        assert_diag_contains(
            &diagnostics,
            "argument 2 to \"append\" must be User, got bool",
        );
        assert_diag_contains(&diagnostics, "struct \"User\" has no field \"name\"");
        assert_diag_not_contains(
            &diagnostics,
            "argument 2 to \"append\" must be main.User, got bool",
        );
        assert_diag_not_contains(&diagnostics, "cannot assign bool to main.User");
        assert_diag_not_contains(&diagnostics, "struct \"main.User\" has no field \"name\"");
    }

    #[test]
    fn compile_path_reports_source_names_for_recursive_type_errors() {
        let root = temp_dir("yar-rust-recursive-type-diagnostics");
        write_source(
            &root.join("main.yar"),
            r#"package main

struct Bad {
    next Bad
}

fn main() i32 {
    return 0
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "struct \"Bad\" cannot contain itself recursively",
        );
        assert_diag_not_contains(
            &diagnostics,
            "struct \"main.Bad\" cannot contain itself recursively",
        );
    }

    #[test]
    fn compile_path_reports_source_names_for_entry_package_function_arity_errors() {
        let root = temp_dir("yar-rust-function-arity-diagnostics");
        write_source(
            &root.join("main.yar"),
            r#"package main

struct User {
    id i32
}

fn consume(user User, n i32) i32 {
    return n
}

fn main() i32 {
    return consume(User{id: 1})
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(
            &diagnostics,
            "function \"consume\" expects 2 arguments, got 1",
        );
        assert_diag_not_contains(
            &diagnostics,
            "function \"main.consume\" expects 2 arguments, got 1",
        );
    }

    #[test]
    fn compile_path_reports_source_names_for_nested_entry_package_errors() {
        let root = temp_dir("yar-rust-nested-entry-diagnostics");
        write_source(&root.join("yar.toml"), "[package]\nname = \"project\"\n");
        write_source(
            &root.join("cmd/app/main.yar"),
            r#"package main

struct User {
    id i32
}

fn consume(user User, n i32) i32 {
    return n
}

fn main() i32 {
    var user User = true
    return consume(user)
}
"#,
        );

        let (unit, diagnostics) =
            compile_path(root.join("cmd/app/main.yar"), &CompileOptions::default()).unwrap();

        assert!(unit.is_none());
        assert_diag_contains(&diagnostics, "cannot assign bool to User");
        assert_diag_contains(
            &diagnostics,
            "function \"consume\" expects 2 arguments, got 1",
        );
        assert_diag_not_contains(&diagnostics, "cannot assign bool to main.User");
        assert_diag_not_contains(
            &diagnostics,
            "function \"main.consume\" expects 2 arguments, got 1",
        );
    }

    fn repo_root() -> std::path::PathBuf {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.pop();
        dir
    }

    fn write_source(path: &std::path::Path, source: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, source).unwrap();
    }

    fn temp_dir(prefix: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn assert_diag_contains(diagnostics: &[Diagnostic], expected: &str) {
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message == expected),
            "missing diagnostic {expected:?}; got {diagnostics:?}",
        );
    }

    fn assert_diag_not_contains(diagnostics: &[Diagnostic], unexpected: &str) {
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.message != unexpected),
            "unexpected diagnostic {unexpected:?}; got {diagnostics:?}",
        );
    }
}
