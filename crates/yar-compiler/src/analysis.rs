//! Answers an editor's questions about a package, including one with errors.

use std::{
    collections::{BTreeMap, HashMap},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

use crate::{
    ast::*,
    checker::{NameTypes, builtin_functions, check_program_names},
    compile::{discover_test_functions, take_test_blocks},
    diag::Diagnostic,
    lower::lower_package_graph,
    mono::monomorphize_program,
    package::{LoadError, load_package_graph_with_sources, source_text},
    parser::parse_file,
    symbol::{canonical_decl_name, sanitize_diagnostic_message},
    token::Position,
};

pub use crate::package::Sources;

/// The name to put at the cursor before asking for completions.
pub const COMPLETION_NAME: &str = "yar_completion_here";

const KEYWORDS: &[&str] = &[
    "break",
    "case",
    "chan",
    "continue",
    "else",
    "enum",
    "error",
    "false",
    "fn",
    "for",
    "if",
    "import",
    "interface",
    "map",
    "match",
    "move",
    "needs",
    "nil",
    "or",
    "provide",
    "pub",
    "race",
    "return",
    "spawn",
    "struct",
    "taskgroup",
    "test",
    "true",
    "var",
];
const TYPES: &[&str] = &["bool", "error", "i32", "i64", "noreturn", "str", "void"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameKind {
    Function,
    Method,
    Struct,
    Interface,
    Enum,
    EnumCase,
    Field,
    Local,
    Error,
    Test,
    Package,
    Type,
    Keyword,
}

/// A declared name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Definition {
    pub name: String,
    pub kind: NameKind,
    pub pos: Position,
    /// The declaration as Yar source.
    pub detail: String,
    exported: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Completion {
    pub name: String,
    pub kind: NameKind,
    pub detail: String,
}

#[derive(Clone, Debug)]
struct Use {
    pos: Position,
    length: usize,
    definition: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub diagnostics: Vec<Diagnostic>,
    pub completions: Vec<Completion>,
    definitions: Vec<Definition>,
    uses: Vec<Use>,
}

impl Analysis {
    /// The definition of the name at a position.
    pub fn definition(&self, at: &Position) -> Option<&Definition> {
        self.uses
            .iter()
            .find(|used| {
                used.pos.file == at.file
                    && used.pos.line == at.line
                    && (used.pos.column..=used.pos.column + used.length).contains(&at.column)
            })
            .map(|used| &self.definitions[used.definition])
    }

    /// Every place in the loaded packages that names the definition.
    pub fn references(&self, definition: &Definition) -> impl Iterator<Item = &Position> {
        self.uses
            .iter()
            .filter(|used| self.definitions[used.definition].pos == definition.pos)
            .map(|used| &used.pos)
    }
}

/// Analyzes the package in a directory together with its tests. The diagnostics
/// are those of `yar check`. A package other than `main` needs no `main`.
pub fn analyze(dir: &Path, sources: &Sources) -> Result<Analysis, LoadError> {
    let (mut graph, mut diagnostics) = load_package_graph_with_sources(dir, None, true, sources)?;
    if diagnostics.is_empty() {
        diagnostics = discover_test_functions(&graph).1;
    }
    let original = graph.clone();
    let (_, found) = take_test_blocks(&mut graph);
    keep_first(&mut diagnostics, found);
    add_library_main(&mut graph);

    // The later stages expect valid input. They still find most types when an
    // earlier stage failed, and a panic only costs those types.
    let mut names = NameTypes::default();
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let (program, found) = lower_package_graph(&graph);
        keep_first(&mut diagnostics, found);
        let (program, found) = monomorphize_program(&program);
        keep_first(&mut diagnostics, found);
        let (types, found) = check_program_names(&program);
        keep_first(&mut diagnostics, found);
        names = types;
    }));

    let mut resolver = Resolver::new(&original, names, sources);
    resolver.resolve();
    Ok(Analysis {
        diagnostics,
        completions: resolver.completions,
        definitions: resolver.definitions,
        uses: resolver.uses,
    })
}

