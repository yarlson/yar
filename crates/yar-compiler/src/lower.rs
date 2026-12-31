use std::collections::{BTreeMap, BTreeSet};

use crate::{
    ast::*,
    checker::{SERVICE_LOCAL_PREFIX, TYPE_INVALID, is_builtin_function},
    compile::TEST_RUNNER_FILE,
    derive::{from_json_name, snake_case},
    diag::{Diagnostic, List},
    symbol::canonical_decl_name,
    token::Position,
};

/// The service that `print` writes to.
const PRINT_SERVICE: &str = "stdio.Out";
/// Starts the names of the library functions that only the library, `main`, and
/// tests can reach.
const SYSTEM_PREFIX: &str = "system_";

pub fn lower_package_graph(graph: &PackageGraph) -> (Program, Vec<Diagnostic>) {
    let mut lowerer = PackageLowerer::new(graph);
    lowerer.index_packages();
    lowerer.validate_exported_api();

    let Some(entry) = graph.packages.get(&graph.entry) else {
        return (Program::default(), lowerer.diag.items());
    };

    let mut program = Program {
        package_pos: entry
            .files
            .first()
            .map(|file| file.package_pos.clone())
            .unwrap_or_default(),
        package_name: "main".to_owned(),
        ..Program::default()
    };

    let mut package_order = vec![graph.entry.clone()];
    package_order.extend(
        graph
            .packages
            .keys()
            .filter(|path| *path != &graph.entry)
            .cloned(),
    );

    let packages = package_order
        .iter()
        .filter_map(|path| graph.packages.get(path))
        .collect::<Vec<_>>();
    for package in &packages {
        program.enums.extend(lowerer.lower_enums(package));
        program.interfaces.extend(lowerer.lower_interfaces(package));
        program.structs.extend(lowerer.lower_structs(package));
        program.errors.extend(lowerer.lower_errors(package));
    }

    // The first round finds the services and the calls, and the next one passes
    // the services along.
    lowerer.index_needs(&packages);
    let reported = lowerer.diag.len();
    loop {
        lowerer.diag.truncate(reported);
        lowerer.needs_changed = false;
        lowerer.references.clear();
        program.functions = packages
            .iter()
            .flat_map(|package| lowerer.lower_functions(package))
            .collect();
        if !lowerer.needs_changed {
            break;
        }
        lowerer.spread_needs();
    }
    lowerer.check_needs(&packages);

    (program, lowerer.diag.items())
}

struct PackageLowerer<'a> {
    graph: &'a PackageGraph,
    structs: BTreeMap<PackageId, BTreeMap<String, DeclVisibility>>,
    interfaces: BTreeMap<PackageId, BTreeMap<String, DeclVisibility>>,
    enums: BTreeMap<PackageId, BTreeMap<String, DeclVisibility>>,
    errors: BTreeMap<PackageId, BTreeMap<String, DeclVisibility>>,
    functions: BTreeMap<PackageId, BTreeMap<String, DeclVisibility>>,
    imports: BTreeMap<PackageId, BTreeMap<String, PackageId>>,
    local_scopes: Vec<BTreeSet<String>>,
    /// Canonical names of the service interfaces bound at this point.
    services: Vec<String>,
    /// The services that each function uses and does not bind itself, by
    /// canonical name.
    needs: BTreeMap<FunctionId, Vec<String>>,
    needs_changed: bool,
    /// Where a function first uses a service, and the callee that needs it.
    uses: BTreeMap<(FunctionId, String), (Position, Option<FunctionId>)>,
    references: Vec<Reference>,
    current: Current,
    diag: List,
}

/// A call of a function, or a use of it as a value.
struct Reference {
    from: FunctionId,
    to: FunctionId,
    /// The services that are bound at this place.
    bound: Vec<String>,
    pos: Position,
}

type FunctionId = (PackageId, String);

/// The function whose body is being lowered.
#[derive(Default)]
struct Current {
    id: FunctionId,
    is_root: bool,
    is_method: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DeclVisibility {
    exported: bool,
}

impl<'a> PackageLowerer<'a> {
    fn new(graph: &'a PackageGraph) -> Self {
        Self {
            graph,
            structs: BTreeMap::new(),
            interfaces: BTreeMap::new(),
            enums: BTreeMap::new(),
            errors: BTreeMap::new(),
            functions: BTreeMap::new(),
            imports: BTreeMap::new(),
            local_scopes: Vec::new(),
            services: Vec::new(),
            needs: BTreeMap::new(),
            needs_changed: false,
            uses: BTreeMap::new(),
            references: Vec::new(),
            current: Current::default(),
            diag: List::default(),
        }
    }

    fn index_packages(&mut self) {
        for (path, package) in &self.graph.packages {
            let mut structs = BTreeMap::new();
            for decl in &package.structs {
                if structs
                    .insert(
                        decl.name.clone(),
                        DeclVisibility {
                            exported: decl.exported,
                        },
                    )
                    .is_some()
                {
                    self.diag.add(
                        decl.name_pos.clone(),
                        format!("struct {:?} is already declared", decl.name),
                    );
                }
            }
            self.structs.insert(path.clone(), structs);

            let mut interfaces = BTreeMap::new();
            for decl in &package.interfaces {
                if interfaces
                    .insert(
                        decl.name.clone(),
                        DeclVisibility {
                            exported: decl.exported,
                        },
                    )
                    .is_some()
                {
                    self.diag.add(
                        decl.name_pos.clone(),
                        format!("interface {:?} is already declared", decl.name),
                    );
                }
            }
            self.interfaces.insert(path.clone(), interfaces);

            let mut enums = BTreeMap::new();
            for decl in &package.enums {
                if enums
                    .insert(
                        decl.name.clone(),
                        DeclVisibility {
                            exported: decl.exported,
                        },
                    )
                    .is_some()
                {
                    self.diag.add(
                        decl.name_pos.clone(),
                        format!("enum {:?} is already declared", decl.name),
                    );
                }
            }
            self.enums.insert(path.clone(), enums);

            let mut errors = BTreeMap::new();
            for decl in &package.errors {
                if matches!(decl.name.as_str(), "MissingKey" | "Closed") {
                    self.diag.add(
                        decl.name_pos.clone(),
                        format!(
                            "error {:?} is compiler-owned and cannot be declared",
                            decl.name
                        ),
                    );
                    continue;
                }
                if errors
                    .insert(
                        decl.name.clone(),
                        DeclVisibility {
                            exported: decl.exported,
                        },
                    )
                    .is_some()
                {
                    self.diag.add(
                        decl.name_pos.clone(),
                        format!("error {:?} is already declared", decl.name),
                    );
                }
            }
            self.errors.insert(path.clone(), errors);

            let mut functions = BTreeMap::new();
            for decl in &package.functions {
                if decl.receiver.is_some() {
                    continue;
                }
                if is_builtin_function(&decl.name) {
                    self.diag.add(
                        decl.name_pos.clone(),
                        format!("function {:?} is already declared", decl.name),
                    );
                    continue;
                }
                if functions
                    .insert(
                        decl.name.clone(),
                        DeclVisibility {
                            exported: decl.exported,
                        },
                    )
                    .is_some()
                {
                    self.diag.add(
                        decl.name_pos.clone(),
                        format!("function {:?} is already declared", decl.name),
                    );
                }
            }
            self.functions.insert(path.clone(), functions);

            let mut imports = BTreeMap::new();
            for import in &package.imports {
                if let Some(existing) = imports.insert(import.name.clone(), import.target.clone())
                    && existing != import.target
                {
                    self.diag.add(
                        import.decl.path_pos.clone(),
                        format!("import qualifier {:?} is ambiguous", import.name),
                    );
                }
            }
            self.imports.insert(path.clone(), imports);
        }
    }

    fn validate_exported_api(&mut self) {
        for (path, package) in &self.graph.packages {
            for decl in &package.structs {
                if !decl.exported {
                    continue;
                }
                for field in &decl.fields {
                    if !field.exported {
                        continue;
                    }
                    self.validate_exported_local_type_ref(
                        path,
                        &field.type_ref,
                        None,
                        "struct",
                        &decl.name,
                    );
                }
            }
            for decl in &package.interfaces {
                if !decl.exported {
                    continue;
                }
                for method in &decl.methods {
                    for param in &method.params {
                        self.validate_exported_local_type_ref(
                            path,
                            &param.type_ref,
                            None,
                            "interface",
                            &decl.name,
                        );
                    }
                    self.validate_exported_local_type_ref(
                        path,
                        &method.return_type,
                        None,
                        "interface",
                        &decl.name,
                    );
                }
            }
            for decl in &package.enums {
                if !decl.exported {
                    continue;
                }
                for case in &decl.cases {
                    for field in &case.fields {
                        self.validate_exported_local_type_ref(
                            path,
                            &field.type_ref,
                            None,
                            "enum",
                            &decl.name,
                        );
                    }
                }
            }
            for decl in &package.functions {
                if !decl.exported {
                    continue;
                }
                let type_params = type_param_set(&decl.type_params);
                let allowed = Some(&type_params);
                if let Some(receiver) = &decl.receiver {
                    self.validate_exported_local_type_ref(
                        path,
                        &receiver.type_ref,
                        allowed,
                        "method",
                        &decl.name,
                    );
                }
                for need in &decl.needs {
                    self.validate_exported_local_type_ref(path, need, None, "function", &decl.name);
                }
                for param in &decl.params {
                    self.validate_exported_local_type_ref(
                        path,
                        &param.type_ref,
                        allowed,
                        "function",
                        &decl.name,
                    );
                }
                self.validate_exported_local_type_ref(
                    path,
                    &decl.return_type,
                    allowed,
                    "function",
                    &decl.name,
                );
            }
        }
    }

    fn validate_exported_local_type_ref(
        &mut self,
        package_id: &PackageId,
        ref_: &TypeRef,
        type_params: Option<&BTreeSet<String>>,
        owner_kind: &str,
        owner_name: &str,
    ) {
        for arg in &ref_.type_args {
            self.validate_exported_local_type_ref(
                package_id,
                arg,
                type_params,
                owner_kind,
                owner_name,
            );
        }

        match ref_.kind {
            TypeRefKind::Errorable
            | TypeRefKind::Pointer
            | TypeRefKind::Array
            | TypeRefKind::Slice
            | TypeRefKind::Chan => {
                if let Some(elem) = ref_.elem.as_deref() {
                    self.validate_exported_local_type_ref(
                        package_id,
                        elem,
                        type_params,
                        owner_kind,
                        owner_name,
                    );
                }
                return;
            }
            TypeRefKind::Map => {
                if let Some(key) = ref_.key.as_deref() {
                    self.validate_exported_local_type_ref(
                        package_id,
                        key,
                        type_params,
                        owner_kind,
                        owner_name,
                    );
                }
                if let Some(value) = ref_.value.as_deref() {
                    self.validate_exported_local_type_ref(
                        package_id,
                        value,
                        type_params,
                        owner_kind,
                        owner_name,
                    );
                }
                return;
            }
            TypeRefKind::Function => {
                for param in &ref_.params {
                    self.validate_exported_local_type_ref(
                        package_id,
                        param,
                        type_params,
                        owner_kind,
                        owner_name,
                    );
                }
                if let Some(return_type) = ref_.return_type.as_deref() {
                    self.validate_exported_local_type_ref(
                        package_id,
                        return_type,
                        type_params,
                        owner_kind,
                        owner_name,
                    );
                }
                return;
            }
            TypeRefKind::Named => {}
        }

        if is_builtin_type(&ref_.name)
            || ref_.name.contains('.')
            || type_params.is_some_and(|params| params.contains(&ref_.name))
        {
            return;
        }

        let hidden_local_type = self
            .structs
            .get(package_id)
            .and_then(|decls| decls.get(&ref_.name))
            .or_else(|| {
                self.interfaces
                    .get(package_id)
                    .and_then(|decls| decls.get(&ref_.name))
            })
            .or_else(|| {
                self.enums
                    .get(package_id)
                    .and_then(|decls| decls.get(&ref_.name))
            })
            .is_some_and(|decl| !decl.exported);
        if hidden_local_type {
            self.diag.add(
                ref_.pos.clone(),
                format!(
                    "exported {owner_kind} {owner_name:?} cannot use non-exported type {:?}",
                    ref_.name
                ),
            );
        }
    }

    fn lower_interfaces(&mut self, package: &Package) -> Vec<InterfaceDecl> {
        for decl in package.interfaces.iter().filter(|decl| decl.derives_http) {
            self.check_derived_methods(package, decl);
        }
        package
            .interfaces
            .iter()
            .map(|decl| InterfaceDecl {
                interface_pos: decl.interface_pos.clone(),
                exported: decl.exported,
                derives_http: decl.derives_http,
                name: canonical_decl_name(&self.graph.entry, package, &decl.name),
                name_pos: decl.name_pos.clone(),
                methods: decl
                    .methods
                    .iter()
                    .map(|method| InterfaceMethodDecl {
                        name: method.name.clone(),
                        name_pos: method.name_pos.clone(),
                        params: self.lower_params(package, &method.params, None),
                        return_type: self.rewrite_type_ref(package, &method.return_type, None),
                        return_is_bang: method.return_is_bang,
                    })
                    .collect(),
            })
            .collect()
    }

    fn check_derived_fields(&mut self, package: &Package, decl: &StructDecl) {
        for field in &decl.fields {
            let subject = format!(
                "@derive(json) does not support field {:?} of type {}",
                field.name, field.type_ref
            );
            self.check_json_type(package, &field.type_ref, &subject);
        }
    }

    fn check_derived_methods(&mut self, package: &Package, decl: &InterfaceDecl) {
        for method in &decl.methods {
            for param in &method.params {
                let subject = format!(
                    "@derive(http) does not support parameter {:?} of type {}",
                    param.name, param.type_ref
                );
                self.check_json_type(package, &param.type_ref, &subject);
            }
            let subject = format!(
                "@derive(http) does not support result type {} of method {:?}",
                method.return_type, method.name
            );
            self.check_json_type(package, &method.return_type, &subject);
        }
    }

    fn check_json_type(&mut self, package: &Package, mut type_ref: &TypeRef, subject: &str) {
        while let Some(inner) = type_ref.elem.as_deref().or(type_ref.value.as_deref()) {
            type_ref = inner;
        }
        let (owner, name) = match type_ref.name.split_once('.') {
            Some((import, member)) => (self.import_target(package, import), member),
            None => (Some(package), type_ref.name.as_str()),
        };
        let Some(owner) = owner else { return };
        if self.type_kind(&owner.id, name).is_none() {
            return;
        }
        let decoder = from_json_name(name);
        let supported = owner.functions.iter().any(|function| {
            function.name == "to_json"
                && function
                    .receiver
                    .as_ref()
                    .is_some_and(|receiver| receiver.type_ref.to_string() == name)
        }) && owner
            .functions
            .iter()
            .any(|function| function.receiver.is_none() && function.name == decoder);
        if !supported {
            self.diag.add(
                type_ref.pos.clone(),
                format!("{subject}; {type_ref} needs a to_json method and a {decoder} function"),
            );
        }
    }

    fn lower_structs(&mut self, package: &Package) -> Vec<StructDecl> {
        package
            .structs
            .iter()
            .map(|decl| {
                if decl.derives_json {
                    self.check_derived_fields(package, decl);
                }
                let type_params = type_param_set(&decl.type_params);
                StructDecl {
                    derives_json: decl.derives_json,
                    struct_pos: decl.struct_pos.clone(),
                    exported: decl.exported,
                    resource: decl.resource,
                    name: canonical_decl_name(&self.graph.entry, package, &decl.name),
                    name_pos: decl.name_pos.clone(),
                    type_params: decl.type_params.clone(),
                    fields: decl
                        .fields
                        .iter()
                        .map(|field| StructField {
                            exported: field.exported,
                            name: field.name.clone(),
                            name_pos: field.name_pos.clone(),
                            type_ref: self.rewrite_type_ref(
                                package,
                                &field.type_ref,
                                Some(&type_params),
                            ),
                        })
                        .collect(),
                }
            })
            .collect()
    }