/// The declarations of one file.
pub fn outline(file: &str, src: &str) -> Vec<Definition> {
    let (program, _) = parse_file(file, src);
    let text = SourceLines::new(src);
    let mut found = Vec::new();
    for decl in declarations(&program, &text) {
        found.push(decl.definition);
    }
    for test in &program.tests {
        found.push(Definition {
            name: test.name.clone(),
            kind: NameKind::Test,
            pos: test.name_pos.clone(),
            detail: String::new(),
            exported: false,
        });
    }
    found.retain(|definition| {
        definition.kind == NameKind::Test || text.has(&definition.pos, &definition.name)
    });
    found.sort_by(|left, right| left.pos.cmp(&right.pos));
    found
}

/// Later stages report follow-up errors, so only the first failure counts.
fn keep_first(diagnostics: &mut Vec<Diagnostic>, found: Vec<Diagnostic>) {
    if diagnostics.is_empty() {
        *diagnostics = found;
    }
}

fn add_library_main(graph: &mut PackageGraph) {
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

struct SourceLines {
    lines: Vec<Vec<char>>,
}

impl SourceLines {
    fn new(src: &str) -> Self {
        Self {
            lines: src.lines().map(|line| line.chars().collect()).collect(),
        }
    }

    /// Whether the source spells the name at the position. Generated code has
    /// the position of the construct that it came from.
    fn has(&self, pos: &Position, name: &str) -> bool {
        let Some(line) = pos
            .line
            .checked_sub(1)
            .and_then(|line| self.lines.get(line))
        else {
            return false;
        };
        let Some(rest) = pos
            .column
            .checked_sub(1)
            .and_then(|column| line.get(column..))
        else {
            return false;
        };
        let mut rest = rest.iter().copied();
        name.chars().all(|ch| rest.next() == Some(ch))
            && !rest
                .next()
                .is_some_and(|ch| ch == '_' || ch.is_alphanumeric())
    }

    /// The declaration that starts on a line, up to its closing brace.
    fn declaration(&self, pos: &Position) -> String {
        let mut text = String::new();
        let mut depth = 0_i32;
        for line in self.lines.iter().skip(pos.line.saturating_sub(1)).take(60) {
            let line = line.iter().collect::<String>();
            depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            text.push_str(line.trim_end());
            if depth <= 0 {
                break;
            }
            text.push('\n');
        }
        text
    }

    /// The comment lines directly above a declaration.
    fn comment(&self, pos: &Position) -> String {
        let above = self.lines.get(..pos.line.saturating_sub(1));
        let above = above.unwrap_or_default().iter().rev();
        crate::derive::comment_above(above.map(|line| line.iter().collect::<String>()))
    }
}

struct Declaration {
    /// The type that owns a member, such as `User` or the enum case `Shape.Circle`.
    owner: Option<String>,
    definition: Definition,
}

fn declarations(program: &Program, text: &SourceLines) -> Vec<Declaration> {
    let mut found = Vec::new();
    let mut add = |owner: Option<&str>, kind, name: &str, pos: &Position, exported, detail| {
        found.push(Declaration {
            owner: owner.map(str::to_string),
            definition: Definition {
                name: name.to_string(),
                kind,
                pos: pos.clone(),
                detail,
                exported,
            },
        });
    };
    for decl in &program.structs {
        let detail = text.declaration(&decl.name_pos);
        add(
            None,
            NameKind::Struct,
            &decl.name,
            &decl.name_pos,
            decl.exported,
            detail,
        );
        for field in &decl.fields {
            let detail = format!("{} {}", field.name, field.type_ref);
            let owner = Some(decl.name.as_str());
            add(
                owner,
                NameKind::Field,
                &field.name,
                &field.name_pos,
                field.exported,
                detail,
            );
        }
    }
    for decl in &program.interfaces {
        let detail = text.declaration(&decl.name_pos);
        add(
            None,
            NameKind::Interface,
            &decl.name,
            &decl.name_pos,
            decl.exported,
            detail,
        );
        for method in &decl.methods {
            let detail = format!(
                "{}{}",
                method.name,
                signature(&method.params, &method.return_type, method.return_is_bang)
            );
            let owner = Some(decl.name.as_str());
            add(
                owner,
                NameKind::Method,
                &method.name,
                &method.name_pos,
                true,
                detail,
            );
        }
    }
    for decl in &program.enums {
        let detail = text.declaration(&decl.name_pos);
        add(
            None,
            NameKind::Enum,
            &decl.name,
            &decl.name_pos,
            decl.exported,
            detail,
        );
        for case in &decl.cases {
            let case_name = format!("{}.{}", decl.name, case.name);
            let detail = text.declaration(&case.name_pos).trim_start().to_string();
            let owner = Some(decl.name.as_str());
            add(
                owner,
                NameKind::EnumCase,
                &case.name,
                &case.name_pos,
                true,
                detail,
            );
            for field in &case.fields {
                let detail = format!("{} {}", field.name, field.type_ref);
                let owner = Some(case_name.as_str());
                add(
                    owner,
                    NameKind::Field,
                    &field.name,
                    &field.name_pos,
                    true,
                    detail,
                );
            }
        }
    }
    for decl in &program.errors {
        let detail = format!("error {}", decl.name);
        add(
            None,
            NameKind::Error,
            &decl.name,
            &decl.name_pos,
            decl.exported,
            detail,
        );
    }
    for decl in &program.functions {
        let mut detail = String::from(if decl.exported { "pub fn " } else { "fn " });
        let mut owner = None;
        if let Some(receiver) = &decl.receiver {
            let moved = if receiver.moved { "move " } else { "" };
            detail.push_str(&format!(
                "({moved}{} {}) ",
                receiver.name, receiver.type_ref
            ));
            owner = Some(type_name(&receiver.type_ref));
        }
        detail.push_str(&decl.name);
        if !decl.type_params.is_empty() {
            let params = decl.type_params.iter().map(|param| param.name.as_str());
            detail.push_str(&format!("[{}]", params.collect::<Vec<_>>().join(", ")));
        }
        detail.push_str(&signature(
            &decl.params,
            &decl.return_type,
            decl.return_is_bang,
        ));
        if !decl.needs.is_empty() {
            let needs = decl.needs.iter().map(ToString::to_string);
            detail.push_str(&format!(
                " needs {{ {} }}",
                needs.collect::<Vec<_>>().join(", ")
            ));
        }
        let kind = if owner.is_some() {
            NameKind::Method
        } else {
            NameKind::Function
        };
        add(
            owner.as_deref(),
            kind,
            &decl.name,
            &decl.name_pos,
            decl.exported,
            detail,
        );
    }
    found
}

fn signature(params: &[Param], return_type: &TypeRef, errorable: bool) -> String {
    let params = params
        .iter()
        .map(|param| {
            let moved = if param.moved { "move " } else { "" };
            format!("{moved}{} {}", param.name, param.type_ref)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let bang = if errorable { "!" } else { "" };
    format!("({params}) {bang}{return_type}")
}

fn type_name(type_ref: &TypeRef) -> String {
    match (type_ref.kind.clone(), &type_ref.elem) {
        (TypeRefKind::Pointer, Some(elem)) => type_name(elem),
        _ => type_ref.name.clone(),
    }
}

type Member = (PackageId, String, String);

struct Resolver<'a> {
    graph: &'a PackageGraph,
    names: NameTypes,
    sources: &'a Sources,
    texts: HashMap<String, SourceLines>,
    /// Package declarations. The owner is empty for a top-level name, and
    /// `error` for an error name.
    globals: BTreeMap<Member, usize>,
    /// The package and the name of a type that the checker names.
    types: HashMap<String, (PackageId, String)>,
    definitions: Vec<Definition>,
    uses: Vec<Use>,
    completions: Vec<Completion>,
    package: &'a Package,
    scopes: Vec<Vec<(String, usize)>>,
}

impl<'a> Resolver<'a> {
    fn new(graph: &'a PackageGraph, names: NameTypes, sources: &'a Sources) -> Self {
        static NO_PACKAGE: std::sync::LazyLock<Package> =
            std::sync::LazyLock::new(Package::default);
        Self {
            graph,
            names,
            sources,
            texts: HashMap::new(),
            globals: BTreeMap::new(),
            types: HashMap::new(),
            definitions: Vec::new(),
            uses: Vec::new(),
            completions: Vec::new(),
            package: &NO_PACKAGE,
            scopes: Vec::new(),
        }
    }

    fn resolve(&mut self) {
        for package in self.graph.packages.values() {
            for file in &package.files {
                self.declare_file(package, file);
            }
        }
        for package in self.graph.packages.values() {
            if package.stdlib {
                continue;
            }
            self.package = package;
            for file in &package.files {
                self.file(file);
            }
        }
        self.uses.sort_by(|left, right| left.pos.cmp(&right.pos));
        self.uses.dedup_by(|left, right| left.pos == right.pos);
    }

    fn declare_file(&mut self, package: &Package, file: &Program) {
        let name = &file.package_pos.file;
        let text = SourceLines::new(&source_text(name, self.sources).unwrap_or_default());
        for declaration in declarations(file, &text) {
            let mut definition = declaration.definition;
            let comment = text.comment(&definition.pos);
            if !comment.is_empty() {
                definition.detail = format!("{}\n\n{comment}", definition.detail);
            }
            let owner = match definition.kind {
                NameKind::Error => "error".to_string(),
                _ => declaration.owner.unwrap_or_default(),
            };
            let type_name = match definition.kind {
                NameKind::Struct | NameKind::Interface | NameKind::Enum => definition.name.clone(),
                NameKind::EnumCase => format!("{owner}.{}", definition.name),
                _ => String::new(),
            };
            if !type_name.is_empty() {
                let canonical = canonical_decl_name(&self.graph.entry, package, &type_name);
                self.types
                    .insert(canonical, (package.id.clone(), type_name));
            }
            let key = (package.id.clone(), owner, definition.name.clone());
            let index = self.define(definition);
            self.globals.entry(key).or_insert(index);
        }
        self.texts.insert(name.clone(), text);
    }

    fn define(&mut self, definition: Definition) -> usize {
        self.definitions.push(definition);
        self.definitions.len() - 1
    }

    fn mark(&mut self, pos: &Position, name: &str, definition: usize) {
        if self
            .texts
            .get(&pos.file)
            .is_some_and(|text| text.has(pos, name))
        {
            self.uses.push(Use {
                pos: pos.clone(),
                length: name.chars().count(),
                definition,
            });
        }
    }

    fn global(&self, package: &PackageId, owner: &str, name: &str) -> Option<usize> {
        self.globals
            .get(&(package.clone(), owner.to_string(), name.to_string()))
            .copied()
    }

    fn imported(&self, name: &str) -> Option<&PackageId> {
        self.package
            .imports
            .iter()
            .find(|import| import.name == name)
            .map(|import| &import.target)
    }

    fn local(&self, name: &str) -> Option<usize> {
        let mut locals = self
            .scopes
            .iter()
            .rev()
            .flat_map(|scope| scope.iter().rev());
        locals
            .find(|(local, _)| local == name)
            .map(|(_, index)| *index)
    }

    fn declare_local(&mut self, name: &str, pos: &Position, type_: Option<String>) {
        if name.is_empty() || name.starts_with('$') {
            return;
        }
        let type_ = type_
            .or_else(|| self.names.locals.get(pos).cloned())
            .map(|type_| format!(" {}", sanitize_diagnostic_message(type_)))
            .unwrap_or_default();
        let index = self.define(Definition {
            name: name.to_string(),
            kind: NameKind::Local,
            pos: pos.clone(),
            detail: format!("{name}{type_}"),
            exported: false,
        });
        self.mark(pos, name, index);
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name.to_string(), index));
        }
    }

    fn file(&mut self, file: &Program) {
        let id = &self.package.id;
        let declared = self
            .globals
            .iter()
            .filter(|((package, _, _), _)| package == id)
            .map(|(_, index)| *index)
            .collect::<Vec<_>>();
        for index in declared {
            let Definition { name, pos, .. } = self.definitions[index].clone();
            if pos.file == file.package_pos.file {
                self.mark(&pos, &name, index);
            }
        }
        for decl in &file.structs {
            for field in &decl.fields {
                self.type_ref(&field.type_ref);
            }
        }
        for method in file.interfaces.iter().flat_map(|decl| &decl.methods) {
            for param in &method.params {
                self.type_ref(&param.type_ref);
            }
            self.type_ref(&method.return_type);
        }
        for field in file
            .enums
            .iter()
            .flat_map(|decl| &decl.cases)
            .flat_map(|case| &case.fields)
        {
            self.type_ref(&field.type_ref);
        }
        let tests = file.tests.iter().map(|test| &test.function);
        for function in file.functions.iter().chain(tests) {
            self.scopes.push(Vec::new());
            if let Some(receiver) = &function.receiver {
                self.type_ref(&receiver.type_ref);
                let type_ = Some(receiver.type_ref.to_string());
                self.declare_local(&receiver.name, &receiver.name_pos, type_);
            }
            self.function(&function.params, &function.return_type, &function.body);
            for need in &function.needs {
                self.type_ref(need);
            }
            self.scopes.pop();
        }
    }

    fn function(&mut self, params: &[Param], return_type: &TypeRef, body: &BlockStmt) {
        self.scopes.push(Vec::new());
        for param in params {
            self.type_ref(&param.type_ref);
            let type_ = Some(param.type_ref.to_string());
            self.declare_local(&param.name, &param.name_pos, type_);
        }
        self.type_ref(return_type);
        self.block(body);
        self.scopes.pop();
    }

    fn type_ref(&mut self, type_ref: &TypeRef) {
        let parts = [
            &type_ref.elem,
            &type_ref.key,
            &type_ref.value,
            &type_ref.return_type,
        ];
        for part in parts.into_iter().flatten() {
            self.type_ref(part);
        }
        for part in type_ref.type_args.iter().chain(&type_ref.params) {
            self.type_ref(part);
        }
        if type_ref.kind != TypeRefKind::Named || type_ref.name.is_empty() {
            return;
        }
        // `T`, `package.T`, and in a literal also `Enum.Case`.
        let mut pos = type_ref.pos.clone();
        let mut package = self.package.id.clone();
        let mut name = type_ref.name.as_str();
        if let Some((qualifier, rest)) = name.split_once('.')
            && let Some(target) = self.imported(qualifier).cloned()
        {
            package = target;
            name = rest;
            pos.column += qualifier.chars().count() + 1;
        }
        let (name, case) = match name.split_once('.') {
            Some((name, case)) => (name, Some(case)),
            None => (name, None),
        };
        if name == COMPLETION_NAME {
            self.complete_types(&package);
            return;
        }
        if let Some(index) = self.global(&package, "", name) {
            self.mark(&pos, name, index);
        }
        if let Some(case) = case {
            pos.column += name.chars().count() + 1;
            self.member(&package, name, case, &pos);
        }
    }

    /// Marks a member of a type, or completes it.
    fn member(&mut self, package: &PackageId, owner: &str, name: &str, pos: &Position) {
        if name == COMPLETION_NAME {
            self.complete_members(package, owner);
        } else if let Some(index) = self.global(package, owner, name) {
            self.mark(pos, name, index);
        }
    }

    fn block(&mut self, block: &BlockStmt) {
        self.scopes.push(Vec::new());
        for statement in &block.stmts {
            self.statement(statement);
        }
        self.scopes.pop();
    }

    fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Block(block) => self.block(block),
            Statement::Let(stmt) => {
                self.expression(&stmt.value);
                self.declare_local(&stmt.name, &stmt.name_pos, None);
            }
            Statement::Var(stmt) => {
                self.type_ref(&stmt.type_ref);
                if let Some(value) = &stmt.value {
                    self.expression(value);
                }
                let type_ = Some(stmt.type_ref.to_string());
                self.declare_local(&stmt.name, &stmt.name_pos, type_);
            }
            Statement::Assign(stmt) => {
                self.expression(&stmt.target);
                self.expression(&stmt.value);
            }
            Statement::CompoundAssign(stmt) => {
                self.expression(&stmt.target);
                self.expression(&stmt.value);
            }
            Statement::If(stmt) => {
                self.expression(&stmt.cond);
                self.block(&stmt.then_block);
                if let Some(other) = &stmt.else_stmt {
                    self.statement(other);
                }
            }
            Statement::For(stmt) => {
                self.scopes.push(Vec::new());
                if let Some(init) = &stmt.init {
                    self.statement(init);
                }
                if let Some(cond) = &stmt.cond {
                    self.expression(cond);
                }
                if let Some(post) = &stmt.post {
                    self.statement(post);
                }
                self.block(&stmt.body);
                self.scopes.pop();
            }
            Statement::Break(_) | Statement::Continue(_) => {}
            Statement::Return(stmt) => {
                if let Some(value) = &stmt.value {
                    self.expression(value);
                }
            }
            Statement::Match(stmt) => {
                self.expression(&stmt.value);
                for arm in &stmt.arms {
                    self.match_arm(arm);
                }
                if let Some(body) = &stmt.else_body {
                    self.block(body);
                }
            }
            Statement::Expr(stmt) => self.expression(&stmt.expr),
            Statement::Spawn(stmt) => self.expression(&stmt.call),
        }
    }

    fn match_arm(&mut self, arm: &MatchArm) {
        self.type_ref(&arm.enum_type);
        let (package, name) = match arm.enum_type.name.split_once('.') {
            Some((qualifier, name)) => (self.imported(qualifier).cloned(), name),
            None => (Some(self.package.id.clone()), arm.enum_type.name.as_str()),
        };
        if let Some(package) = package {
            self.member(&package, name, &arm.case_name, &arm.case_name_pos);
        }
        self.scopes.push(Vec::new());
        if !arm.bind_ignore {
            self.declare_local(&arm.bind_name, &arm.bind_name_pos, None);
        }
        self.block(&arm.body);
        self.scopes.pop();
    }

    fn expression(&mut self, expression: &Expression) {
        match expression {
            Expression::Ident(expr) if expr.name == COMPLETION_NAME => self.complete_names(),
            Expression::Ident(expr) => {
                let definition = self
                    .local(&expr.name)
                    .or_else(|| self.global(&self.package.id, "", &expr.name));
                if let Some(definition) = definition {
                    self.mark(&expr.name_pos, &expr.name, definition);
                }
            }
            Expression::Int(_)
            | Expression::Char(_)
            | Expression::String(_)
            | Expression::Bool(_)
            | Expression::Nil(_)
            | Expression::Missing(_) => {}
            Expression::Error(expr) => {
                let mut pos = expr.err_pos.clone();
                pos.column += "error.".len();
                let package = self.package.id.clone();
                self.member(&package, "error", &expr.name, &pos);
            }
            Expression::TypeApplication(expr) => {
                self.expression(&expr.inner);
                for arg in &expr.type_args {
                    self.type_ref(arg);
                }
            }
            Expression::Call(expr) => {
                self.expression(&expr.callee);
                for arg in &expr.args {
                    self.expression(arg);
                }
            }
            Expression::FunctionLiteral(expr) => {
                self.function(&expr.params, &expr.return_type, &expr.body);
            }
            Expression::Taskgroup(expr) => {
                self.type_ref(&expr.result_type);
                self.block(&expr.body);
            }
            Expression::Unary(expr) => self.expression(&expr.inner),
            Expression::Binary(expr) => {
                self.expression(&expr.left);
                self.expression(&expr.right);
            }
            Expression::Group(expr) => self.expression(&expr.inner),
            Expression::Selector(expr) => self.selector(expr),
            Expression::Index(expr) => {
                self.expression(&expr.inner);
                self.expression(&expr.index);
            }
            Expression::Slice(expr) => {
                self.expression(&expr.inner);
                for bound in [&expr.start, &expr.end].into_iter().flatten() {
                    self.expression(bound);
                }
            }
            Expression::StructLiteral(expr) => {
                self.type_ref(&expr.type_ref);
                let owner = self.literal_owner(&expr.type_ref.name);
                for field in &expr.fields {
                    if let Some((package, owner)) = &owner {
                        self.member(package, owner, &field.name, &field.name_pos);
                    }
                    self.expression(&field.value);
                }
            }
            Expression::ArrayLiteral(expr) => {
                self.type_ref(&expr.type_ref);
                expr.elements
                    .iter()
                    .for_each(|element| self.expression(element));
            }
            Expression::SliceLiteral(expr) => {
                self.type_ref(&expr.type_ref);
                expr.elements
                    .iter()
                    .for_each(|element| self.expression(element));
            }
            Expression::MapLiteral(expr) => {
                self.type_ref(&expr.type_ref);
                for pair in &expr.pairs {
                    self.expression(&pair.key);
                    self.expression(&pair.value);
                }
            }
            Expression::Propagate(expr) => self.expression(&expr.inner),
            Expression::Handle(expr) => {
                self.expression(&expr.inner);
                self.scopes.push(Vec::new());
                self.declare_local(&expr.err_name, &expr.err_pos, Some("error".to_string()));
                self.block(&expr.handler);
                self.scopes.pop();
            }
        }
    }

    fn literal_owner(&self, name: &str) -> Option<(PackageId, String)> {
        if let Some((qualifier, rest)) = name.split_once('.')
            && let Some(package) = self.imported(qualifier)
        {
            return Some((package.clone(), rest.to_string()));
        }
        Some((self.package.id.clone(), name.to_string()))
    }

    fn selector(&mut self, expr: &SelectorExpr) {
        if let Some((package, owner)) = self.qualified(&expr.inner) {
            self.expression(&expr.inner);
            if owner.is_empty() && expr.name == COMPLETION_NAME {
                self.complete_package(&package);
                return;
            }
            // `package.Name` also names an exported error of the package.
            let owner = if owner.is_empty() && self.global(&package, "", &expr.name).is_none() {
                "error"
            } else {
                owner.as_str()
            };
            self.member(&package, owner, &expr.name, &expr.name_pos);
            return;
        }
        self.expression(&expr.inner);
        let Some(type_) = self.names.receivers.get(&expr.name_pos) else {
            return;
        };
        let type_ = type_.trim_start_matches('*');
        let base = type_.split_once('[').map_or(type_, |(base, _)| base);
        if let Some((package, owner)) = self.types.get(base).cloned() {
            self.member(&package, &owner, &expr.name, &expr.name_pos);
        }
    }

    /// The package, and the type if there is one, that an expression names
    /// instead of a value.
    fn qualified(&self, expression: &Expression) -> Option<(PackageId, String)> {
        let is_type = |package: &PackageId, name: &str| {
            self.global(package, "", name).is_some_and(|index| {
                matches!(
                    self.definitions[index].kind,
                    NameKind::Enum | NameKind::Interface
                )
            })
        };
        match expression {
            Expression::Ident(ident) if self.local(&ident.name).is_none() => {
                if is_type(&self.package.id, &ident.name) {
                    return Some((self.package.id.clone(), ident.name.clone()));
                }
                Some((self.imported(&ident.name)?.clone(), String::new()))
            }
            Expression::Selector(selector) => {
                let (package, owner) = self.qualified(&selector.inner)?;
                (owner.is_empty() && is_type(&package, &selector.name))
                    .then(|| (package, selector.name.clone()))
            }
            _ => None,
        }
    }

    fn complete(&mut self, index: usize) {
        let Definition {
            name, kind, detail, ..
        } = self.definitions[index].clone();
        if name.contains(COMPLETION_NAME) || self.completions.iter().any(|item| item.name == name) {
            return;
        }
        let detail = detail.lines().next().unwrap_or_default().to_string();
        self.completions.push(Completion { name, kind, detail });
    }

    fn complete_words(&mut self, words: &[&str], kind: NameKind) {
        self.completions.extend(words.iter().map(|word| Completion {
            name: (*word).to_string(),
            kind,
            detail: String::new(),
        }));
    }

    fn complete_globals(&mut self, package: &PackageId, owner: &str, wanted: fn(NameKind) -> bool) {
        let is_own = *package == self.package.id;
        let found = self
            .globals
            .iter()
            .filter(|((id, member_of, _), index)| {
                let definition = &self.definitions[**index];
                id == package
                    && member_of == owner
                    && (is_own || definition.exported)
                    && wanted(definition.kind)
            })
            .map(|(_, index)| *index)
            .collect::<Vec<_>>();
        for index in found {
            self.complete(index);
        }
    }

    fn complete_members(&mut self, package: &PackageId, owner: &str) {
        self.complete_globals(package, owner, |_| true);
    }

    fn complete_package(&mut self, package: &PackageId) {
        self.complete_globals(package, "", |_| true);
        self.complete_globals(package, "error", |_| true);
    }

    fn complete_types(&mut self, package: &PackageId) {
        self.complete_globals(package, "", |kind| kind != NameKind::Function);
        if *package == self.package.id {
            self.complete_imports();
            self.complete_words(TYPES, NameKind::Type);
        }
    }

    fn complete_imports(&mut self) {
        for import in &self.package.imports {
            self.completions.push(Completion {
                name: import.name.clone(),
                kind: NameKind::Package,
                detail: format!("import {:?}", import.path),
            });
        }
    }

    fn complete_names(&mut self) {
        let locals = self
            .scopes
            .iter()
            .rev()
            .flat_map(|scope| scope.iter().rev());
        for index in locals.map(|(_, index)| *index).collect::<Vec<_>>() {
            self.complete(index);
        }
        let package = self.package.id.clone();
        self.complete_globals(&package, "", |_| true);
        self.complete_imports();
        let builtins = builtin_functions();
        let builtins = builtins.keys().map(String::as_str).collect::<Vec<_>>();
        self.complete_words(&builtins, NameKind::Function);
        self.complete_words(TYPES, NameKind::Type);
        self.complete_words(KEYWORDS, NameKind::Keyword);
    }
}