    fn lower_enums(&mut self, package: &Package) -> Vec<EnumDecl> {
        package
            .enums
            .iter()
            .map(|decl| EnumDecl {
                enum_pos: decl.enum_pos.clone(),
                exported: decl.exported,
                name: canonical_decl_name(&self.graph.entry, package, &decl.name),
                name_pos: decl.name_pos.clone(),
                cases: decl
                    .cases
                    .iter()
                    .map(|case| EnumCaseDecl {
                        name: case.name.clone(),
                        name_pos: case.name_pos.clone(),
                        fields: case
                            .fields
                            .iter()
                            .map(|field| StructField {
                                exported: true,
                                name: field.name.clone(),
                                name_pos: field.name_pos.clone(),
                                type_ref: self.rewrite_type_ref(package, &field.type_ref, None),
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect()
    }

    fn lower_errors(&self, package: &Package) -> Vec<ErrorDecl> {
        package
            .errors
            .iter()
            .filter(|decl| !matches!(decl.name.as_str(), "MissingKey" | "Closed"))
            .map(|decl| ErrorDecl {
                error_pos: decl.error_pos.clone(),
                exported: decl.exported,
                name: canonical_decl_name(&self.graph.entry, package, &decl.name),
                name_pos: decl.name_pos.clone(),
            })
            .collect()
    }

    fn lower_functions(&mut self, package: &Package) -> Vec<FunctionDecl> {
        package
            .functions
            .iter()
            .map(|decl| {
                let type_params = type_param_set(&decl.type_params);
                let receiver = decl.receiver.as_ref().map(|receiver| ReceiverDecl {
                    moved: receiver.moved,
                    name: receiver.name.clone(),
                    name_pos: receiver.name_pos.clone(),
                    type_ref: self.rewrite_type_ref(
                        package,
                        &receiver.type_ref,
                        Some(&type_params),
                    ),
                });
                let name = if receiver.is_some() {
                    decl.name.clone()
                } else {
                    canonical_function_name(self.graph, package, &decl.name)
                };
                let mut function_scope = decl
                    .params
                    .iter()
                    .map(|param| param.name.clone())
                    .collect::<BTreeSet<_>>();
                if let Some(receiver) = &decl.receiver {
                    function_scope.insert(receiver.name.clone());
                }
                let mut params = self.lower_params(package, &decl.params, Some(&type_params));
                self.current = Current {
                    id: function_id(package, decl),
                    is_root: self.is_root(package, decl),
                    is_method: decl.receiver.is_some(),
                };
                let id = self.current.id.clone();
                self.services = if self.current.is_method {
                    Vec::new()
                } else {
                    self.needs.get(&id).cloned().unwrap_or_default()
                };
                if !self.current.is_root {
                    params.extend(self.services.iter().map(|service| Param {
                        moved: false,
                        name: service_local(service),
                        name_pos: decl.name_pos.clone(),
                        type_ref: TypeRef::named(service, decl.name_pos.clone()),
                    }));
                }
                self.local_scopes.push(function_scope);
                let mut body = self.rewrite_block(package, &decl.body, Some(&type_params));
                self.local_scopes.pop();
                self.services.clear();
                if self.current.is_root {
                    let services = self.needs.get(&id).cloned().unwrap_or_default();
                    let bindings = services
                        .iter()
                        .filter_map(|service| self.system_binding(service, &decl.name_pos))
                        .collect::<Vec<_>>();
                    body.stmts.splice(0..0, bindings);
                }

                FunctionDecl {
                    exported: decl.exported,
                    host_intrinsic: decl.host_intrinsic,
                    root: decl.root,
                    name,
                    name_pos: decl.name_pos.clone(),
                    type_params: decl.type_params.clone(),
                    receiver,
                    params,
                    return_type: self.rewrite_type_ref(
                        package,
                        &decl.return_type,
                        Some(&type_params),
                    ),
                    return_is_bang: decl.return_is_bang,
                    needs: Vec::new(),
                    body,
                }
            })
            .collect()
    }

    /// `main` and tests: they receive the real services that they list.
    fn is_root(&self, package: &Package, decl: &FunctionDecl) -> bool {
        decl.root
            || (package.id == self.graph.entry && decl.receiver.is_none() && decl.name == "main")
    }

    /// Starts with the services that signatures declare.
    fn index_needs(&mut self, packages: &[&Package]) {
        for package in packages {
            for decl in &package.functions {
                let mut services = Vec::new();
                for need in &decl.needs {
                    let Some(service) = self.service_type(package, need) else {
                        continue;
                    };
                    if services.contains(&service.name) {
                        self.diag.add(
                            need.pos.clone(),
                            format!("service {:?} is already declared", need.name),
                        );
                        continue;
                    }
                    services.push(service.name);
                }
                if decl.receiver.is_none() {
                    self.needs.insert(function_id(package, decl), services);
                }
            }
        }
    }

    /// Gives each function the services that its callees need, also through
    /// recursion.
    fn spread_needs(&mut self) {
        let references = std::mem::take(&mut self.references);
        let mut callers = BTreeMap::<&FunctionId, Vec<&Reference>>::new();
        for reference in &references {
            callers.entry(&reference.to).or_default().push(reference);
        }
        let mut changed = self.needs.keys().cloned().collect::<Vec<_>>();
        while let Some(callee) = changed.pop() {
            let services = self.needs[&callee].clone();
            for reference in callers.get(&callee).into_iter().flatten() {
                for service in &services {
                    let needs = self.needs.entry(reference.from.clone()).or_default();
                    if reference.bound.contains(service) || needs.contains(service) {
                        continue;
                    }
                    needs.push(service.clone());
                    self.uses.insert(
                        (reference.from.clone(), service.clone()),
                        (reference.pos.clone(), Some(callee.clone())),
                    );
                    changed.push(reference.from.clone());
                }
            }
        }
    }

    /// Reports the signatures that hide a service. The compiler works out the
    /// services of a private function that lists none.
    fn check_needs(&mut self, packages: &[&Package]) {
        for package in packages {
            for decl in &package.functions {
                let is_root = self.is_root(package, decl);
                if decl.receiver.is_some() || !(decl.exported || is_root || !decl.needs.is_empty())
                {
                    continue;
                }
                let id = function_id(package, decl);
                let declared = decl
                    .needs
                    .iter()
                    .filter_map(|need| self.service_name(package, need))
                    .collect::<Vec<_>>();
                let mut hidden = Vec::new();
                for service in self.needs.get(&id).cloned().unwrap_or_default() {
                    let is_declared = declared.contains(&service);
                    if is_root && self.system_function(&service).is_none() {
                        let (pos, _) = self
                            .uses
                            .get(&(id.clone(), service.clone()))
                            .cloned()
                            .unwrap_or_else(|| (decl.name_pos.clone(), None));
                        self.diag.add(
                            pos,
                            format!(
                                "service {service:?} has no provider here: {}; bind it with provide",
                                self.use_path(&id, &service)
                            ),
                        );
                    } else if !(is_declared || is_root && service == PRINT_SERVICE) {
                        hidden.push(service);
                    }
                }
                if hidden.is_empty() {
                    continue;
                }
                let clause = declared
                    .iter()
                    .chain(&hidden)
                    .map(|service| self.service_in(package, service))
                    .collect::<Vec<_>>()
                    .join(", ");
                let paths = hidden
                    .iter()
                    .map(|service| self.use_path(&id, service))
                    .collect::<Vec<_>>()
                    .join("; ");
                let subject = if is_root && decl.name != "main" {
                    "this test".to_owned()
                } else {
                    format!("function {:?}", decl.name)
                };
                self.diag.add(
                    decl.name_pos.clone(),
                    format!("{subject} must declare needs {{ {clause} }}: {paths}"),
                );
            }
        }
    }

    /// The service as code in `package` spells it.
    fn service_in(&self, package: &Package, service: &str) -> String {
        let own = canonical_decl_name(&self.graph.entry, package, "");
        service.strip_prefix(&own).unwrap_or(service).to_owned()
    }

    /// How a function comes to use a service: `total -> load -> fs.Read`.
    fn use_path(&self, id: &FunctionId, service: &str) -> String {
        let mut path = vec![source_function_name(&id.1).to_owned()];
        let mut seen = BTreeSet::from([id.clone()]);
        let mut next = id.clone();
        while let Some((_, Some(callee))) = self.uses.get(&(next, service.to_owned())) {
            if !seen.insert(callee.clone()) {
                break;
            }
            path.push(callee.1.clone());
            next = callee.clone();
        }
        path.push(service.to_owned());
        path.join(" -> ")
    }

    /// The function that makes the real form of a library service, such as
    /// `time.system_clock` for `time.Clock`.
    fn system_function(&self, service: &str) -> Option<String> {
        let (import_path, name) = service.rsplit_once('.')?;
        let package = self.graph.packages.values().find(|package| {
            package.stdlib && package.id.subpath.replace('/', ".") == import_path
        })?;
        let function = format!("{SYSTEM_PREFIX}{}", snake_case(name));
        package
            .functions
            .iter()
            .any(|decl| decl.receiver.is_none() && decl.name == function)
            .then(|| canonical_decl_name(&self.graph.entry, package, &function))
    }

    fn system_binding(&self, service: &str, pos: &Position) -> Option<Statement> {
        let function = self.system_function(service)?;
        Some(Statement::Var(Box::new(VarStmt {
            var_pos: pos.clone(),
            name: service_local(service),
            name_pos: pos.clone(),
            type_ref: TypeRef::named(service, pos.clone()),
            value: Some(Expression::Call(Box::new(CallExpr {
                callee: Expression::Ident(Box::new(IdentExpr {
                    name: function,
                    name_pos: pos.clone(),
                })),
                args: Vec::new(),
            }))),
            provides: true,
        })))
    }

    /// Reports a call that would reach outside the program past a service.
    /// Returns whether it did.
    fn reject_direct_access(
        &mut self,
        package: &Package,
        target: &Package,
        name: &str,
        pos: &Position,
    ) -> bool {
        if package.stdlib || !target.stdlib || pos.file == TEST_RUNNER_FILE {
            return false;
        }
        let decl = target
            .functions
            .iter()
            .find(|decl| decl.receiver.is_none() && decl.exported && decl.name == name);
        if decl.is_some_and(|decl| !decl.host_intrinsic && !name.starts_with(SYSTEM_PREFIX)) {
            return false;
        }
        let service = target.interfaces.iter().find(|service| {
            self.system_function(&canonical_decl_name(
                &self.graph.entry,
                target,
                &service.name,
            ))
            .is_some()
                && (service.methods.iter().any(|method| method.name == name)
                    || format!("{SYSTEM_PREFIX}{}", snake_case(&service.name)) == name)
        });
        let Some(service) = service else {
            if decl.is_some() {
                let advice = match name {
                    "args" | "is_terminal" => format!("; call env.Read.{name}"),
                    _ => String::new(),
                };
                self.diag.add(
                    pos.clone(),
                    format!("{}.{name} is only for the library{advice}", target.name),
                );
            }
            return decl.is_some();
        };
        let service_name = format!("{}.{}", target.name, service.name);
        let advice = if service.methods.iter().any(|method| method.name == name) {
            format!("call {service_name}.{name}")
        } else {
            format!("use {service_name}")
        };
        self.diag.add(
            pos.clone(),
            format!(
                "{}.{name} is not available, because it reaches outside the program without a service; {advice}",
                target.name
            ),
        );
        true
    }

    fn service_name(&self, package: &Package, ref_: &TypeRef) -> Option<String> {
        let (owner, name) = match ref_.name.split_once('.') {
            Some((import, member)) => (self.import_target(package, import)?, member),
            None => (package, ref_.name.as_str()),
        };
        (self.type_kind(&owner.id, name) == Some("interface"))
            .then(|| canonical_decl_name(&self.graph.entry, owner, name))
    }

    fn service_type(&mut self, package: &Package, ref_: &TypeRef) -> Option<TypeRef> {
        let (owner, name) = match ref_.name.split_once('.') {
            Some((import, member)) => (self.import_target(package, import), member),
            None => (Some(package), ref_.name.as_str()),
        };
        let is_interface = ref_.kind == TypeRefKind::Named
            && ref_.type_args.is_empty()
            && owner.is_some_and(|owner| self.type_kind(&owner.id, name) == Some("interface"));
        if !is_interface {
            self.diag.add(
                ref_.pos.clone(),
                format!("service {:?} must be an interface", ref_.to_string()),
            );
            return None;
        }
        Some(self.rewrite_type_ref(package, ref_, None))
    }

    /// Resolves `Files.read` or `fs.Files.read` to the bound service value.
    fn rewrite_service_method(
        &mut self,
        package: &Package,
        callee: &Expression,
    ) -> Option<Expression> {
        let Expression::Selector(method) = callee else {
            return None;
        };
        let inner = self.rewrite_service(package, &method.inner)?;
        Some(Expression::Selector(Box::new(SelectorExpr {
            inner,
            dot_pos: method.dot_pos.clone(),
            name: method.name.clone(),
            name_pos: method.name_pos.clone(),
        })))
    }

    /// Resolves the name of a service interface to its bound value.
    fn rewrite_service(
        &mut self,
        package: &Package,
        expression: &Expression,
    ) -> Option<Expression> {
        let (owner, name, pos) = match expression {
            Expression::Ident(ident) if !self.local_is_visible(&ident.name) => {
                (package, &ident.name, &ident.name_pos)
            }
            Expression::Selector(selector) => {
                let Expression::Ident(qualifier) = &selector.inner else {
                    return None;
                };
                if self.local_is_visible(&qualifier.name) {
                    return None;
                }
                (
                    self.import_target(package, &qualifier.name)?,
                    &selector.name,
                    &qualifier.name_pos,
                )
            }
            _ => return None,
        };
        if self.type_kind(&owner.id, name) != Some("interface") {
            return None;
        }
        let service = canonical_decl_name(&self.graph.entry, owner, name);
        Some(self.service_value(&service, pos, None))
    }

    /// The value of a service. A use that nothing here binds becomes a need of
    /// the function.
    fn service_value(
        &mut self,
        service: &str,
        pos: &Position,
        callee: Option<FunctionId>,
    ) -> Expression {
        if !self.services.iter().any(|bound| bound == service) {
            if self.current.is_method {
                let through = callee.map_or(String::new(), |callee| {
                    format!(", which {} needs", callee.1)
                });
                self.diag.add(
                    pos.clone(),
                    format!(
                        "a method cannot use service {service:?}{through}; keep the service in a struct field or take it as a parameter, and bind it with provide"
                    ),
                );
            } else {
                let id = self.current.id.clone();
                let needs = self.needs.entry(id.clone()).or_default();
                if !needs.iter().any(|need| need == service) {
                    needs.push(service.to_owned());
                    self.needs_changed = true;
                    self.uses
                        .insert((id, service.to_owned()), (pos.clone(), callee));
                }
            }
        }
        Expression::Ident(Box::new(IdentExpr {
            name: service_local(service),
            name_pos: pos.clone(),
        }))
    }

    /// `print` writes to `stdio.Out`, which `main` and tests always have.
    fn print_service(&mut self, package: &Package, callee: &Expression) -> Option<Expression> {
        let Expression::Ident(ident) = callee else {
            return None;
        };
        let is_bound = self.services.iter().any(|bound| bound == PRINT_SERVICE);
        if ident.name != "print"
            || self.local_is_visible("print")
            || (self.current.is_root && !is_bound)
            || (package.stdlib && package.id.subpath == "stdio")
        {
            return None;
        }
        Some(Expression::Selector(Box::new(SelectorExpr {
            inner: self.service_value(PRINT_SERVICE, &ident.name_pos, None),
            dot_pos: ident.name_pos.clone(),
            name: ident.name.clone(),
            name_pos: ident.name_pos.clone(),
        })))
    }

    /// The service arguments that a call to a function with `needs` receives
    /// from the services bound at the call.
    fn service_args(&mut self, package: &Package, callee: &Expression) -> Vec<Expression> {
        let callee = match callee {
            Expression::TypeApplication(applied) => &applied.inner,
            callee => callee,
        };
        let (owner, name, pos) = match callee {
            Expression::Ident(ident) if !self.local_is_visible(&ident.name) => {
                (package, &ident.name, &ident.name_pos)
            }
            Expression::Selector(selector) => {
                let Expression::Ident(qualifier) = &selector.inner else {
                    return Vec::new();
                };
                if self.local_is_visible(&qualifier.name) {
                    return Vec::new();
                }
                let Some(target) = self.import_target(package, &qualifier.name) else {
                    return Vec::new();
                };
                (target, &selector.name, &selector.name_pos)
            }
            _ => return Vec::new(),
        };
        let Some(decl) = owner
            .functions
            .iter()
            .find(|decl| decl.receiver.is_none() && &decl.name == name)
        else {
            return Vec::new();
        };
        self.needed_services(owner, decl, pos)
    }

    fn needed_services(
        &mut self,
        owner: &Package,
        decl: &FunctionDecl,
        pos: &Position,
    ) -> Vec<Expression> {
        if self.is_root(owner, decl) {
            if pos.file != TEST_RUNNER_FILE {
                self.diag.add(
                    pos.clone(),
                    format!(
                        "function {:?} cannot be called, because it receives the real services; move its code to another function",
                        decl.name
                    ),
                );
            }
            return Vec::new();
        }
        let id = function_id(owner, decl);
        if !self.current.is_method {
            self.references.push(Reference {
                from: self.current.id.clone(),
                to: id.clone(),
                bound: self.services.clone(),
                pos: pos.clone(),
            });
        }
        let needs = self.needs.get(&id).cloned().unwrap_or_default();
        needs
            .iter()
            .map(|service| self.service_value(service, pos, Some(id.clone())))
            .collect()
    }

    fn lower_params(
        &mut self,
        package: &Package,
        params: &[Param],
        type_params: Option<&BTreeSet<String>>,
    ) -> Vec<Param> {
        params
            .iter()
            .map(|param| Param {
                moved: param.moved,
                name: param.name.clone(),
                name_pos: param.name_pos.clone(),
                type_ref: self.rewrite_type_ref(package, &param.type_ref, type_params),
            })
            .collect()
    }

    fn rewrite_type_ref(
        &mut self,
        package: &Package,
        ref_: &TypeRef,
        type_params: Option<&BTreeSet<String>>,
    ) -> TypeRef {
        let mut out = ref_.clone();
        out.type_args = ref_
            .type_args
            .iter()
            .map(|arg| self.rewrite_type_ref(package, arg, type_params))
            .collect();

        match ref_.kind {
            TypeRefKind::Errorable
            | TypeRefKind::Pointer
            | TypeRefKind::Array
            | TypeRefKind::Slice
            | TypeRefKind::Chan => {
                out.elem = ref_
                    .elem
                    .as_deref()
                    .map(|elem| Box::new(self.rewrite_type_ref(package, elem, type_params)));
                return out;
            }
            TypeRefKind::Map => {
                out.key = ref_
                    .key
                    .as_deref()
                    .map(|key| Box::new(self.rewrite_type_ref(package, key, type_params)));
                out.value = ref_
                    .value
                    .as_deref()
                    .map(|value| Box::new(self.rewrite_type_ref(package, value, type_params)));
                return out;
            }
            TypeRefKind::Function => {
                out.params = ref_
                    .params
                    .iter()
                    .map(|param| self.rewrite_type_ref(package, param, type_params))
                    .collect();
                out.return_type = ref_
                    .return_type
                    .as_deref()
                    .map(|ret| Box::new(self.rewrite_type_ref(package, ret, type_params)));
                return out;
            }
            TypeRefKind::Named => {}
        }

        if type_params.is_some_and(|params| params.contains(&ref_.name))
            || is_builtin_type(&ref_.name)
        {
            return out;
        }

        if let Some((import_name, member)) = ref_.name.split_once('.') {
            if let Some(target) = self.import_target(package, import_name)
                && let Some(type_kind) = self.type_kind(&target.id, member)
            {
                if !self.type_exported(&target.id, member) {
                    self.diag.add(
                        ref_.pos.clone(),
                        format!(
                            "package {:?} does not export {type_kind} {member:?}",
                            target.name
                        ),
                    );
                    return out;
                }
                out.name = canonical_decl_name(&self.graph.entry, target, member);
            } else {
                // The name can match a library type that this file does not import.
                self.diag
                    .add(ref_.pos.clone(), format!("unknown type {:?}", ref_.name));
                out.name = TYPE_INVALID.to_owned();
            }
            return out;
        }

        if self.type_kind(&package.id, &ref_.name).is_some() {
            out.name = canonical_decl_name(&self.graph.entry, package, &ref_.name);
        }
        out
    }

    fn rewrite_block(
        &mut self,
        package: &Package,
        block: &BlockStmt,
        type_params: Option<&BTreeSet<String>>,
    ) -> BlockStmt {
        self.local_scopes.push(BTreeSet::new());
        let outer_services = self.services.len();
        let stmts = block
            .stmts
            .iter()
            .map(|stmt| self.rewrite_statement(package, stmt, type_params))
            .collect();
        self.services.truncate(outer_services);
        self.local_scopes.pop();
        BlockStmt {
            lbrace: block.lbrace.clone(),
            stmts,
        }
    }

    fn rewrite_statement(
        &mut self,
        package: &Package,
        stmt: &Statement,
        type_params: Option<&BTreeSet<String>>,
    ) -> Statement {
        match stmt {
            Statement::Block(block) => {
                Statement::Block(Box::new(self.rewrite_block(package, block, type_params)))
            }
            Statement::Let(stmt) => {
                let value = self.rewrite_expr(package, &stmt.value, type_params);
                self.declare_local(&stmt.name);
                Statement::Let(Box::new(LetStmt {
                    let_pos: stmt.let_pos.clone(),
                    name: stmt.name.clone(),
                    name_pos: stmt.name_pos.clone(),
                    value,
                }))
            }
            Statement::Var(stmt) => {
                let value = stmt
                    .value
                    .as_ref()
                    .map(|expr| self.rewrite_expr(package, expr, type_params));
                if stmt.provides {
                    let Some(service) = self.service_type(package, &stmt.type_ref) else {
                        return Statement::Block(Box::new(BlockStmt {
                            lbrace: stmt.var_pos.clone(),
                            stmts: Vec::new(),
                        }));
                    };
                    self.services.push(service.name.clone());
                    return Statement::Var(Box::new(VarStmt {
                        name: service_local(&service.name),
                        type_ref: service,
                        value,
                        ..VarStmt::clone(stmt)
                    }));
                }
                self.declare_local(&stmt.name);
                Statement::Var(Box::new(VarStmt {
                    var_pos: stmt.var_pos.clone(),
                    name: stmt.name.clone(),
                    name_pos: stmt.name_pos.clone(),
                    type_ref: self.rewrite_type_ref(package, &stmt.type_ref, type_params),
                    value,
                    provides: false,
                }))
            }
            Statement::Assign(stmt) => Statement::Assign(Box::new(AssignStmt {
                target: self.rewrite_expr(package, &stmt.target, type_params),
                value: self.rewrite_expr(package, &stmt.value, type_params),
            })),
            Statement::CompoundAssign(stmt) => {
                Statement::CompoundAssign(Box::new(CompoundAssignStmt {
                    target: self.rewrite_expr(package, &stmt.target, type_params),
                    operator: stmt.operator,
                    op_pos: stmt.op_pos.clone(),
                    value: self.rewrite_expr(package, &stmt.value, type_params),
                }))
            }
            Statement::If(stmt) => Statement::If(Box::new(IfStmt {
                if_pos: stmt.if_pos.clone(),
                cond: self.rewrite_expr(package, &stmt.cond, type_params),
                then_block: self.rewrite_block(package, &stmt.then_block, type_params),
                else_stmt: stmt
                    .else_stmt
                    .as_ref()
                    .map(|stmt| self.rewrite_statement(package, stmt, type_params)),
            })),
            Statement::For(stmt) => {
                self.local_scopes.push(BTreeSet::new());
                let rewritten = ForStmt {
                    for_pos: stmt.for_pos.clone(),
                    init: stmt
                        .init
                        .as_ref()
                        .map(|stmt| self.rewrite_statement(package, stmt, type_params)),
                    cond: stmt
                        .cond
                        .as_ref()
                        .map(|expr| self.rewrite_expr(package, expr, type_params)),
                    post: stmt
                        .post
                        .as_ref()
                        .map(|stmt| self.rewrite_statement(package, stmt, type_params)),
                    body: self.rewrite_block(package, &stmt.body, type_params),
                };
                self.local_scopes.pop();
                Statement::For(Box::new(rewritten))
            }
            Statement::Break(stmt) => Statement::Break(stmt.clone()),
            Statement::Continue(stmt) => Statement::Continue(stmt.clone()),
            Statement::Return(stmt) => Statement::Return(Box::new(ReturnStmt {
                return_pos: stmt.return_pos.clone(),
                value: stmt
                    .value
                    .as_ref()
                    .map(|expr| self.rewrite_expr(package, expr, type_params)),
            })),
            Statement::Match(stmt) => {
                let value = self.rewrite_expr(package, &stmt.value, type_params);
                let arms = stmt
                    .arms
                    .iter()
                    .map(|arm| {
                        self.local_scopes.push(BTreeSet::new());
                        if !arm.bind_ignore {
                            self.declare_local(&arm.bind_name);
                        }
                        let body = self.rewrite_block(package, &arm.body, type_params);
                        self.local_scopes.pop();
                        MatchArm {
                            case_pos: arm.case_pos.clone(),
                            enum_type: self.rewrite_type_ref(package, &arm.enum_type, type_params),
                            case_name: arm.case_name.clone(),
                            case_name_pos: arm.case_name_pos.clone(),
                            bind_name: arm.bind_name.clone(),
                            bind_name_pos: arm.bind_name_pos.clone(),
                            bind_ignore: arm.bind_ignore,
                            body,
                        }
                    })
                    .collect();
                let else_body = stmt
                    .else_body
                    .as_ref()
                    .map(|block| self.rewrite_block(package, block, type_params));
                Statement::Match(Box::new(MatchStmt {
                    match_pos: stmt.match_pos.clone(),
                    value,
                    arms,
                    else_body,
                }))
            }
            Statement::Expr(stmt) => Statement::Expr(Box::new(ExprStmt {
                expr: self.rewrite_expr(package, &stmt.expr, type_params),
            })),
            Statement::Spawn(stmt) => {
                Statement::Spawn(Box::new(self.rewrite_spawn(package, stmt, type_params)))
            }
        }
    }

    fn rewrite_spawn(
        &mut self,
        package: &Package,
        stmt: &SpawnStmt,
        type_params: Option<&BTreeSet<String>>,
    ) -> SpawnStmt {
        let mut call = self.rewrite_expr(package, &stmt.call, type_params);
        if let (Expression::Call(source), Expression::Call(call)) = (&stmt.call, &mut call) {
            // A task owns its arguments, and a service stays bound.
            for service in call.args.iter_mut().skip(source.args.len()) {
                *service = Expression::Call(Box::new(CallExpr {
                    callee: Expression::Ident(Box::new(IdentExpr {
                        name: "clone".to_string(),
                        name_pos: service.pos(),
                    })),
                    args: vec![service.clone()],
                }));
            }
        }
        SpawnStmt {
            spawn_pos: stmt.spawn_pos.clone(),
            call,
        }
    }

    fn rewrite_expr(
        &mut self,
        package: &Package,
        expression: &Expression,
        type_params: Option<&BTreeSet<String>>,
    ) -> Expression {
        match expression {
            Expression::Ident(expr) => {
                if self.local_is_visible(&expr.name) {
                    return Expression::Ident(expr.clone());
                }
                self.function_value(package, &expr.name, &expr.name_pos)
                    .or_else(|| self.rewrite_service(package, expression))
                    .unwrap_or_else(|| Expression::Ident(expr.clone()))
            }
            Expression::Int(expr) => Expression::Int(expr.clone()),
            Expression::Char(expr) => Expression::Char(expr.clone()),
            Expression::String(expr) => Expression::String(expr.clone()),
            Expression::Bool(expr) => Expression::Bool(expr.clone()),
            Expression::Nil(expr) => Expression::Nil(expr.clone()),
            Expression::Error(expr) => self.rewrite_local_error(package, expr),
            Expression::Group(expr) => Expression::Group(Box::new(GroupExpr {
                inner: self.rewrite_expr(package, &expr.inner, type_params),
            })),
            Expression::FunctionLiteral(expr) => {
                self.local_scopes
                    .push(expr.params.iter().map(|param| param.name.clone()).collect());
                let body = self.rewrite_block(package, &expr.body, type_params);
                self.local_scopes.pop();
                Expression::FunctionLiteral(Box::new(FunctionLiteralExpr {
                    fn_pos: expr.fn_pos.clone(),
                    enclosing_function: expr.enclosing_function.clone(),
                    params: self.lower_params(package, &expr.params, type_params),
                    return_type: self.rewrite_type_ref(package, &expr.return_type, type_params),
                    return_is_bang: expr.return_is_bang,
                    body,
                }))
            }
            Expression::Spawn(expr) => {
                Expression::Spawn(Box::new(self.rewrite_spawn(package, expr, type_params)))
            }
            Expression::Taskgroup(expr) => Expression::Taskgroup(Box::new(TaskgroupExpr {
                taskgroup_pos: expr.taskgroup_pos.clone(),
                race: expr.race,
                result_type: self.rewrite_type_ref(package, &expr.result_type, type_params),
                body: self.rewrite_block(package, &expr.body, type_params),
            })),
            Expression::TypeApplication(expr) => {
                Expression::TypeApplication(Box::new(TypeApplicationExpr {
                    inner: self.rewrite_expr(package, &expr.inner, type_params),
                    lbracket_pos: expr.lbracket_pos.clone(),
                    type_args: expr
                        .type_args
                        .iter()
                        .map(|arg| self.rewrite_type_ref(package, arg, type_params))
                        .collect(),
                }))
            }
            Expression::Call(expr) => {
                let callee = self
                    .print_service(package, &expr.callee)
                    .or_else(|| self.rewrite_service_method(package, &expr.callee))
                    .unwrap_or_else(|| self.rewrite_callee(package, &expr.callee, type_params));
                let mut args = expr
                    .args
                    .iter()
                    .map(|arg| self.rewrite_expr(package, arg, type_params))
                    .collect::<Vec<_>>();
                args.extend(self.service_args(package, &expr.callee));
                Expression::Call(Box::new(CallExpr { callee, args }))
            }
            Expression::Unary(expr) => Expression::Unary(Box::new(UnaryExpr {
                operator: expr.operator,
                op_pos: expr.op_pos.clone(),
                inner: self.rewrite_expr(package, &expr.inner, type_params),
            })),
            Expression::Binary(expr) => Expression::Binary(Box::new(BinaryExpr {
                left: self.rewrite_expr(package, &expr.left, type_params),
                operator: expr.operator,
                op_pos: expr.op_pos.clone(),
                right: self.rewrite_expr(package, &expr.right, type_params),
            })),
            Expression::Selector(expr) => {
                if let Some(rewritten) = self.rewrite_enum_case_selector(package, expr) {
                    return rewritten;
                }
                if let Some(rewritten) = self.rewrite_imported_function_value(package, expr) {
                    return rewritten;
                }
                if let Some(service) = self.rewrite_service(package, expression) {
                    return service;
                }
                if let Some(rewritten) = self.rewrite_imported_error(package, expr) {
                    return rewritten;
                }
                Expression::Selector(Box::new(SelectorExpr {
                    inner: self.rewrite_expr(package, &expr.inner, type_params),
                    dot_pos: expr.dot_pos.clone(),
                    name: expr.name.clone(),
                    name_pos: expr.name_pos.clone(),
                }))
            }
            Expression::Index(expr) => Expression::Index(Box::new(IndexExpr {
                inner: self.rewrite_expr(package, &expr.inner, type_params),
                lbracket_pos: expr.lbracket_pos.clone(),
                index: self.rewrite_expr(package, &expr.index, type_params),
            })),
            Expression::Slice(expr) => Expression::Slice(Box::new(SliceExpr {
                inner: self.rewrite_expr(package, &expr.inner, type_params),
                lbracket_pos: expr.lbracket_pos.clone(),
                start: expr
                    .start
                    .as_ref()
                    .map(|start| self.rewrite_expr(package, start, type_params)),
                colon_pos: expr.colon_pos.clone(),
                end: expr
                    .end
                    .as_ref()
                    .map(|end| self.rewrite_expr(package, end, type_params)),
            })),
            Expression::StructLiteral(expr) => {
                let type_ref = self
                    .rewrite_enum_case_type_ref(package, &expr.type_ref)
                    .unwrap_or_else(|| self.rewrite_type_ref(package, &expr.type_ref, type_params));
                Expression::StructLiteral(Box::new(StructLiteralExpr {
                    type_ref,
                    lbrace: expr.lbrace.clone(),
                    fields: expr
                        .fields
                        .iter()
                        .map(|field| StructLiteralField {
                            name: field.name.clone(),
                            name_pos: field.name_pos.clone(),
                            value: self.rewrite_expr(package, &field.value, type_params),
                        })
                        .collect(),
                }))
            }
            Expression::ArrayLiteral(expr) => {
                Expression::ArrayLiteral(Box::new(ArrayLiteralExpr {
                    type_ref: self.rewrite_type_ref(package, &expr.type_ref, type_params),
                    lbrace: expr.lbrace.clone(),
                    elements: expr
                        .elements
                        .iter()
                        .map(|element| self.rewrite_expr(package, element, type_params))
                        .collect(),
                }))
            }
            Expression::SliceLiteral(expr) => {
                Expression::SliceLiteral(Box::new(SliceLiteralExpr {
                    type_ref: self.rewrite_type_ref(package, &expr.type_ref, type_params),
                    lbrace: expr.lbrace.clone(),
                    elements: expr
                        .elements
                        .iter()
                        .map(|element| self.rewrite_expr(package, element, type_params))
                        .collect(),
                }))
            }
            Expression::MapLiteral(expr) => Expression::MapLiteral(Box::new(MapLiteralExpr {
                type_ref: self.rewrite_type_ref(package, &expr.type_ref, type_params),
                lbrace: expr.lbrace.clone(),
                pairs: expr
                    .pairs
                    .iter()
                    .map(|pair| MapLiteralPair {
                        key: self.rewrite_expr(package, &pair.key, type_params),
                        key_pos: pair.key_pos.clone(),
                        value: self.rewrite_expr(package, &pair.value, type_params),
                        value_pos: pair.value_pos.clone(),
                    })
                    .collect(),
            })),
            Expression::Propagate(expr) => Expression::Propagate(Box::new(PropagateExpr {
                inner: self.rewrite_expr(package, &expr.inner, type_params),
                question_pos: expr.question_pos.clone(),
            })),
            Expression::Handle(expr) => {
                let inner = self.rewrite_expr(package, &expr.inner, type_params);
                self.local_scopes
                    .push(BTreeSet::from([expr.err_name.clone()]));
                let handler = self.rewrite_block(package, &expr.handler, type_params);
                self.local_scopes.pop();
                Expression::Handle(Box::new(HandleExpr {
                    inner,
                    or_pos: expr.or_pos.clone(),
                    err_name: expr.err_name.clone(),
                    err_pos: expr.err_pos.clone(),
                    handler,
                }))
            }
            Expression::Missing(pos) => Expression::Missing(pos.clone()),
        }
    }

    fn rewrite_imported_function_value(
        &mut self,
        package: &Package,
        expr: &SelectorExpr,
    ) -> Option<Expression> {
        let Expression::Ident(qualifier) = &expr.inner else {
            return None;
        };
        if self.local_is_visible(&qualifier.name) {
            return None;
        }
        let target = self.import_target(package, &qualifier.name)?;
        if self.reject_direct_access(package, target, &expr.name, &expr.name_pos) {
            return Some(Expression::Missing(expr.name_pos.clone()));
        }
        let visibility = *self.functions.get(&target.id)?.get(&expr.name)?;
        if !visibility.exported {
            self.diag.add(
                expr.name_pos.clone(),
                format!(
                    "package {:?} does not export function {:?}",
                    target.name, expr.name
                ),
            );
        } else if let Some(value) = self.function_value(target, &expr.name, &expr.name_pos) {
            return Some(value);
        }
        Some(Expression::Ident(Box::new(IdentExpr {
            name: expr.name.clone(),
            name_pos: expr.name_pos.clone(),
        })))
    }

    fn function_value(
        &mut self,
        owner: &Package,
        name: &str,
        pos: &Position,
    ) -> Option<Expression> {
        if name == "main" && owner.id == self.graph.entry {
            return None;
        }
        let decl = owner
            .functions
            .iter()
            .find(|decl| decl.receiver.is_none() && decl.name == name)?;
        let return_type = decl.return_type.to_string();
        if !decl.type_params.is_empty() || return_type == "noreturn" {
            let kind = if return_type == "noreturn" {
                "noreturn"
            } else {
                "generic"
            };
            self.diag.add(
                pos.clone(),
                format!("{kind} function {name:?} cannot be used as a value"),
            );
            return None;
        }
        let services = self.needed_services(owner, decl, pos);
        let call = Expression::Call(Box::new(CallExpr {
            callee: Expression::Ident(Box::new(IdentExpr {
                name: canonical_decl_name(&self.graph.entry, owner, name),
                name_pos: pos.clone(),
            })),
            args: (0..decl.params.len())
                .map(|index| {
                    Expression::Ident(Box::new(IdentExpr {
                        name: forwarded_param_name(index),
                        name_pos: pos.clone(),
                    }))
                })
                .chain(services)
                .collect(),
        }));
        let body = if return_type == "void" && !decl.return_is_bang {
            Statement::Expr(Box::new(ExprStmt { expr: call }))
        } else {
            Statement::Return(Box::new(ReturnStmt {
                return_pos: pos.clone(),
                value: Some(call),
            }))
        };
        Some(Expression::FunctionLiteral(Box::new(FunctionLiteralExpr {
            fn_pos: pos.clone(),
            enclosing_function: String::new(),
            params: self
                .lower_params(owner, &decl.params, None)
                .into_iter()
                .enumerate()
                .map(|(index, param)| Param {
                    name: forwarded_param_name(index),
                    ..param
                })
                .collect(),
            return_type: self.rewrite_type_ref(owner, &decl.return_type, None),
            return_is_bang: decl.return_is_bang,
            body: BlockStmt {
                lbrace: pos.clone(),
                stmts: vec![body],
            },
        })))
    }

    fn rewrite_local_error(&mut self, package: &Package, expr: &ErrorLiteral) -> Expression {
        if matches!(expr.name.as_str(), "MissingKey" | "Closed") {
            return Expression::Error(ErrorLiteral {
                name: format!("error.{}", expr.name),
                err_pos: expr.err_pos.clone(),
            });
        }
        if self
            .errors
            .get(&package.id)
            .is_some_and(|errors| errors.contains_key(&expr.name))
        {
            return Expression::Error(ErrorLiteral {
                name: canonical_decl_name(&self.graph.entry, package, &expr.name),
                err_pos: expr.err_pos.clone(),
            });
        }
        self.diag.add(
            expr.err_pos.clone(),
            format!(
                "error {:?} is not declared in package {:?}",
                expr.name, package.name
            ),
        );
        Expression::Error(expr.clone())
    }

    fn rewrite_imported_error(
        &mut self,
        package: &Package,
        expr: &SelectorExpr,
    ) -> Option<Expression> {
        let Expression::Ident(qualifier) = &expr.inner else {
            return None;
        };
        if self.local_is_visible(&qualifier.name) {
            return None;
        }
        let target = self.import_target(package, &qualifier.name)?;
        let visibility = self
            .errors
            .get(&target.id)
            .and_then(|errors| errors.get(&expr.name));
        let target_id = target.id.clone();
        let target_name = target.name.clone();

        match visibility {
            Some(error) if !error.exported => self.diag.add(
                expr.name_pos.clone(),
                format!(
                    "package {:?} does not export error {:?}",
                    target_name, expr.name
                ),
            ),
            None => self.diag.add(
                expr.name_pos.clone(),
                format!(
                    "package {:?} does not declare error {:?}",
                    target_name, expr.name
                ),
            ),
            Some(_) => {}
        }

        Some(Expression::Error(ErrorLiteral {
            name: canonical_decl_name(
                &self.graph.entry,
                self.graph.packages.get(&target_id)?,
                &expr.name,
            ),
            err_pos: qualifier.name_pos.clone(),
        }))
    }

    fn rewrite_callee(
        &mut self,
        package: &Package,
        callee: &Expression,
        type_params: Option<&BTreeSet<String>>,
    ) -> Expression {
        if let Expression::TypeApplication(applied) = callee {
            return Expression::TypeApplication(Box::new(TypeApplicationExpr {
                inner: self.rewrite_callee(package, &applied.inner, type_params),
                lbracket_pos: applied.lbracket_pos.clone(),
                type_args: applied
                    .type_args
                    .iter()
                    .map(|arg| self.rewrite_type_ref(package, arg, type_params))
                    .collect(),
            }));
        }

        if let Expression::Ident(ident) = callee {
            if self.local_is_visible(&ident.name) {
                return Expression::Ident(ident.clone());
            }
            if ident.name == "main" && package.id == self.graph.entry {
                return Expression::Ident(ident.clone());
            }
            if self
                .functions
                .get(&package.id)
                .is_some_and(|functions| functions.contains_key(&ident.name))
            {
                return Expression::Ident(Box::new(IdentExpr {
                    name: canonical_decl_name(&self.graph.entry, package, &ident.name),
                    name_pos: ident.name_pos.clone(),
                }));
            }
            return Expression::Ident(ident.clone());
        }

        if let Expression::Selector(selector) = callee
            && let Expression::Ident(inner) = &selector.inner
            && !self.local_is_visible(&inner.name)
            && let Some(target) = self.import_target(package, &inner.name)
            && self.reject_direct_access(package, target, &selector.name, &selector.name_pos)
        {
            return callee.clone();
        }

        if let Expression::Selector(selector) = callee
            && let Expression::Ident(inner) = &selector.inner
            && !self.local_is_visible(&inner.name)
            && let Some(target) = self.import_target(package, &inner.name)
            && let Some(function) = self
                .functions
                .get(&target.id)
                .and_then(|functions| functions.get(&selector.name))
        {
            if !function.exported {
                self.diag.add(
                    selector.name_pos.clone(),
                    format!(
                        "package {:?} does not export function {:?}",
                        target.name, selector.name
                    ),
                );
                return Expression::Ident(Box::new(IdentExpr {
                    name: selector.name.clone(),
                    name_pos: selector.name_pos.clone(),
                }));
            }
            return Expression::Ident(Box::new(IdentExpr {
                name: canonical_decl_name(&self.graph.entry, target, &selector.name),
                name_pos: selector.name_pos.clone(),
            }));
        }

        // A bare imported selector can denote an error value, but an unknown
        // selector in callee position is still a function-call diagnostic.
        // Do not misreport an unknown function as a missing error declaration.
        if let Expression::Selector(selector) = callee
            && let Expression::Ident(inner) = &selector.inner
            && !self.local_is_visible(&inner.name)
            && let Some(target) = self.import_target(package, &inner.name)
        {
            if self
                .errors
                .get(&target.id)
                .is_some_and(|errors| errors.contains_key(&selector.name))
            {
                return self
                    .rewrite_imported_error(package, selector)
                    .unwrap_or_else(|| callee.clone());
            }
            return callee.clone();
        }

        self.rewrite_expr(package, callee, type_params)
    }

    fn rewrite_enum_case_selector(
        &mut self,
        package: &Package,
        expr: &SelectorExpr,
    ) -> Option<Expression> {
        let (parts, positions) = selector_path(&Expression::Selector(Box::new(expr.clone())))?;
        if parts.len() != 2 && parts.len() != 3 {
            return None;
        }
        if parts.len() == 3 && self.local_is_visible(&parts[0]) {
            return None;
        }

        let (target, enum_name, case_name) = if parts.len() == 2 {
            (package, parts[0].as_str(), parts[1].as_str())
        } else {
            let target = self.import_target(package, &parts[0])?;
            (target, parts[1].as_str(), parts[2].as_str())
        };

        if !self
            .enums
            .get(&target.id)
            .is_some_and(|enums| enums.contains_key(enum_name))
        {
            return None;
        }
        let target_id = target.id.clone();
        let target_name = target.name.clone();
        let canonical_enum_name = canonical_decl_name(&self.graph.entry, target, enum_name);
        if target_id != package.id && !self.type_exported(&target_id, enum_name) {
            self.diag.add(
                positions[positions.len() - 2].clone(),
                format!(
                    "package {:?} does not export enum {enum_name:?}",
                    target_name
                ),
            );
        }

        Some(Expression::Selector(Box::new(SelectorExpr {
            inner: Expression::Ident(Box::new(IdentExpr {
                name: canonical_enum_name,
                name_pos: positions[positions.len() - 2].clone(),
            })),
            dot_pos: expr.dot_pos.clone(),
            name: case_name.to_owned(),
            name_pos: positions[positions.len() - 1].clone(),
        })))
    }

    fn rewrite_enum_case_type_ref(&mut self, package: &Package, ref_: &TypeRef) -> Option<TypeRef> {
        let parts = ref_.name.split('.').collect::<Vec<_>>();
        if parts.len() != 2 && parts.len() != 3 {
            return None;
        }

        let (target, enum_name, case_name) = if parts.len() == 2 {
            (package, parts[0], parts[1])
        } else {
            let target = self.import_target(package, parts[0])?;
            (target, parts[1], parts[2])
        };
        if !self
            .enums
            .get(&target.id)
            .is_some_and(|enums| enums.contains_key(enum_name))
        {
            return None;
        }
        let target_id = target.id.clone();
        let target_name = target.name.clone();
        let canonical_enum_name = canonical_decl_name(&self.graph.entry, target, enum_name);
        if target_id != package.id && !self.type_exported(&target_id, enum_name) {
            self.diag.add(
                ref_.pos.clone(),
                format!(
                    "package {:?} does not export enum {enum_name:?}",
                    target_name
                ),
            );
        }

        Some(TypeRef::named(
            format!("{canonical_enum_name}.{case_name}"),
            ref_.pos.clone(),
        ))
    }

    fn type_kind(&self, package_id: &PackageId, name: &str) -> Option<&'static str> {
        if self
            .structs
            .get(package_id)
            .is_some_and(|decls| decls.contains_key(name))
        {
            return Some("type");
        }
        if self
            .interfaces
            .get(package_id)
            .is_some_and(|decls| decls.contains_key(name))
        {
            return Some("interface");
        }
        if self
            .enums
            .get(package_id)
            .is_some_and(|decls| decls.contains_key(name))
        {
            return Some("enum");
        }
        None
    }

    fn type_exported(&self, package_id: &PackageId, name: &str) -> bool {
        self.structs
            .get(package_id)
            .and_then(|decls| decls.get(name))
            .or_else(|| {
                self.interfaces
                    .get(package_id)
                    .and_then(|decls| decls.get(name))
            })
            .or_else(|| self.enums.get(package_id).and_then(|decls| decls.get(name)))
            .is_some_and(|decl| decl.exported)
    }

    fn import_target(&self, package: &Package, import_name: &str) -> Option<&'a Package> {
        let id = self.imports.get(&package.id)?.get(import_name)?;
        self.graph.packages.get(id)
    }

    fn declare_local(&mut self, name: &str) {
        if let Some(scope) = self.local_scopes.last_mut() {
            scope.insert(name.to_owned());
        }
    }

    fn local_is_visible(&self, name: &str) -> bool {
        self.local_scopes
            .iter()
            .rev()
            .any(|scope| scope.contains(name))
    }
}

fn function_id(package: &Package, decl: &FunctionDecl) -> FunctionId {
    (package.id.clone(), decl.name.clone())
}

/// The name for a message: a test block has only a generated one.
fn source_function_name(name: &str) -> &str {
    if name.starts_with("yar_test_block_") {
        "test"
    } else {
        name
    }
}

fn service_local(service: &str) -> String {
    format!("{SERVICE_LOCAL_PREFIX}{service}")
}

fn forwarded_param_name(index: usize) -> String {
    format!("arg{index}")
}

fn selector_path(expr: &Expression) -> Option<(Vec<String>, Vec<Position>)> {
    match expr {
        Expression::Ident(expr) => Some((vec![expr.name.clone()], vec![expr.name_pos.clone()])),
        Expression::Selector(expr) => {
            let (mut parts, mut positions) = selector_path(&expr.inner)?;
            parts.push(expr.name.clone());
            positions.push(expr.name_pos.clone());
            Some((parts, positions))
        }
        _ => None,
    }
}

fn type_param_set(params: &[TypeParam]) -> BTreeSet<String> {
    params.iter().map(|param| param.name.clone()).collect()
}

fn canonical_function_name(graph: &PackageGraph, package: &Package, name: &str) -> String {
    if package.id == graph.entry && name == "main" {
        return "main".to_owned();
    }
    canonical_decl_name(&graph.entry, package, name)
}

fn is_builtin_type(name: &str) -> bool {
    matches!(
        name,
        "void" | "noreturn" | "bool" | "i32" | "i64" | "str" | "error" | "task"
    )
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::{checker::check_program, package::load_package_graph, parser::parse};

    use super::*;

    #[test]
    fn lowers_local_and_imported_errors_to_canonical_names() {
        let entry_id = PackageId::default();
        let dependency_id = PackageId {
            source: SourceId::Path {
                manifest_path: "/tmp/dependency/yar.toml".to_owned(),
            },
            subpath: String::new(),
        };
        let (entry_program, entry_diagnostics) = parse(
            r#"package main

import "dependency"
error LocalFailure

fn local() error { return error.LocalFailure }
fn imported() error { return dependency.PublicFailure }
"#,
        );
        let (dependency_program, dependency_diagnostics) = parse(
            r#"package dependency

pub error PublicFailure
"#,
        );
        assert_eq!(entry_diagnostics, Vec::new());
        assert_eq!(dependency_diagnostics, Vec::new());

        let graph =
            graph_with_dependency(entry_id, dependency_id, entry_program, dependency_program);
        let (program, diagnostics) = lower_package_graph(&graph);

        assert_eq!(diagnostics, Vec::new());
        assert!(
            program
                .errors
                .iter()
                .any(|decl| decl.name == "main.LocalFailure")
        );
        assert!(
            program
                .errors
                .iter()
                .any(|decl| decl.name.ends_with(".dependency.PublicFailure"))
        );
        let returned_errors = program
            .functions
            .iter()
            .flat_map(|function| &function.body.stmts)
            .filter_map(|statement| match statement {
                Statement::Return(statement) => match statement.value.as_ref() {
                    Some(Expression::Error(error)) => Some(error.name.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(returned_errors.contains(&"main.LocalFailure"));
        assert!(
            returned_errors
                .iter()
                .any(|name| name.ends_with(".dependency.PublicFailure"))
        );
    }

    #[test]
    fn preserves_selectors_when_lexical_bindings_shadow_import_qualifiers() {
        let entry_id = PackageId::default();
        let dependency_id = PackageId {
            source: SourceId::Path {
                manifest_path: "/tmp/dependency/yar.toml".to_owned(),
            },
            subpath: String::new(),
        };
        let (entry_program, entry_diagnostics) = parse(
            r#"package main

import "dependency"

struct Holder { Failure i32 }

fn (holder Holder) Failure() i32 { return holder.Failure }

fn parameter(dependency Holder) i32 {
    return dependency.Failure
}

fn local() i32 {
    dependency := Holder{Failure: 2}
    return dependency.Failure()
}

fn nested() i32 {
    if true {
        dependency := Holder{Failure: 3}
        return dependency.Failure
    }
    return 0
}

fn closure() i32 {
    read := fn(dependency Holder) i32 { return dependency.Failure }
    return read(Holder{Failure: 4})
}

fn main() i32 { return 0 }
"#,
        );
        let (dependency_program, dependency_diagnostics) = parse(
            r#"package dependency

pub error Failure
"#,
        );
        assert_eq!(entry_diagnostics, Vec::new());
        assert_eq!(dependency_diagnostics, Vec::new());

        let graph =
            graph_with_dependency(entry_id, dependency_id, entry_program, dependency_program);
        let (program, lower_diagnostics) = lower_package_graph(&graph);
        let (_, check_diagnostics) = check_program(&program);

        assert_eq!(lower_diagnostics, Vec::new());
        assert_eq!(check_diagnostics, Vec::new());
    }

    #[test]
    fn diagnoses_duplicate_reserved_private_and_missing_errors() {
        let entry_id = PackageId::default();
        let dependency_id = PackageId {
            source: SourceId::Path {
                manifest_path: "/tmp/dependency/yar.toml".to_owned(),
            },
            subpath: String::new(),
        };
        let (entry_program, entry_diagnostics) = parse(
            r#"package main

import "dependency"
error Duplicate
error Duplicate
error MissingKey

fn hidden() error { return dependency.HiddenFailure }
fn missing() error { return dependency.UnknownFailure }
fn local_missing() error { return error.UnknownLocal }
"#,
        );
        let (dependency_program, dependency_diagnostics) = parse(
            r#"package dependency

error HiddenFailure
"#,
        );
        assert_eq!(entry_diagnostics, Vec::new());
        assert_eq!(dependency_diagnostics, Vec::new());

        let graph =
            graph_with_dependency(entry_id, dependency_id, entry_program, dependency_program);
        let (_, diagnostics) = lower_package_graph(&graph);
        let messages = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>();

        assert!(messages.contains(&"error \"Duplicate\" is already declared"));
        assert!(
            messages.contains(&"error \"MissingKey\" is compiler-owned and cannot be declared")
        );
        assert!(
            messages.contains(&"package \"dependency\" does not export error \"HiddenFailure\"")
        );
        assert!(
            messages.contains(&"package \"dependency\" does not declare error \"UnknownFailure\"")
        );
        assert!(messages.contains(&"error \"UnknownLocal\" is not declared in package \"main\""));
    }

    #[test]
    fn rejects_function_values_that_cannot_be_forwarded() {
        let entry_id = PackageId::default();
        let dependency_id = PackageId {
            source: SourceId::Path {
                manifest_path: "/tmp/dependency/yar.toml".to_owned(),
            },
            subpath: String::new(),
        };
        let (entry_program, entry_diagnostics) = parse(
            r#"package main

import "dependency"

fn pick[T](value T) T { return value }
fn stop() noreturn { panic("stop") }

fn main() i32 {
    hidden := dependency.hidden
    generic := pick
    halt := stop
    return 0
}
"#,
        );
        let (dependency_program, dependency_diagnostics) = parse(
            r#"package dependency

fn hidden() i32 { return 1 }
"#,
        );
        assert_eq!(entry_diagnostics, Vec::new());
        assert_eq!(dependency_diagnostics, Vec::new());

        let graph =
            graph_with_dependency(entry_id, dependency_id, entry_program, dependency_program);
        let (_, diagnostics) = lower_package_graph(&graph);
        let messages = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>();

        assert_eq!(
            messages,
            vec![
                "package \"dependency\" does not export function \"hidden\"",
                "generic function \"pick\" cannot be used as a value",
                "noreturn function \"stop\" cannot be used as a value",
            ]
        );
    }

    fn graph_with_dependency(
        entry_id: PackageId,
        dependency_id: PackageId,
        entry_program: Program,
        dependency_program: Program,
    ) -> PackageGraph {
        let import_decl = entry_program.imports[0].clone();
        let entry = Package {
            id: entry_id.clone(),
            name: "main".to_owned(),
            files: vec![entry_program.clone()],
            imports: vec![PackageImport {
                name: "dependency".to_owned(),
                path: "dependency".to_owned(),
                target: dependency_id.clone(),
                decl: import_decl,
            }],
            structs: entry_program.structs.clone(),
            interfaces: entry_program.interfaces.clone(),
            enums: entry_program.enums.clone(),
            errors: entry_program.errors.clone(),
            functions: entry_program.functions.clone(),
            ..Package::default()
        };
        let dependency = Package {
            id: dependency_id.clone(),
            name: "dependency".to_owned(),
            files: vec![dependency_program.clone()],
            structs: dependency_program.structs.clone(),
            interfaces: dependency_program.interfaces.clone(),
            enums: dependency_program.enums.clone(),
            errors: dependency_program.errors.clone(),
            functions: dependency_program.functions.clone(),
            ..Package::default()
        };
        PackageGraph {
            entry: entry_id,
            packages: BTreeMap::from([(entry.id.clone(), entry), (dependency_id, dependency)]),
        }
    }

    #[test]
    fn lowers_local_import_calls_to_canonical_names() {
        let root = repo_root();
        let (graph, diagnostics) =
            load_package_graph(root.join("testdata/imports_ok/main.yar"), false).unwrap();
        assert_eq!(diagnostics, Vec::new());

        let (program, diagnostics) = lower_package_graph(&graph);
        assert_eq!(diagnostics, Vec::new());

        assert!(
            program
                .functions
                .iter()
                .any(|function| function.name.ends_with(".lexer.classify"))
        );
        assert!(
            program
                .structs
                .iter()
                .any(|struct_| struct_.name.ends_with(".token.Kind"))
        );
        assert!(
            program
                .functions
                .iter()
                .any(|function| function.name == "main")
        );
    }

    /// Every library function that reaches the outside must say so, because the
    /// compiler trusts the signatures of the library.
    #[test]
    fn library_functions_declare_what_they_reach() {
        let imports = std::fs::read_dir(repo_root().join("stdlib/packages"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .map(|name| format!("import \"std/{name}\"\n"))
            .collect::<String>();
        let dir = std::env::temp_dir().join(format!("yar-library-reach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.yar"),
            format!("package main\n\n{imports}\nfn main() i32 {{ return 0 }}\n"),
        )
        .unwrap();
        let (graph, diagnostics) = load_package_graph(&dir, false).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(diagnostics, Vec::new());
        let (program, diagnostics) = lower_package_graph(&graph);
        assert_eq!(diagnostics, Vec::new());

        let last = |name: &str| name.rsplit('.').next().unwrap().to_owned();
        let mut reaching = program
            .functions
            .iter()
            .filter(|function| {
                function.host_intrinsic || last(&function.name).starts_with(SYSTEM_PREFIX)
            })
            .map(|function| function.name.clone())
            .collect::<BTreeSet<_>>();
        let names = program
            .functions
            .iter()
            .map(|function| {
                let body = format!("{:?}", function.body);
                let used = body.split("name: \"").skip(1);
                used.map(|rest| rest.split('"').next().unwrap().to_owned())
                    .collect::<BTreeSet<_>>()
            })
            .collect::<Vec<_>>();
        loop {
            let before = reaching.len();
            for (function, names) in program.functions.iter().zip(&names) {
                if function.receiver.is_none() && !names.is_disjoint(&reaching) {
                    reaching.insert(function.name.clone());
                }
            }
            if reaching.len() == before {
                break;
            }
        }

        let undeclared = program
            .functions
            .iter()
            .filter(|function| {
                function.exported
                    && function.receiver.is_none()
                    && !function.host_intrinsic
                    && !last(&function.name).starts_with(SYSTEM_PREFIX)
                    && reaching.contains(&function.name)
                    && !function
                        .params
                        .iter()
                        .any(|param| param.name.starts_with(SERVICE_LOCAL_PREFIX))
            })
            .map(|function| function.name.as_str())
            .collect::<Vec<_>>();
        // It reads the simulated time, which is inside the program.
        assert_eq!(undeclared, ["time.simulated_clock"]);

        let receivers = program
            .functions
            .iter()
            .zip(&names)
            .filter(|(_, names)| !names.is_disjoint(&reaching))
            .filter_map(|(function, _)| function.receiver.as_ref())
            .map(|receiver| receiver.type_ref.to_string())
            .filter(|name| !last(name).starts_with("System") && !name.starts_with("fs.Disk"))
            .collect::<BTreeSet<_>>();
        // Programs get these values only from a service, or from a function that
        // declares one.
        assert_eq!(
            receivers.iter().map(String::as_str).collect::<Vec<_>>(),
            [
                "fs.File",
                "fs.SharedFile",
                "net.Conn",
                "net.Listener",
                "sql.Database",
                "time.SimulatedClock",
            ]
        );
    }

    #[test]
    fn lowers_stdlib_import_graph_to_one_program() {
        let root = repo_root();
        let (graph, diagnostics) =
            load_package_graph(root.join("testdata/stdlib_io/main.yar"), false).unwrap();
        assert_eq!(diagnostics, Vec::new());

        let (program, diagnostics) = lower_package_graph(&graph);
        assert_eq!(diagnostics, Vec::new());

        assert!(
            program
                .functions
                .iter()
                .any(|function| function.name == "io.copy")
        );
        assert!(
            program
                .functions
                .iter()
                .any(|function| function.name == "fs.copy")
        );
        assert!(
            program
                .structs
                .iter()
                .any(|decl| decl.name == "fs.File" && decl.resource)
        );
    }

    #[test]
    fn lowers_every_testdata_entry_graph_without_diagnostics() {
        let root = repo_root();
        let mut entries = Vec::new();
        collect_main_files(&root.join("testdata"), &mut entries);
        entries.sort();

        let mut failures = Vec::new();
        for entry in entries {
            let (graph, load_diagnostics) =
                load_package_graph(&entry, false).unwrap_or_else(|err| {
                    panic!("load {}: {err}", entry.display());
                });
            if !load_diagnostics.is_empty() {
                failures.push(format!("{} load: {:?}", entry.display(), load_diagnostics));
                continue;
            }
            let (program, lower_diagnostics) = lower_package_graph(&graph);
            if !lower_diagnostics.is_empty() {
                failures.push(format!(
                    "{} lower: {:?}",
                    entry.display(),
                    lower_diagnostics
                ));
                continue;
            }
            if !program
                .functions
                .iter()
                .any(|function| function.name == "main")
            {
                failures.push(format!("{}: missing lowered main", entry.display()));
            }
        }

        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("crate is nested under crates/yar-compiler")
            .to_path_buf()
    }

    fn collect_main_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in
            std::fs::read_dir(dir).unwrap_or_else(|err| panic!("read {}: {err}", dir.display()))
        {
            let path = entry
                .unwrap_or_else(|err| panic!("read entry in {}: {err}", dir.display()))
                .path();
            if path.is_dir() {
                collect_main_files(&path, out);
                continue;
            }
            if path.file_name().is_some_and(|name| name == "main.yar") {
                out.push(path);
            }
        }
    }
}
