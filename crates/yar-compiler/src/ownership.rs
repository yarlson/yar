//! The ownership check: every value that owns memory has one owner.
//!
//! The walk follows control flow and keeps, for each local, whether it was
//! moved and, for a view, which place it reads. A change to that place marks
//! the view as stale, and only a later use of a stale view is an error.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

use crate::{
    ast::*,
    checker::{
        Info, SERVICE_LOCAL_PREFIX, Signature, TYPE_TASK, function_literal_key, parse_array_type,
        parse_chan_type, parse_function_type, parse_map_type, parse_pointer_type, parse_slice_type,
    },
    diag::List,
    token::{Kind, Position},
};

impl Info {
    /// Whether a value of the type owns or shares heap memory.
    pub(crate) fn owns_memory(&self, type_: &str) -> bool {
        self.owns(type_, true)
    }

    /// Whether a value of the type has exactly one owner.
    pub(crate) fn is_move_only(&self, type_: &str) -> bool {
        self.owns(type_, false)
    }

    fn owns(&self, type_: &str, shared: bool) -> bool {
        if let Some(inner) = type_.strip_prefix('!') {
            return self.owns(inner, shared);
        }
        if type_ == "str" || parse_chan_type(type_).is_some() {
            return shared;
        }
        if parse_slice_type(type_).is_some()
            || parse_pointer_type(type_).is_some()
            || parse_map_type(type_).is_some()
            || parse_function_type(type_).is_some()
            || type_ == TYPE_TASK
            || self.interfaces.contains_key(type_)
        {
            return true;
        }
        if let Some((_, element)) = parse_array_type(type_) {
            return self.owns(&element, shared);
        }
        if let Some(info) = self.structs.get(type_) {
            return info
                .fields
                .iter()
                .any(|field| self.owns(&field.type_, shared));
        }
        self.enums.get(type_).is_some_and(|info| {
            info.cases
                .iter()
                .any(|case| !case.payload_type.is_empty() && self.owns(&case.payload_type, shared))
        })
    }
}

pub(crate) type ExpressionTypes = HashMap<*const Expression, String>;

pub(crate) fn check_ownership(
    program: &Program,
    info: &Info,
    types: &ExpressionTypes,
    diag: &mut List,
) {
    let changes = changed_params(program, info, types);
    let mut reported = BTreeSet::new();
    for function in &program.functions {
        let Some(signature) = signature_of(info, function) else {
            continue;
        };
        let mut checker = Checker {
            info,
            types,
            changes: &changes,
            used: &RefCell::default(),
            diag,
            reported: &mut reported,
            locals: Locals::default(),
            next_id: 0,
            loops: Vec::new(),
            events: Vec::new(),
            exits: Vec::new(),
            replaced: None,
            taken: Vec::new(),
            stopped: false,
        };
        checker.declare_params(function, signature);
        checker.block(&function.body);
    }
}

fn signature_of<'a>(info: &'a Info, function: &FunctionDecl) -> Option<&'a Signature> {
    match &function.receiver {
        Some(receiver) => info
            .methods
            .get(&receiver.type_ref.to_string())?
            .get(&function.name),
        None => info.functions.get(&function.name),
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Step {
    Field(String),
    /// The value of the current case of an enum.
    Payload,
    /// A pointer, an element, or a map entry: memory behind an indirection.
    Inside,
    /// The place so far, or anything that it leads to. Always the last step.
    Any,
}

/// A view that can read more places than this in one local reads their common
/// part instead, so that loops reach a fixed point.
const MAX_PLACES: usize = 4;

type LocalId = usize;

/// Where a value lives, from the local that owns it.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Path {
    root: LocalId,
    steps: Vec<Step>,
}

impl Path {
    fn of(root: LocalId) -> Self {
        Self {
            root,
            steps: Vec::new(),
        }
    }

    fn join(&self, steps: &[Step]) -> Self {
        let mut joined = self.clone();
        for step in steps {
            if joined.steps.last() == Some(&Step::Any) {
                break;
            }
            joined.steps.push(step.clone());
        }
        joined
    }

    /// The known steps, and whether the path covers everything below them.
    fn known(&self) -> (&[Step], bool) {
        match self.steps.split_last() {
            Some((Step::Any, known)) => (known, true),
            _ => (&self.steps, false),
        }
    }

    fn overlaps(&self, other: &Path) -> bool {
        let ((left, _), (right, _)) = (self.known(), other.known());
        self.root == other.root && (left.starts_with(right) || right.starts_with(left))
    }

    /// Whether the path stays in the memory of its local.
    fn by_value(&self) -> bool {
        !self.steps.contains(&Step::Inside)
    }
}

fn overlap(left: &[Path], right: &[Path]) -> bool {
    left.iter()
        .any(|left| right.iter().any(|right| left.overlaps(right)))
}

/// Sorts the places and limits how many each local has.
fn places(mut paths: Vec<Path>) -> Vec<Path> {
    paths.sort();
    paths.dedup();
    let mut limited: Vec<Path> = Vec::new();
    for group in paths.chunk_by(|left, right| left.root == right.root) {
        if group.len() <= MAX_PLACES {
            limited.extend_from_slice(group);
            continue;
        }
        let mut common = group[0].known().0;
        for path in group {
            let same = common
                .iter()
                .zip(path.known().0)
                .take_while(|(left, right)| left == right)
                .count();
            common = &common[..same];
        }
        let mut path = Path {
            root: group[0].root,
            steps: common.to_vec(),
        };
        path.steps.push(Step::Any);
        limited.push(path);
    }
    limited
}

#[derive(Clone, Debug, PartialEq)]
enum Owner {
    /// The local owns its value.
    Local,
    /// The local holds the bits of a value that the caller owns, or an
    /// enclosing function for a capture. The id stands for that value.
    Caller(LocalId),
    /// The local holds the bits of the value at one of the places.
    View(Vec<Path>),
    /// A match payload, in the memory of the matched value. An arm may take it
    /// when it is `movable`.
    Payload { place: Vec<Path>, movable: bool },
    /// The local points to one of the places. A place can be the memory of a
    /// local that itself only borrows.
    Reference(Vec<Path>),
}

#[derive(Clone, Debug, PartialEq)]
struct Local {
    name: String,
    type_: String,
    owner: Owner,
    /// The moved parts, as field names from the local. An empty list is the
    /// whole value.
    moved: BTreeMap<Vec<String>, Position>,
    /// Why this view is no longer valid.
    stale: Option<String>,
}

#[derive(Clone, Debug)]
enum Change {
    Write(Path),
    Inside(Path),
    /// The place lost its value to another owner.
    Move(Path),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Locals {
    names: Rc<BTreeMap<String, LocalId>>,
    // Shared, because each branch and loop pass keeps a copy of the state.
    values: BTreeMap<LocalId, Rc<Local>>,
}

impl Locals {
    fn id(&self, name: &str) -> Option<LocalId> {
        self.names.get(name).copied()
    }

    fn get(&self, name: &str) -> Option<&Local> {
        self.values.get(&self.id(name)?).map(Rc::as_ref)
    }

    fn get_mut(&mut self, name: &str) -> Option<&mut Local> {
        let id = self.id(name)?;
        self.values.get_mut(&id).map(Rc::make_mut)
    }

    fn contains_key(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }

    /// Ends the locals that `outer` does not have. A view of one of them ends
    /// too.
    fn leave(self, outer: &Locals) -> Self {
        let mut values = BTreeMap::new();
        for id in outer.values.keys() {
            let Some(mut local) = self.values.get(id).cloned() else {
                continue;
            };
            let ends = match &local.owner {
                Owner::View(paths)
                | Owner::Payload { place: paths, .. }
                | Owner::Reference(paths) => paths
                    .iter()
                    .any(|path| !outer.values.contains_key(&path.root)),
                _ => false,
            };
            if !ends {
                values.insert(*id, local);
                continue;
            }
            let changed = Rc::make_mut(&mut local);
            if let Owner::View(paths)
            | Owner::Payload { place: paths, .. }
            | Owner::Reference(paths) = &mut changed.owner
            {
                paths.retain(|path| {
                    let lives = outer.values.contains_key(&path.root);
                    if !lives && let Some(ended) = self.values.get(&path.root) {
                        changed.stale.get_or_insert_with(|| {
                            format!("{:?}, which ended with its block", ended.name)
                        });
                    }
                    lives
                });
            }
            values.insert(*id, local);
        }
        Self {
            names: outer.names.clone(),
            values,
        }
    }
}

#[derive(Default)]
struct LoopExits {
    breaks: Vec<Locals>,
    continues: Vec<Locals>,
}

struct Checker<'a> {
    info: &'a Info,
    types: &'a ExpressionTypes,
    changes: &'a ChangedParams,
    /// The functions whose `changes` this check read.
    used: &'a RefCell<BTreeSet<String>>,
    diag: &'a mut List,
    reported: &'a mut BTreeSet<(String, usize, usize, String)>,
    locals: Locals,
    next_id: LocalId,
    loops: Vec<LoopExits>,
    events: Vec<Change>,
    /// Events of error handlers that leave the function or the loop.
    exits: Vec<Change>,
    /// The `replaced_part` of the current assignment.
    replaced: Option<*const Expression>,
    /// Where the `replaced_part` came from, until the assignment ends.
    taken: Vec<Path>,
    /// Control flow left the current block.
    stopped: bool,
}

impl Checker<'_> {
    fn declare_params(&mut self, function: &FunctionDecl, signature: &Signature) {
        let receiver = function.receiver.iter().map(|receiver| &receiver.name);
        let names = receiver.chain(function.params.iter().map(|param| &param.name));
        for (index, (name, type_)) in names.zip(&signature.params).enumerate() {
            let owner = if signature.takes(index) || !self.info.is_move_only(type_) {
                Owner::Local
            } else {
                self.caller(name, type_)
            };
            self.declare(name, type_, owner);
        }
    }

    /// Makes a stand-in for a value that the caller owns.
    fn caller(&mut self, name: &str, type_: &str) -> Owner {
        let id = self.next_id;
        self.add(name, type_, Owner::Local);
        Owner::Caller(id)
    }

    fn declare(&mut self, name: &str, type_: &str, owner: Owner) {
        Rc::make_mut(&mut self.locals.names).insert(name.to_string(), self.next_id);
        self.add(name, type_, owner);
    }

    fn add(&mut self, name: &str, type_: &str, owner: Owner) {
        self.locals.values.insert(
            self.next_id,
            Rc::new(Local {
                name: source_name(name).to_string(),
                type_: type_.to_string(),
                owner,
                moved: BTreeMap::new(),
                stale: None,
            }),
        );
        self.next_id += 1;
    }

    fn report(&mut self, pos: &Position, message: String) {
        let key = (pos.file.clone(), pos.line, pos.column, message.clone());
        if self.reported.insert(key) {
            self.diag.add(pos.clone(), message);
        }
    }

    fn type_of(&self, expression: &Expression) -> &str {
        self.types
            .get(&(expression as *const Expression))
            .map_or("", String::as_str)
    }

    fn block(&mut self, block: &BlockStmt) {
        let outer = self.locals.clone();
        for statement in &block.stmts {
            if self.stopped {
                break;
            }
            self.statement(statement);
        }
        self.leave_scope(outer);
    }

    fn leave_scope(&mut self, outer: Locals) {
        self.locals = std::mem::take(&mut self.locals).leave(&outer);
    }

    fn branch(&mut self, start: &Locals, body: impl FnOnce(&mut Self)) -> Option<Locals> {
        self.locals = start.clone();
        self.stopped = false;
        body(self);
        let stopped = std::mem::replace(&mut self.stopped, false);
        let end = std::mem::take(&mut self.locals);
        (!stopped).then_some(end)
    }

    fn join(&mut self, ends: impl IntoIterator<Item = Option<Locals>>) {
        let mut ends = ends.into_iter().flatten();
        let Some(mut joined) = ends.next() else {
            self.stopped = true;
            return;
        };
        for end in ends {
            merge(&mut joined, &end);
        }
        self.locals = joined;
        self.stopped = false;
    }

    fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Block(block) => self.block(block),
            Statement::Let(stmt) => {
                let type_ = self.type_of(&stmt.value).to_string();
                self.initialize(&stmt.name, &type_, &stmt.value);
            }
            Statement::Var(stmt) => {
                let type_ = stmt.type_ref.to_string();
                match &stmt.value {
                    // A provided value outlives its block, so the service borrows it.
                    Some(value)
                        if stmt.provides
                            && self.is_place(value)
                            && self.info.is_move_only(self.type_of(value))
                            && self.paths(value).is_some() =>
                    {
                        self.read(value);
                        let owner = Owner::View(places(self.paths(value).unwrap_or_default()));
                        self.declare(&stmt.name, &type_, owner);
                    }
                    Some(value) => self.initialize(&stmt.name, &type_, value),
                    None => self.declare(&stmt.name, &type_, Owner::Local),
                }
            }
            Statement::Assign(stmt) => self.assign(stmt),
            Statement::CompoundAssign(stmt) => {
                self.read(&stmt.target);
                let start = self.events.len();
                self.read(&stmt.value);
                let target = Owner::Reference(self.paths(&stmt.target).unwrap_or_default());
                if self.events[start..]
                    .iter()
                    .any(|event| event.affects(&target))
                {
                    self.report(
                        &stmt.value.pos(),
                        "this value changes the assignment target; store it in a local first"
                            .to_string(),
                    );
                }
                self.write(&stmt.target);
            }
            Statement::If(stmt) => {
                self.read(&stmt.cond);
                let start = self.locals.clone();
                let then_end = self.branch(&start, |checker| checker.block(&stmt.then_block));
                let else_end = self.branch(&start, |checker| {
                    if let Some(else_stmt) = &stmt.else_stmt {
                        checker.statement(else_stmt);
                    }
                });
                self.join([then_end, else_end]);
            }
            Statement::For(stmt) => self.for_loop(stmt),
            Statement::Break(_) => {
                let locals = self.locals.clone();
                if let Some(exits) = self.loops.last_mut() {
                    exits.breaks.push(locals);
                }
                self.stopped = true;
            }
            Statement::Continue(_) => {
                let locals = self.locals.clone();
                if let Some(exits) = self.loops.last_mut() {
                    exits.continues.push(locals);
                }
                self.stopped = true;
            }
            Statement::Return(stmt) => {
                if let Some(value) = &stmt.value {
                    self.take(value);
                }
                self.stopped = true;
            }
            Statement::Match(stmt) => self.match_statement(stmt),
            Statement::Expr(stmt) => {
                self.read(&stmt.expr);
            }
            Statement::Spawn(stmt) => self.spawn(stmt),
        }
    }

    fn spawn(&mut self, stmt: &SpawnStmt) {
        let Expression::Call(call) = &stmt.call else {
            return;
        };
        if !matches!(call.callee, Expression::Ident(_)) {
            self.take(&call.callee);
        }
        for arg in &call.args {
            self.take(arg);
        }
    }

    fn for_loop(&mut self, stmt: &ForStmt) {
        let outer = self.locals.clone();
        if let Some(init) = &stmt.init {
            self.statement(init);
        }
        let mut end = None;
        // Later passes see what the earlier ones moved or changed, until a pass
        // finds nothing new.
        let mut previous = None;
        loop {
            let mut start = self.locals.clone();
            if previous.as_ref() == Some(&start) {
                break;
            }
            previous = Some(start.clone());
            if let Some(cond) = &stmt.cond {
                self.read(cond);
                start = self.locals.clone();
            }
            self.loops.push(LoopExits::default());
            let body_end = self.branch(&start, |checker| checker.block(&stmt.body));
            let exits = self.loops.pop().unwrap_or_default();
            let next = body_end
                .into_iter()
                .chain(exits.continues.into_iter().map(|exit| exit.leave(&start)))
                .map(Some)
                .collect::<Vec<_>>();
            let mut leaves = exits
                .breaks
                .into_iter()
                .map(|exit| Some(exit.leave(&start)))
                .collect::<Vec<_>>();
            if stmt.cond.is_some() {
                leaves.push(Some(start.clone()));
            }
            leaves.push(end.take());
            self.join(leaves);
            if !std::mem::replace(&mut self.stopped, false) {
                end = Some(self.locals.clone());
            }
            self.join(next);
            if self.stopped {
                break;
            }
            if let Some(post) = &stmt.post {
                self.statement(post);
            }
            merge(&mut self.locals, &start);
        }
        if let (Some(cond), false) = (&stmt.cond, self.stopped) {
            self.read(cond);
            let last = self.locals.clone();
            match &mut end {
                Some(end) => merge(end, &last),
                None => end = Some(last),
            }
        }
        self.join([end]);
        if !self.stopped {
            self.leave_scope(outer);
        }
    }

    fn match_statement(&mut self, stmt: &MatchStmt) {
        self.read(&stmt.value);
        let matched = self.type_of(&stmt.value).to_string();
        let place = self
            .info
            .is_move_only(&matched)
            .then(|| self.slots(&stmt.value))
            .flatten()
            .map(|paths| {
                places(
                    paths
                        .iter()
                        .map(|path| path.join(&[Step::Payload]))
                        .collect(),
                )
            });
        let movable = place.is_some() && self.owned_place(&stmt.value);
        let copied = self.is_copied(&stmt.value);
        let start = self.locals.clone();
        let mut ends = Vec::new();
        for arm in &stmt.arms {
            let payload = self.info.enums.get(&matched).and_then(|info| {
                info.cases
                    .iter()
                    .find(|case| case.name == arm.case_name)
                    .map(|case| case.payload_type.clone())
            });
            ends.push(self.branch(&start, |checker| {
                let outer = checker.locals.clone();
                if let Some(type_) = payload
                    && !arm.bind_ignore
                    && !arm.bind_name.is_empty()
                {
                    let owner = match &place {
                        // Writes to a copied entry would not reach the map.
                        Some(place) if copied && checker.info.is_move_only(&type_) => {
                            Owner::View(places(
                                place
                                    .iter()
                                    .flat_map(|path| checker.resolve(path.clone(), true))
                                    .collect(),
                            ))
                        }
                        Some(place) if checker.info.is_move_only(&type_) => Owner::Payload {
                            place: place.clone(),
                            movable,
                        },
                        _ => Owner::Local,
                    };
                    checker.declare(&arm.bind_name, &type_, owner);
                }
                checker.block(&arm.body);
                checker.leave_scope(outer);
            }));
        }
        if let Some(else_body) = &stmt.else_body {
            ends.push(self.branch(&start, |checker| checker.block(else_body)));
        }
        self.join(ends);
    }

    /// Declares a local from its initializer. A place that keeps its value
    /// gives a view.
    fn initialize(&mut self, name: &str, type_: &str, value: &Expression) {
        if let Some(target) = self.reference(value) {
            self.read(value);
            self.declare(name, type_, Owner::Reference(target));
            return;
        }
        // A value that changes type becomes a new interface value.
        let views = self.info.is_move_only(type_)
            && self.type_of(value) == type_
            && self.is_place(value)
            && !matches!(ungrouped(value), Expression::Ident(ident) if self.is_owned(&ident.name))
            && !(self.paths(value).is_none() && self.owned_place(value));
        if !views {
            self.take(value);
            self.declare(name, type_, Owner::Local);
            return;
        }
        self.read(value);
        match self.paths(value) {
            Some(paths) => self.declare(name, type_, Owner::View(places(paths))),
            None => {
                self.report(
                    &value.pos(),
                    format!("{name:?} would view a value that ends with this statement; store the value in a local first"),
                );
                self.declare(name, type_, Owner::Local);
            }
        }
    }

    /// The places that `&place`, or a value that holds such a pointer, points to.
    fn reference(&self, value: &Expression) -> Option<Vec<Path>> {
        let value = ungrouped(value);
        if let Expression::Unary(expr) = value
            && expr.operator == Kind::Amp
        {
            return self
                .is_place(&expr.inner)
                .then(|| self.slots(&expr.inner))
                .flatten()
                .map(places);
        }
        let slots = self.is_place(value).then(|| self.slots(value)).flatten()?;
        let mut found = false;
        let mut targets = Vec::new();
        for slot in slots {
            match self.owner(slot.root) {
                Some(Owner::Reference(target)) if slot.steps.is_empty() => {
                    found = true;
                    targets.extend(target.iter().cloned());
                }
                _ => targets.extend(self.resolve(slot.join(&[Step::Inside]), false)),
            }
        }
        found.then(|| places(targets))
    }

    fn owner(&self, id: LocalId) -> Option<&Owner> {
        self.locals.values.get(&id).map(|local| &local.owner)
    }

    fn is_owned(&self, name: &str) -> bool {
        self.locals.get(name).is_some_and(|local| {
            matches!(
                local.owner,
                Owner::Local | Owner::Payload { movable: true, .. }
            )
        })
    }

    fn assign(&mut self, stmt: &AssignStmt) {
        let type_ = self.type_of(&stmt.target).to_string();
        let target = ungrouped(&stmt.target);
        if let Expression::Ident(ident) = target
            && self.info.is_move_only(&type_)
            && self
                .locals
                .get(&ident.name)
                .is_some_and(|local| local.owner != Owner::Local)
        {
            self.assign_view(ident, &stmt.value);
            return;
        }
        self.replaced = replaced_part(target, &stmt.value).map(std::ptr::from_ref);
        let start = self.events.len();
        self.take(&stmt.value);
        self.replaced = None;
        // The old value left a place that the target must still name.
        if !std::mem::take(&mut self.taken).is_empty() {
            let mut used = Vec::new();
            self.locators(target, &mut used);
            if self.events[start..]
                .iter()
                .any(|event| used.iter().any(|path| event.reaches(path)))
            {
                self.report(
                    &stmt.value.pos(),
                    "this value changes the assignment target; store it in a local first"
                        .to_string(),
                );
            }
        }
        self.read_target(target);
        self.write(target);
        if let Expression::Ident(ident) = target
            && let Some(local) = self.locals.get_mut(&ident.name)
        {
            local.stale = None;
        }
        if let Some((name, fields, _)) = self.fields_of(target)
            && let Some(local) = self.locals.get_mut(&name)
        {
            local.moved.retain(|part, _| !part.starts_with(&fields));
        }
    }

    /// The places that decide which memory an assignment target names.
    fn locators(&self, target: &Expression, used: &mut Vec<Path>) {
        match target {
            Expression::Ident(_) => {}
            Expression::Group(expr) => self.locators(&expr.inner, used),
            Expression::Unary(expr) => {
                used.extend(self.slots(&expr.inner).unwrap_or_default());
                self.locators(&expr.inner, used);
            }
            Expression::Selector(expr) => {
                if parse_pointer_type(self.type_of(&expr.inner)).is_some() {
                    used.extend(self.slots(&expr.inner).unwrap_or_default());
                }
                self.locators(&expr.inner, used);
            }
            Expression::Index(expr) => {
                used.extend(self.paths(&expr.index).unwrap_or_default());
                if parse_array_type(self.type_of(&expr.inner)).is_none() {
                    used.extend(self.slots(&expr.inner).unwrap_or_default());
                }
                self.locators(&expr.inner, used);
            }
            _ => {}
        }
    }

    /// A view can move on to another place, as in `node = node.next`.
    fn assign_view(&mut self, ident: &IdentExpr, value: &Expression) {
        self.read(value);
        if matches!(
            self.locals.get(&ident.name).map(|local| &local.owner),
            Some(Owner::Payload { .. })
        ) {
            self.report(
                &ident.name_pos,
                format!(
                    "{:?} is a part of the matched value; use a new local",
                    ident.name
                ),
            );
            return;
        }
        let reference = self.reference(value).map(Owner::Reference);
        let view = self.is_place(value).then(|| self.paths(value)).flatten();
        let owner = reference.or(view.map(|paths| Owner::View(places(paths))));
        let is_nil = matches!(ungrouped(value), Expression::Nil(_));
        if owner.is_none() && !is_nil {
            let message = match self.locals.get(&ident.name).map(|local| &local.owner) {
                Some(Owner::Caller(_)) => format!(
                    "{:?} is borrowed and cannot own a new value; declare the parameter with move or use a new local",
                    ident.name
                ),
                _ => format!(
                    "{:?} is a view and cannot own a new value; use a new local",
                    ident.name
                ),
            };
            self.report(&ident.name_pos, message);
            return;
        }
        let Some(id) = self.locals.id(&ident.name) else {
            return;
        };
        for local in self.locals.values.values_mut() {
            // The new value can be another case of the enum.
            if let Owner::Payload { place: paths, .. } | Owner::Reference(paths) = &local.owner
                && paths.iter().any(|path| {
                    path.root == id && path.by_value() && path.steps.contains(&Step::Payload)
                })
            {
                Rc::make_mut(local).stale.get_or_insert_with(|| {
                    format!(
                        "{:?}, which changed on line {}",
                        source_name(&ident.name),
                        ident.name_pos.line
                    )
                });
            }
        }
        if let Some(local) = self.locals.values.get_mut(&id) {
            let local = Rc::make_mut(local);
            if let Some(owner) = owner {
                local.owner = owner;
            }
            local.stale = None;
        }
    }

    /// Reads what an assignment target needs, but not the replaced value.
    fn read_target(&mut self, target: &Expression) {
        match target {
            Expression::Ident(_) => {}
            Expression::Group(expr) => self.read_target(&expr.inner),
            Expression::Selector(expr) => match self.fields_of(target) {
                // Another moved part does not matter, but the whole does.
                Some((name, fields, pos)) => {
                    let whole_moved = self.locals.get(&name).is_some_and(|local| {
                        (0..fields.len()).any(|end| local.moved.contains_key(&fields[..end]))
                    });
                    if whole_moved {
                        self.use_local(&name, &fields, &pos);
                    }
                }
                None => self.read(&expr.inner),
            },
            Expression::Unary(expr) => self.read(&expr.inner),
            Expression::Index(expr) => {
                self.read_base(&expr.inner);
                self.indices(&expr.inner, &[&expr.index]);
            }
            other => self.read(other),
        }
    }

    fn write(&mut self, target: &Expression) {
        let Some(slots) = self.slots(target) else {
            return;
        };
        let through = self.local_path(target).map(|path| path.root);
        if matches!(ungrouped(target), Expression::Ident(_)) {
            for path in slots {
                self.apply(Change::Write(path), through, &target.pos());
            }
            return;
        }
        self.change(slots.into_iter().map(Change::Write), through, &target.pos());
    }

    /// Changes places through the local `through`, which stays valid.
    fn change(
        &mut self,
        changes: impl IntoIterator<Item = Change>,
        through: Option<LocalId>,
        pos: &Position,
    ) {
        for change in changes {
            // A local that borrows holds only the bits of the owner's value.
            if let Change::Write(path) = &change
                && path.by_value()
                && let Some(local) = self.locals.values.get(&path.root)
                && local.owner != Owner::Local
            {
                let message = format!(
                    "cannot change a part of {:?}, which is borrowed; use a pointer to the owner or declare the parameter with move",
                    local.name
                );
                self.report(pos, message);
                continue;
            }
            for path in self.resolve(change.path().clone(), true) {
                self.apply(change.at(path), through, pos);
            }
        }
    }

    fn apply(&mut self, change: Change, through: Option<LocalId>, pos: &Position) {
        let source = self
            .locals
            .values
            .get(&change.path().root)
            .map(|local| local.name.clone())
            .unwrap_or_default();
        for (id, local) in &mut self.locals.values {
            if Some(*id) != through && change.affects(&local.owner) {
                Rc::make_mut(local).stale.get_or_insert_with(|| {
                    format!("{source:?}, which changed on line {}", pos.line)
                });
            }
        }
        self.events.push(change);
    }

    /// Uses the operands that select a part of `base`, which was read before.
    fn indices(&mut self, base: &Expression, operands: &[&Expression]) {
        let paths = self.paths(base).unwrap_or_default();
        // Code computes the address of an array element, but copies the header
        // of a slice, a map, or a string.
        let owner = if parse_array_type(self.type_of(base)).is_some() {
            Owner::Reference(paths)
        } else {
            Owner::View(paths)
        };
        let start = self.events.len();
        for operand in operands {
            self.read(operand);
        }
        if self.events[start..]
            .iter()
            .any(|event| event.affects(&owner))
        {
            self.report(
                &operands[0].pos(),
                format!(
                    "this operand changes {}; store it in a local first",
                    describe(base)
                ),
            );
        }
    }

    /// Reports a use of the value that the current assignment took.
    fn check_taken(&mut self, paths: &[Path], pos: &Position) {
        if overlap(&self.taken, paths) {
            self.report(
                pos,
                "this value uses the assignment target, which moved earlier in the statement; store it in a local first"
                    .to_string(),
            );
        }
    }

    fn read(&mut self, expression: &Expression) {
        if !self.taken.is_empty() && self.is_place(expression) {
            let paths = self.paths(expression).unwrap_or_default();
            self.check_taken(&paths, &expression.pos());
        }
        self.read_parts(expression);
    }

    /// Reads what leads to a part of the expression.
    fn read_base(&mut self, expression: &Expression) {
        if self.is_place(expression) {
            self.read_parts(expression);
        } else {
            self.read(expression);
        }
    }

    /// Uses a value without taking it.
    fn read_parts(&mut self, expression: &Expression) {
        match expression {
            Expression::Ident(expr) => self.use_local(&expr.name, &[], &expr.name_pos),
            Expression::Group(expr) => self.read_base(&expr.inner),
            Expression::Selector(expr) => {
                if let Some((name, fields, pos)) = self.fields_of(expression) {
                    self.use_local(&name, &fields, &pos);
                } else if !self.is_enum_case(expr) {
                    self.read_base(&expr.inner);
                }
            }
            Expression::Index(expr) => {
                self.read_base(&expr.inner);
                self.indices(&expr.inner, &[&expr.index]);
            }
            Expression::Slice(expr) => {
                self.read_base(&expr.inner);
                let bounds = [&expr.start, &expr.end].into_iter().flatten();
                self.indices(&expr.inner, &bounds.collect::<Vec<_>>());
            }
            Expression::Unary(expr) => self.read_base(&expr.inner),
            Expression::Binary(expr) => {
                self.read(&expr.left);
                let start = self.locals.clone();
                self.read(&expr.right);
                if matches!(expr.operator, Kind::AmpAmp | Kind::PipePipe) {
                    merge(&mut self.locals, &start);
                }
            }
            Expression::Propagate(expr) => self.read_base(&expr.inner),
            Expression::Handle(expr) => {
                self.read_base(&expr.inner);
                self.handler(expr);
            }
            Expression::FunctionLiteral(expr) => self.function_literal(expr, false),
            Expression::Call(expr) => self.call(expr),
            Expression::StructLiteral(expr) => {
                for field in &expr.fields {
                    self.take(&field.value);
                }
            }
            Expression::ArrayLiteral(expr) => {
                for element in &expr.elements {
                    self.take(element);
                }
            }
            Expression::SliceLiteral(expr) => {
                for element in &expr.elements {
                    self.take(element);
                }
            }
            Expression::MapLiteral(expr) => {
                for pair in &expr.pairs {
                    self.take(&pair.key);
                    self.take(&pair.value);
                }
            }
            Expression::Spawn(expr) => self.spawn(expr),
            Expression::Taskgroup(expr) => {
                let loops = std::mem::take(&mut self.loops);
                self.block(&expr.body);
                self.loops = loops;
            }
            Expression::TypeApplication(expr) => self.read(&expr.inner),
            Expression::Int(_)
            | Expression::Char(_)
            | Expression::String(_)
            | Expression::Bool(_)
            | Expression::Nil(_)
            | Expression::Error(_)
            | Expression::Missing(_) => {}
        }
    }

    fn handler(&mut self, expr: &HandleExpr) {
        let start = self.locals.clone();
        let events = self.events.len();
        let handled = self.branch(&start, |checker| {
            let outer = checker.locals.clone();
            if !expr.err_name.is_empty() {
                checker.declare(&expr.err_name, "error", Owner::Local);
            }
            checker.block(&expr.handler);
            checker.leave_scope(outer);
        });
        if handled.is_none() {
            self.exits.extend(self.events.drain(events..));
        }
        self.join([Some(start), handled]);
    }

    /// Uses a value whose new owner is the consumer of the expression.
    fn take(&mut self, expression: &Expression) {
        let type_ = self.type_of(expression).to_string();
        if !self.info.is_move_only(&type_) {
            self.read(expression);
            return;
        }
        match expression {
            Expression::Group(expr) => self.take(&expr.inner),
            Expression::Unary(expr) if expr.operator == Kind::Amp => {
                self.box_value(&expr.inner);
            }
            Expression::FunctionLiteral(expr) => self.function_literal(expr, true),
            Expression::Handle(expr) if self.is_place(&expr.inner) => {
                // The handler runs when there was nothing to take.
                self.read_base(&expr.inner);
                self.handler(expr);
                self.take(&expr.inner);
            }
            Expression::Handle(expr) => {
                self.take(&expr.inner);
                self.handler(expr);
            }
            Expression::Propagate(expr) => self.take(&expr.inner),
            place if self.is_place(place) => self.take_place(place, &type_),
            other => self.read(other),
        }
    }

    /// `&x` that something owns moves `x` into a box, whatever its type.
    fn box_value(&mut self, inner: &Expression) {
        match ungrouped(inner) {
            Expression::Ident(ident) => {
                let type_ = self.type_of(inner).to_string();
                if self.info.is_move_only(&type_) {
                    self.take_place(inner, &type_);
                } else {
                    self.use_local(&ident.name, &[], &ident.name_pos);
                    self.move_local(&ident.name, Vec::new(), &ident.name_pos);
                }
            }
            place if self.is_place(place) => {
                self.read(place);
                self.report(
                    &place.pos(),
                    "cannot keep a pointer into another value; copy the value into a local first"
                        .to_string(),
                );
            }
            other => self.take(other),
        }
    }

    fn take_place(&mut self, place: &Expression, type_: &str) {
        self.read(place);
        if self.paths(place).is_none() && self.owned_place(place) {
            return;
        }
        if self.replaced == Some(std::ptr::from_ref(place)) && !self.is_borrowed_value(place) {
            self.write(place);
            self.taken = self.paths(place).unwrap_or_default();
            return;
        }
        if self.owned_place(place) {
            if let Some((name, fields, pos)) = self.fields_of(place) {
                self.move_local(&name, fields, &pos);
            } else if let Some(name) = root_name(place) {
                self.move_local(&name, Vec::new(), &place.pos());
            }
            return;
        }
        let what = describe(place);
        let message = match ungrouped(place) {
            Expression::Ident(ident) => match self.locals.get(&ident.name).map(|l| &l.owner) {
                Some(Owner::Caller(_)) => format!(
                    "{what} is borrowed; pass clone({}) or declare the parameter with move",
                    ident.name
                ),
                _ => format!("{what} is a view; use clone({})", ident.name),
            },
            Expression::Slice(_) => format!("{what} is a view of {type_}; use clone"),
            _ => format!("cannot move {type_} out of {what}; use clone"),
        };
        self.report(&place.pos(), message);
    }

    fn move_local(&mut self, name: &str, fields: Vec<String>, pos: &Position) {
        let Some(id) = self.locals.id(name) else {
            return;
        };
        let Some(local) = self.locals.values.get_mut(&id) else {
            return;
        };
        Rc::make_mut(local)
            .moved
            .insert(fields.clone(), pos.clone());
        let path = Path {
            root: id,
            steps: fields.into_iter().map(Step::Field).collect(),
        };
        let moved = self.resolve(path, true);
        for path in &moved {
            if path.root != id
                && let Some(root) = self.locals.values.get_mut(&path.root)
            {
                // A moved payload leaves nothing of the matched value to use.
                let part = path
                    .steps
                    .iter()
                    .map_while(|step| match step {
                        Step::Field(field) => Some(field.clone()),
                        Step::Payload | Step::Inside | Step::Any => None,
                    })
                    .collect();
                Rc::make_mut(root).moved.insert(part, pos.clone());
            }
        }
        for path in moved {
            self.apply(Change::Move(path), None, pos);
        }
    }

    fn use_local(&mut self, name: &str, fields: &[String], pos: &Position) {
        if let Some(id) = self.locals.id(name) {
            self.use_part(id, fields, pos);
        }
    }

    fn use_part(&mut self, id: LocalId, fields: &[String], pos: &Position) {
        let Some(local) = self.locals.values.get_mut(&id) else {
            return;
        };
        let moved = local
            .moved
            .iter()
            .find(|(part, _)| part.starts_with(fields) || fields.starts_with(part));
        if let Some((part, moved)) = moved {
            let place = std::iter::once(local.name.as_str())
                .chain(part.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(".");
            let message = format!(
                "{place:?} was moved on line {}; use clone to keep it",
                moved.line
            );
            // One report per move is enough.
            Rc::make_mut(local).moved.clear();
            self.report(pos, message);
            return;
        }
        if let Some(reason) = local.stale.clone() {
            Rc::make_mut(local).stale = None;
            let message = format!(
                "{:?} views {reason}; use clone to keep the old value",
                local.name
            );
            self.report(pos, message);
            return;
        }
        // A pointer to a local that borrows, or a payload in one, is only as good
        // as that local.
        if let Owner::Reference(target) | Owner::Payload { place: target, .. } = &local.owner {
            for path in target.clone() {
                if path.by_value() && self.owner(path.root) != Some(&Owner::Local) {
                    self.use_part(path.root, &[], pos);
                }
            }
        }
    }

    fn function_literal(&mut self, literal: &FunctionLiteralExpr, owned: bool) {
        let Some(info) = self
            .info
            .function_literals
            .get(&function_literal_key(literal))
            .cloned()
        else {
            return;
        };
        if !self.taken.is_empty() {
            self.check_taken(&self.captured(literal), &literal.fn_pos);
        }
        for capture in &info.captures {
            self.use_local(&capture.name, &[], &literal.fn_pos);
            if !owned
                || !self.info.is_move_only(&capture.type_)
                || self.info.copies_capture(capture)
            {
                continue;
            }
            if self.is_owned(&capture.name) {
                self.move_local(&capture.name, Vec::new(), &literal.fn_pos);
            } else {
                self.report(
                    &literal.fn_pos,
                    format!(
                        "this function value outlives {:?}, which is borrowed; capture a clone",
                        source_name(&capture.name)
                    ),
                );
            }
        }
        let mut inner = Checker {
            info: self.info,
            types: self.types,
            changes: self.changes,
            diag: self.diag,
            reported: self.reported,
            used: self.used,
            // The body can see that two captures share memory.
            locals: Locals {
                names: Rc::default(),
                values: self.locals.values.clone(),
            },
            next_id: self.next_id,
            loops: Vec::new(),
            events: Vec::new(),
            exits: Vec::new(),
            replaced: None,
            taken: Vec::new(),
            stopped: false,
        };
        for capture in &info.captures {
            let owner = if !inner.info.is_move_only(&capture.type_) {
                Owner::Local
            } else if owned {
                inner.caller(&capture.name, &capture.type_)
            } else {
                match self.locals.get(&capture.name).map(|local| &local.owner) {
                    Some(Owner::Reference(target)) => Owner::Reference(target.clone()),
                    _ => Owner::View(places(
                        self.locals
                            .id(&capture.name)
                            .map(|id| inner.resolve(Path::of(id), true))
                            .unwrap_or_default(),
                    )),
                }
            };
            inner.declare(&capture.name, &capture.type_, owner);
        }
        for (param, type_) in literal.params.iter().zip(&info.signature.params) {
            let owner = if inner.info.is_move_only(type_) {
                inner.caller(&param.name, type_)
            } else {
                Owner::Local
            };
            inner.declare(&param.name, type_, owner);
        }
        // The function can run more than once, so a later call sees what an
        // earlier one changed.
        let created = inner.locals.clone();
        let mut start = created.clone();
        let mut events = Vec::new();
        loop {
            inner.locals = start.clone();
            inner.stopped = false;
            inner.block(&literal.body);
            events.append(&mut inner.events);
            events.append(&mut inner.exits);
            inner.locals = created.clone();
            for event in &events {
                inner.apply(event.clone(), None, &literal.fn_pos);
            }
            inner.events.clear();
            if inner.locals == start {
                break;
            }
            start = std::mem::take(&mut inner.locals);
        }
        for event in events {
            if self.locals.values.contains_key(&event.path().root) {
                self.apply(event, None, &literal.fn_pos);
            }
        }
    }

    /// What a function literal reads through its captures.
    fn captured(&self, literal: &FunctionLiteralExpr) -> Vec<Path> {
        let captures = self
            .info
            .function_literals
            .get(&function_literal_key(literal))
            .map(|info| info.captures.as_slice())
            .unwrap_or_default();
        captures
            .iter()
            .filter(|capture| self.info.owns_memory(&capture.type_))
            .filter_map(|capture| self.locals.id(&capture.name))
            .flat_map(|id| self.resolve(Path::of(id), true))
            .collect()
    }

    fn call(&mut self, call: &CallExpr) {
        if let Expression::Ident(ident) = &call.callee
            && !self.locals.contains_key(&ident.name)
        {
            match ident.name.as_str() {
                "append" => return self.append(call),
                "chan_send" => {
                    if let [channel, value] = call.args.as_slice() {
                        self.read(channel);
                        let channel_place = Owner::View(self.paths(channel).unwrap_or_default());
                        let start = self.events.len();
                        self.take(value);
                        self.check_later(&channel_place, start, &channel.pos());
                    }
                    return;
                }
                "delete" => {
                    if let [map, key] = call.args.as_slice() {
                        self.read(map);
                        self.indices(map, &[key]);
                        let paths = self.paths(map).unwrap_or_default();
                        let through = self.local_path(map).map(|path| path.root);
                        self.change(
                            paths.into_iter().map(Change::Inside),
                            through,
                            &ident.name_pos,
                        );
                    }
                    return;
                }
                _ => {}
            }
        }
        if let Expression::TypeApplication(_) = &call.callee {
            for arg in &call.args {
                self.read(arg);
            }
            return;
        }
        if let Expression::Selector(selector) = &call.callee
            && self.is_enum_case(selector)
        {
            for arg in &call.args {
                self.take(arg);
            }
            return;
        }
        let callee = self.callee(call);
        let mut args = Vec::new();
        let mut called = None;
        match &call.callee {
            Expression::Selector(selector) if callee.method => args.push(&selector.inner),
            Expression::Ident(ident) if !self.locals.contains_key(&ident.name) => {}
            value => {
                called = Some(self.argument(None, value));
            }
        }
        let offset = args.len();
        args.extend(&call.args);
        self.arguments(called, &args, offset, &callee, &call.callee.pos());
    }

    /// Reads a value that a call borrows.
    fn argument(&mut self, index: Option<usize>, value: &Expression) -> Argument {
        let start = self.events.len();
        self.read(value);
        let literal = match ungrouped(value) {
            Expression::FunctionLiteral(literal) => Some(literal),
            _ => None,
        };
        let paths = match literal {
            Some(literal) => self.captured(literal),
            None if index.is_none() || self.info.is_move_only(self.type_of(value)) => {
                self.paths(referent(value)).unwrap_or_default()
            }
            None => Vec::new(),
        };
        Argument {
            index,
            paths,
            changes: literal
                .map(|_| self.events[start..].to_vec())
                .unwrap_or_default(),
            pos: value.pos(),
            seen: self.events.len(),
        }
    }

    fn check_later(&mut self, value: &Owner, start: usize, pos: &Position) {
        if self.events[start..]
            .iter()
            .any(|event| event.affects(value))
        {
            self.report(
                pos,
                "a later argument changes this value; store that argument in a local first"
                    .to_string(),
            );
        }
    }

    /// `append` takes its slice and returns it with the new element.
    fn append(&mut self, call: &CallExpr) {
        let [slice, element] = call.args.as_slice() else {
            return;
        };
        // The element is evaluated before the slice moves.
        self.take(element);
        self.take(slice);
    }

    fn arguments(
        &mut self,
        called: Option<Argument>,
        args: &[&Expression],
        receiver: usize,
        callee: &Callee,
        pos: &Position,
    ) {
        let mut borrowed = Vec::from_iter(called);
        for (index, arg) in args.iter().enumerate() {
            if callee.takes(index) {
                self.take(arg);
            } else {
                borrowed.push(self.argument(Some(index), arg));
            }
        }
        for argument in &borrowed {
            self.check_later(
                &Owner::View(argument.paths.clone()),
                argument.seen,
                &argument.pos,
            );
            if !self.taken.is_empty() {
                self.check_taken(&argument.paths, &argument.pos);
            }
        }
        for (position, argument) in borrowed.iter().enumerate() {
            let changed = argument
                .changes
                .iter()
                .map(|change| change.path().clone())
                .collect::<Vec<_>>();
            let overlaps = borrowed
                .iter()
                .enumerate()
                .any(|(other, value)| other != position && overlap(&changed, &value.paths));
            if overlaps {
                self.report(
                    &argument.pos,
                    "this function value changes another argument of the call; use clone"
                        .to_string(),
                );
            }
        }
        for argument in &borrowed {
            let Some(index) = argument.index.filter(|index| callee.changes(*index)) else {
                continue;
            };
            for other in &borrowed {
                if other.index == argument.index || !overlap(&argument.paths, &other.paths) {
                    continue;
                }
                match other.index {
                    Some(other_index) => {
                        let blamed = if index < receiver { other_index } else { index };
                        self.report(
                            &args[blamed].pos(),
                            format!(
                                "{} overlaps another argument, and the call can change it; use clone",
                                describe(args[blamed])
                            ),
                        );
                    }
                    None => self.report(
                        &argument.pos,
                        format!(
                            "{} overlaps the called function value, and the call can change it; use clone",
                            describe(args[index])
                        ),
                    ),
                }
            }
            let through = self.local_path(referent(args[index])).map(|path| path.root);
            match self.reference(args[index]) {
                Some(target) => {
                    self.change(target.into_iter().map(Change::Write), through, pos);
                }
                None => self.change(
                    argument.paths.iter().cloned().map(Change::Inside),
                    through,
                    pos,
                ),
            }
        }
    }

    fn callee(&self, call: &CallExpr) -> Callee {
        match &call.callee {
            Expression::Ident(ident) if !self.locals.contains_key(&ident.name) => {
                let Some(signature) = self.info.functions.get(&ident.name) else {
                    // Every other builtin only reads its arguments.
                    return Callee::default();
                };
                Callee {
                    takes: signature.moved.clone(),
                    changes: self.changes_of(&signature.full_name).cloned(),
                    known: true,
                    method: false,
                }
            }
            Expression::Selector(selector) => {
                let receiver = self.type_of(&selector.inner);
                if let Some(interface) = self.info.interfaces.get(receiver) {
                    let moved = interface
                        .methods
                        .iter()
                        .find(|method| method.name == selector.name)
                        .map(|method| method.moved.clone())
                        .unwrap_or_default();
                    return Callee {
                        takes: std::iter::once(false).chain(moved).collect(),
                        changes: Some(self.interface_changes(&selector.name)),
                        known: true,
                        method: true,
                    };
                }
                match self
                    .info
                    .methods
                    .get(receiver)
                    .and_then(|methods| methods.get(&selector.name))
                {
                    Some(signature) => Callee {
                        takes: signature.moved.clone(),
                        changes: self.changes_of(&signature.full_name).cloned(),
                        known: true,
                        method: true,
                    },
                    None => Callee::unknown(),
                }
            }
            _ => Callee::unknown(),
        }
    }

    fn changes_of(&self, function: &str) -> Option<&Vec<bool>> {
        self.used.borrow_mut().insert(function.to_string());
        self.changes.get(function)
    }

    /// What any method with the name can change, since an interface value can
    /// hold any type that has it.
    fn interface_changes(&self, method: &str) -> Vec<bool> {
        let mut changes = Vec::new();
        for signature in self
            .info
            .methods
            .values()
            .filter_map(|methods| methods.get(method))
        {
            let params = self.changes_of(&signature.full_name);
            changes.resize(changes.len().max(signature.params.len()), false);
            for (index, change) in changes.iter_mut().enumerate().take(signature.params.len()) {
                *change |= params.is_none_or(|params| params[index]);
            }
        }
        changes
    }

    fn is_enum_case(&self, selector: &SelectorExpr) -> bool {
        matches!(&selector.inner, Expression::Ident(ident)
            if !self.locals.contains_key(&ident.name) && self.info.enums.contains_key(&ident.name))
    }

    /// The places whose value an expression reads, from the locals that own
    /// them. `None` for a value that a call or a literal made.
    fn paths(&self, expression: &Expression) -> Option<Vec<Path>> {
        Some(self.resolve(self.local_path(expression)?, true))
    }

    /// The memory that an expression names. It can be that of a local that only
    /// borrows its value.
    fn slots(&self, expression: &Expression) -> Option<Vec<Path>> {
        Some(self.resolve(self.local_path(expression)?, false))
    }

    /// Follows views and references to the places that they stand for. Without
    /// `values`, a path that stays in the memory of a local ends there.
    fn resolve(&self, path: Path, values: bool) -> Vec<Path> {
        let mut resolved = Vec::new();
        let mut pending = vec![path];
        while let Some(path) = pending.pop() {
            let through = values || !path.by_value();
            match self.owner(path.root) {
                Some(Owner::Payload { place, .. }) => {
                    pending.extend(place.iter().map(|base| base.join(&path.steps)));
                }
                Some(Owner::Caller(origin)) if through => {
                    pending.push(Path::of(*origin).join(&path.steps));
                }
                Some(Owner::View(bases)) if through => {
                    pending.extend(bases.iter().map(|base| base.join(&path.steps)));
                }
                Some(Owner::Reference(bases)) if through => {
                    // The first step goes through the pointer itself.
                    let rest = match path.steps.as_slice() {
                        [Step::Any] => &path.steps,
                        steps => steps.get(1..).unwrap_or_default(),
                    };
                    pending.extend(bases.iter().map(|base| base.join(rest)));
                }
                _ => resolved.push(path),
            }
        }
        resolved.sort();
        resolved.dedup();
        resolved
    }

    fn local_path(&self, expression: &Expression) -> Option<Path> {
        let step = |inner: &Expression, step: Step| {
            let mut path = self.local_path(inner)?;
            path.steps.push(step);
            Some(path)
        };
        match expression {
            Expression::Ident(ident) => self.locals.id(&ident.name).map(Path::of),
            Expression::Group(expr) => self.local_path(&expr.inner),
            Expression::Propagate(expr) => self.local_path(&expr.inner),
            Expression::Handle(expr) => self.local_path(&expr.inner),
            Expression::Selector(expr) => {
                let mut path = self.local_path(&expr.inner)?;
                if parse_pointer_type(self.type_of(&expr.inner)).is_some() {
                    path.steps.push(Step::Inside);
                }
                path.steps.push(Step::Field(expr.name.clone()));
                Some(path)
            }
            Expression::Unary(expr) if expr.operator == Kind::Star => {
                step(&expr.inner, Step::Inside)
            }
            Expression::Index(expr) if parse_array_type(self.type_of(&expr.inner)).is_some() => {
                step(&expr.inner, Step::Field("[]".to_string()))
            }
            Expression::Index(expr) => step(&expr.inner, Step::Inside),
            Expression::Slice(expr) => step(&expr.inner, Step::Inside),
            _ => None,
        }
    }

    /// The local and the fields that hold a place by value.
    fn fields_of(&self, expression: &Expression) -> Option<(String, Vec<String>, Position)> {
        match expression {
            Expression::Ident(ident) => self
                .locals
                .contains_key(&ident.name)
                .then(|| (ident.name.clone(), Vec::new(), ident.name_pos.clone())),
            Expression::Group(expr) => self.fields_of(&expr.inner),
            Expression::Selector(expr)
                if parse_pointer_type(self.type_of(&expr.inner)).is_none() =>
            {
                let (name, mut fields, pos) = self.fields_of(&expr.inner)?;
                fields.push(expr.name.clone());
                Some((name, fields, pos))
            }
            _ => None,
        }
    }

    /// Whether the expression names existing memory instead of making a value.
    fn is_place(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Group(expr) => self.is_place(&expr.inner),
            Expression::Propagate(expr) => self.is_place(&expr.inner),
            Expression::Handle(expr) => self.is_place(&expr.inner),
            Expression::Unary(expr) => expr.operator == Kind::Star,
            Expression::Selector(expr) => !self.is_enum_case(expr),
            // A race gives its result to the expression.
            Expression::Index(expr) => !is_race(&expr.inner),
            Expression::Ident(_) | Expression::Slice(_) => true,
            _ => false,
        }
    }

    /// Whether the expression copies the bits of a map entry or a result.
    fn is_copied(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Group(expr) => self.is_copied(&expr.inner),
            Expression::Propagate(_) | Expression::Handle(_) => true,
            Expression::Selector(expr) => {
                parse_pointer_type(self.type_of(&expr.inner)).is_none()
                    && self.is_copied(&expr.inner)
            }
            Expression::Index(expr) => {
                parse_array_type(self.type_of(&expr.inner)).is_some() && self.is_copied(&expr.inner)
            }
            _ => false,
        }
    }

    /// Whether the value lives by value in a local that owns it, or in the
    /// result of a call, so that it can be moved out.
    fn owned_place(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Ident(ident) => self.is_owned(&ident.name),
            Expression::Group(expr) => self.owned_place(&expr.inner),
            Expression::Propagate(expr) => self.owned_place(&expr.inner),
            Expression::Handle(expr) => self.owned_place(&expr.inner),
            Expression::Selector(expr) => {
                parse_pointer_type(self.type_of(&expr.inner)).is_none()
                    && self.owned_place(&expr.inner)
            }
            Expression::Unary(_) | Expression::Index(_) | Expression::Slice(_) => false,
            _ => true,
        }
    }

    /// A borrowed local itself, whose slot is only a copy of the owner's.
    fn is_borrowed_value(&self, place: &Expression) -> bool {
        self.slots(place)
            .unwrap_or_default()
            .iter()
            .any(|path| path.by_value() && self.owner(path.root) != Some(&Owner::Local))
    }
}

impl Change {
    fn path(&self) -> &Path {
        match self {
            Change::Write(path) | Change::Inside(path) | Change::Move(path) => path,
        }
    }

    /// The same change to another place.
    fn at(&self, path: Path) -> Self {
        match self {
            Change::Write(_) => Change::Write(path),
            Change::Inside(_) => Change::Inside(path),
            Change::Move(_) => Change::Move(path),
        }
    }

    /// Whether the change makes what a view or a reference holds invalid.
    fn affects(&self, owner: &Owner) -> bool {
        match owner {
            Owner::View(paths) | Owner::Payload { place: paths, .. } => {
                paths.iter().any(|path| self.reaches(path))
            }
            Owner::Reference(paths) => paths.iter().any(|path| self.ends(path)),
            Owner::Local | Owner::Caller(_) => false,
        }
    }

    /// Whether the change can replace the value at `path`.
    fn reaches(&self, path: &Path) -> bool {
        let (changed, any_changed) = self.path().known();
        let (read, any_read) = path.known();
        if self.path().root != path.root {
            return false;
        }
        if let Some(below) = read.strip_prefix(changed) {
            return match self {
                Change::Write(_) | Change::Move(_) => true,
                Change::Inside(_) => !below.is_empty() || any_changed || any_read,
            };
        }
        changed.strip_prefix(read).is_some_and(|below| {
            any_read || !matches!(self, Change::Inside(_)) && !below.contains(&Step::Inside)
        })
    }

    /// Whether the change can free or empty the memory at `path`.
    fn ends(&self, path: &Path) -> bool {
        let changed = self.path().known().0;
        let (target, any_target) = path.known();
        if self.path().root != path.root {
            return false;
        }
        if let Some(below) = target.strip_prefix(changed) {
            return match self {
                // The place stays where it is and gets a new value.
                Change::Write(_) => {
                    any_target
                        || below
                            .iter()
                            .any(|step| matches!(step, Step::Inside | Step::Payload))
                }
                Change::Inside(_) => any_target || !below.is_empty(),
                Change::Move(_) => true,
            };
        }
        changed.strip_prefix(target).is_some_and(|below| {
            any_target || matches!(self, Change::Move(_)) && !below.contains(&Step::Inside)
        })
    }
}

/// A value that a call borrows.
struct Argument {
    /// The position, or `None` for the called function value.
    index: Option<usize>,
    paths: Vec<Path>,
    /// What a function literal changes, it changes during the call.
    changes: Vec<Change>,
    pos: Position,
    /// How many events came before the next argument.
    seen: usize,
}

#[derive(Default)]
struct Callee {
    takes: Vec<bool>,
    changes: Option<Vec<bool>>,
    known: bool,
    method: bool,
}

impl Callee {
    fn unknown() -> Self {
        Self {
            changes: None,
            known: true,
            method: false,
            takes: Vec::new(),
        }
    }

    fn takes(&self, index: usize) -> bool {
        self.takes.get(index).copied().unwrap_or(false)
    }

    /// Whether the call can change what the argument refers to.
    fn changes(&self, index: usize) -> bool {
        self.known
            && self
                .changes
                .as_ref()
                .is_none_or(|changes| changes.get(index).copied().unwrap_or(true))
    }
}

fn merge(into: &mut Locals, other: &Locals) {
    for (id, local) in &mut into.values {
        let Some(other) = other.values.get(id) else {
            continue;
        };
        if Rc::ptr_eq(local, other) {
            continue;
        }
        let local = Rc::make_mut(local);
        for (part, pos) in &other.moved {
            local
                .moved
                .entry(part.clone())
                .or_insert_with(|| pos.clone());
        }
        if local.stale.is_none() {
            local.stale.clone_from(&other.stale);
        }
        if local.owner != other.owner {
            local.owner = either(&local.owner, &other.owner);
        }
    }
}

/// The owner of a view that reads the places of one of two owners.
fn either(left: &Owner, right: &Owner) -> Owner {
    let is_reference = |owner: &Owner| matches!(owner, Owner::Reference(_));
    let reference = is_reference(left) || is_reference(right);
    let mut paths = Vec::new();
    for owner in [left, right] {
        let found = match owner {
            Owner::Caller(origin) => vec![Path::of(*origin)],
            Owner::View(paths) | Owner::Payload { place: paths, .. } => paths.clone(),
            Owner::Reference(target) => {
                paths.extend(target.iter().cloned());
                continue;
            }
            Owner::Local => continue,
        };
        // A stored pointer refers to what is inside its place.
        let inside: &[Step] = if reference { &[Step::Inside] } else { &[] };
        paths.extend(found.iter().map(|path| path.join(inside)));
    }
    let paths = places(paths);
    if reference {
        Owner::Reference(paths)
    } else {
        Owner::View(paths)
    }
}

fn is_race(expression: &Expression) -> bool {
    matches!(expression, Expression::Taskgroup(group) if group.race)
}

fn ungrouped(expression: &Expression) -> &Expression {
    match expression {
        Expression::Group(group) => ungrouped(&group.inner),
        other => other,
    }
}

/// What an argument refers to: `x` for `&x`.
fn referent(expression: &Expression) -> &Expression {
    match ungrouped(expression) {
        Expression::Unary(expr) if expr.operator == Kind::Amp => ungrouped(&expr.inner),
        other => other,
    }
}

/// The name as the program spells it.
fn source_name(name: &str) -> &str {
    name.strip_prefix(SERVICE_LOCAL_PREFIX).unwrap_or(name)
}

fn root_name(expression: &Expression) -> Option<String> {
    match expression {
        Expression::Ident(ident) => Some(ident.name.clone()),
        Expression::Group(expr) => root_name(&expr.inner),
        Expression::Propagate(expr) => root_name(&expr.inner),
        Expression::Handle(expr) => root_name(&expr.inner),
        Expression::Selector(expr) => root_name(&expr.inner),
        _ => None,
    }
}

fn same_place(left: &Expression, right: &Expression) -> bool {
    match (ungrouped(left), ungrouped(right)) {
        (Expression::Ident(left), Expression::Ident(right)) => left.name == right.name,
        (Expression::Int(left), Expression::Int(right)) => left.value == right.value,
        (Expression::String(left), Expression::String(right)) => left.value == right.value,
        (Expression::Selector(left), Expression::Selector(right)) => {
            left.name == right.name && same_place(&left.inner, &right.inner)
        }
        (Expression::Index(left), Expression::Index(right)) => {
            same_place(&left.inner, &right.inner) && same_place(&left.index, &right.index)
        }
        (Expression::Unary(left), Expression::Unary(right)) => {
            left.operator == Kind::Star
                && right.operator == Kind::Star
                && same_place(&left.inner, &right.inner)
        }
        _ => false,
    }
}

/// The lookup whose missing key `?` or `or` handles.
fn looked_up(expression: &Expression) -> &Expression {
    match expression {
        Expression::Group(expr) => looked_up(&expr.inner),
        Expression::Propagate(expr) => looked_up(&expr.inner),
        Expression::Handle(expr) => looked_up(&expr.inner),
        other => other,
    }
}

/// The part of an assigned value that names the assignment target. The part
/// can move out, because the target gets a new value and nothing can leave the
/// function in between.
pub(crate) fn replaced_part<'a>(
    target: &Expression,
    value: &'a Expression,
) -> Option<&'a Expression> {
    let parts = match ungrouped(value) {
        Expression::Call(call) => call.args.iter().collect::<Vec<_>>(),
        Expression::StructLiteral(literal) => {
            literal.fields.iter().map(|field| &field.value).collect()
        }
        Expression::Unary(unary) if unary.operator == Kind::Amp => {
            return replaced_part(target, &unary.inner);
        }
        _ => return None,
    };
    let mut same = parts
        .into_iter()
        .map(|part| match looked_up(part) {
            entry @ Expression::Index(_) => entry,
            _ => ungrouped(part),
        })
        .filter(|part| same_place(target, part));
    let part = same.next()?;
    same.next().is_none().then_some(part)
}

fn describe(expression: &Expression) -> String {
    fn text(expression: &Expression) -> String {
        match expression {
            Expression::Ident(ident) => source_name(&ident.name).to_string(),
            Expression::Group(expr) => text(&expr.inner),
            Expression::Propagate(expr) => text(&expr.inner),
            Expression::Handle(expr) => text(&expr.inner),
            Expression::Selector(expr) => format!("{}.{}", text(&expr.inner), expr.name),
            Expression::Index(expr) => format!("{}[...]", text(&expr.inner)),
            Expression::Slice(expr) => format!("{}[...]", text(&expr.inner)),
            Expression::Unary(expr) if expr.operator == Kind::Star => {
                format!("*{}", text(&expr.inner))
            }
            Expression::Unary(expr) if expr.operator == Kind::Amp => {
                format!("&{}", text(&expr.inner))
            }
            Expression::Call(expr) => format!("{}(...)", text(&expr.callee)),
            _ => "this value".to_string(),
        }
    }
    text(expression)
}

type ChangedParams = BTreeMap<String, Vec<bool>>;

/// Finds the borrowed parameters through which each function can change the
/// caller's value, until nothing new turns up.
fn changed_params(program: &Program, info: &Info, types: &ExpressionTypes) -> ChangedParams {
    let mut changes = ChangedParams::new();
    for function in &program.functions {
        if let Some(signature) = signature_of(info, function) {
            changes.insert(
                signature.full_name.clone(),
                vec![false; signature.params.len()],
            );
        }
    }
    for signature in info.functions.values() {
        changes
            .entry(signature.full_name.clone())
            .or_insert_with(|| vec![false; signature.params.len()]);
    }
    let functions = program
        .functions
        .iter()
        .filter_map(|function| Some((function, signature_of(info, function)?)))
        .collect::<Vec<_>>();
    let mut callers = BTreeMap::<String, BTreeSet<usize>>::new();
    let mut pending = (0..functions.len()).collect::<BTreeSet<_>>();
    while let Some(position) = pending.pop_last() {
        let (function, signature) = functions[position];
        let used = RefCell::default();
        let mut checker = Checker {
            info,
            types,
            changes: &changes,
            used: &used,
            diag: &mut List::default(),
            reported: &mut BTreeSet::new(),
            locals: Locals::default(),
            next_id: 0,
            loops: Vec::new(),
            events: Vec::new(),
            exits: Vec::new(),
            replaced: None,
            taken: Vec::new(),
            stopped: false,
        };
        checker.declare_params(function, signature);
        let declared = checker.locals.clone();
        checker.block(&function.body);
        let mut events = checker.events;
        events.append(&mut checker.exits);
        let receiver = function.receiver.iter().map(|receiver| &receiver.name);
        let params = receiver.chain(function.params.iter().map(|param| &param.name));
        let mut found = false;
        for (index, name) in params.enumerate() {
            let Some(Owner::Caller(origin)) = declared.get(name).map(|local| &local.owner) else {
                continue;
            };
            if events.iter().any(|event| event.path().root == *origin)
                && let Some(params) = changes.get_mut(&signature.full_name)
                && !params[index]
            {
                params[index] = true;
                found = true;
            }
        }
        for callee in used.into_inner() {
            callers.entry(callee).or_default().insert(position);
        }
        if found && let Some(callers) = callers.get(&signature.full_name) {
            pending.extend(callers);
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use crate::{checker::check_program, mono::monomorphize_program, parser::parse_file};

    const PRELUDE: &str = r#"package main
error Boom
struct Node {
    value i32
    next *Node
}
struct Pair {
    left []i32
    right []i32
    tag i32
}
struct Box2 {
    pair Pair
    name str
}
enum Shape {
    Many { items []str }
    One { item str }
    Empty
}
interface Sink {
    put(text str) void
    total() i32
}
struct Mem {
    lines []str
}
fn (m *Mem) put(text str) void {
    (*m).lines = append((*m).lines, text)
}
fn (m *Mem) total() i32 {
    return len((*m).lines)
}
fn keep(move xs []i32) i32 {
    return len(xs)
}
fn fail(on bool) !i32 {
    if on {
        return error.Boom
    }
    return 1
}
fn fresh(n i32) []i32 {
    out := []i32{}
    for i := 0; i < n; i += 1 {
        out = append(out, i)
    }
    return out
}
fn clear(p *Pair) void {
    (*p).left = []i32{}
}
fn grow(p *Pair) i32 {
    (*p).left = append((*p).left, 1)
    return len((*p).left)
}
"#;

    /// Each entry has a body for `main`, extra declarations, and the expected
    /// diagnostic.
    const REJECTED: &[(&str, &str, &str)] = &[
        (
            r#"
    a := fresh(3)
    b := a
    print(to_str(len(a) + len(b)))
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    a := fresh(3)
    for i := 0; i < 2; i += 1 {
        keep(a)
    }
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    a := fresh(3)
    if len(a) == 3 {
        keep(a)
    }
    print(to_str(len(a)))
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    a := fresh(3)
    two(a, a)
"#,
            r#"fn two(move a []i32, move b []i32) i32 {
    return len(a) + len(b)
}"#,
            "moved on line",
        ),
        (
            r#"
    a := fresh(3)
    mix(a, a)
"#,
            r#"fn mix(a []i32, move b []i32) i32 {
    return len(a) + len(b)
}"#,
            "later argument",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    v := p.left
    p.left = []i32{}
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    v := p.left
    p.left = append(p.left, 1)
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    v := p.left
    clear(&p)
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    v := p.left
    for i := 0; i < 2; i += 1 {
        print(to_str(v[0]))
        clear(&p)
    }
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    a := [][]i32{fresh(1)}
    v := a[0]
    v2 := &a
    var node *Node = nil
    w := &node
    {
        inner := fresh(2)
        w2 := inner[0:1]
        print(to_str(len(w2)))
    }
    view(a)
"#,
            r#"fn view(a [][]i32) void {
    v := a[0]
    if len(a) == 1 {
        b := [][]i32{fresh(9)}
        v = b[0]
    }
    print(to_str(v[0]))
}"#,
            "ended with its block",
        ),
        (
            r#"
    a := fresh(2)
    b := fresh(3)
    v := a[0:1]
    if len(a) == 2 {
        v = b[0:1]
    }
    b = []i32{}
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    print(to_str(len(same(fresh(2)))))
"#,
            r#"fn same(a []i32) []i32 {
    return a
}"#,
            "is borrowed",
        ),
        (
            r#"
    print(to_str(len(same(Pair{left: fresh(1), right: fresh(1), tag: 1}))))
"#,
            r#"fn same(a Pair) []i32 {
    return a.left
}"#,
            "cannot move",
        ),
        (
            r#"
    print(to_str(*ref()))
"#,
            r#"fn ref() *i32 {
    x := 4
    p := &x
    return p
}"#,
            "is a view",
        ),
        (
            r#"
    v := Pair{left: fresh(3), right: fresh(1), tag: 2}
    w := v.left[0:2]
    keep(w)
"#,
            r#""#,
            "is a view",
        ),
        (
            r#"
    v := fresh(3)[0:2]
    print(to_str(v[0]))
"#,
            r#""#,
            "ends with this statement",
        ),
        (
            r#"
    a := [][]i32{fresh(1)}
    keep(a[0])
"#,
            r#""#,
            "cannot move",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    keep(p.left)
    q := p
    print(to_str(q.tag))
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    keep(p.left)
    keep(p.left)
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    s := Shape.Many([]str{"a"})
    match s {
    case Shape.Many(m) {
        s = Shape.Empty
        print(m.items[0])
    }
    else { }
    }
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    f := make(fresh(2))
    print(to_str(f()))
"#,
            r#"fn make(a []i32) fn() i32 {
    return fn() i32 {
        return len(a)
    }
}"#,
            "outlives",
        ),
        (
            r#"
    a := fresh(2)
    f := fn() i32 {
        return len(a)
    }
    print(to_str(len(a) + f()))
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    c := chan_new[[]i32](1)
    a := fresh(1)
    chan_send(c, a) or |err| { return 1 }
    print(to_str(len(a)))
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    both(&p, p.left)
"#,
            r#"fn both(p *Pair, xs []i32) i32 {
    clear(p)
    return xs[0]
}"#,
            "overlaps",
        ),
        (
            r#"
    m := Mem{lines: []str{"a"}}
    lines := m.lines
    (&m).put("b")
    print(lines[0])
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    print(to_str(pick(p.left, grow(&p))))
"#,
            r#"fn pick(xs []i32, n i32) i32 {
    return xs[0] + n
}"#,
            "later argument",
        ),
        (
            r#"
    a := fresh(3)
    r := taskgroup []i32 {
        spawn keep(a)
        spawn keep(a)
    }
    print(to_str(r[0]))
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    m := &Mem{lines: []str{}}
    var s Sink = m
    s.put("a")
    print(to_str(len(m.lines)))
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    x := fresh(2)
    p := &x
    keep(x)
    print(to_str(len(*p)))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    x := fresh(2)
    p := &x[0]
    x = append(x, 5)
    print(to_str(*p))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    s := Shape.Many([]str{"a"})
    match s {
    case Shape.Many(m) {
        p := &m
        s = Shape.One("zz")
        print((*p).items[0])
    }
    else { }
    }
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    print(to_str(go(&Pair{left: fresh(3), right: fresh(2), tag: 1})))
"#,
            r#"fn go(p *Pair) i32 {
    v := (*p).left
    clear(p)
    return v[0]
}"#,
            "changed on line",
        ),
        (
            r#"
    head := &Node{value: 1, next: &Node{value: 2, next: nil}}
    node := (*head).next
    (*head).next = nil
    print(to_str((*node).value))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    v := p.left[0:1]
    p = Pair{left: fresh(1), right: fresh(2), tag: 1}
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    a := fresh(1)
    nothing() or |err| {
        keep(a)
    }
    print(to_str(len(a)))
"#,
            r#"fn nothing() !void {
    return
}"#,
            "moved on line",
        ),
        (
            r#"
    a := fresh(1)
    b := len(a) == 1 && keep(a) == 1
    if b { print(to_str(len(a))) }
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    m := map[str][]i32{"a": fresh(2)}
    v := m["a"] or |err| { return 1 }
    m["b"] = fresh(3)
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    m := map[str][]i32{"a": fresh(2)}
    v := m["a"] or |err| { return 1 }
    delete(m, "a")
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    q := &p
    v := (*q).left
    clear(q)
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    s := Shape.Many([]str{"a"})
    match s {
    case Shape.Many(m) {
        many(m.items)
    }
    else { }
    }
    match s {
    case Shape.Many(m) { print(m.items[0]) }
    else { }
    }
"#,
            r#"fn many(move xs []str) i32 {
    return len(xs)
}"#,
            "moved on line",
        ),
        (
            r#"
    print(to_str(len(*wrap(fresh(2)))))
"#,
            r#"fn wrap(xs []i32) *[]i32 {
    return &xs
}"#,
            "is borrowed",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    a := &p
    b := a
    v := p.left
    (*b).left = []i32{}
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    a := &p
    b := a
    v := (*b).left
    p.left = []i32{}
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    q := &p
    print(to_str(apply(fn() void { clear(q) }, p.left)))
"#,
            r#"fn apply(f fn() void, xs []i32) i32 {
    f()
    return xs[0]
}"#,
            "argument",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    q := &p
    print(to_str(apply(p.left, fn() void { clear(q) })))
"#,
            r#"fn apply(xs []i32, f fn() void) i32 {
    f()
    return xs[0]
}"#,
            "argument",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    e := fresh(1)
    a := e[0:1]
    b := e[0:1]
    c := e[0:1]
    for i := 0; i < 5; i += 1 {
        print(to_str(c[0]))
        c = b
        b = a
        a = p.left
        if i == 3 { p.left = []i32{} }
    }
"#,
            r#""#,
            "views",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    h := Holder{p: &p}
    print(to_str(p.tag + (*h.p).tag))
"#,
            r#"struct Holder {
    p *Pair
}"#,
            "moved on line",
        ),
        (
            r#"
    a := [2][]i32{fresh(1), fresh(2)}
    v := a[0]
    a[0] = fresh(1)
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    s := Holder{xs: []i32{}}
    put(&s, fresh(2))
"#,
            r#"struct Holder {
    xs []i32
}
fn put(h *Holder, xs []i32) void {
    (*h).xs = xs
}"#,
            "is borrowed",
        ),
        (
            r#"
    put(Pair{left: fresh(3), right: fresh(2), tag: 1})
"#,
            r#"fn put(p Pair) void {
    p.left = []i32{}
}"#,
            "cannot change a part",
        ),
        (
            r#"
    put(fresh(1))
"#,
            r#"fn put(xs []i32) void {
    xs = fresh(2)
}"#,
            "is borrowed",
        ),
        (
            r#"
    put(fresh(1))
"#,
            r#"fn put(xs []i32) []i32 {
    return append(xs, 2)
}"#,
            "is borrowed",
        ),
        (
            r#"
    m := Mem{lines: []str{"a"}}
    use2(&m, m.lines)
"#,
            r#"fn use2(s Sink, xs []str) void {
    s.put("b")
    print(xs[0])
}"#,
            "overlaps",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    q := &p
    (*q).left = id(id((*q).left))
"#,
            r#"fn id(move x []i32) []i32 {
    return x
}"#,
            "cannot move",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(2), tag: 1}
    q := &p
    go(q) or |err| { return 1 }
"#,
            r#"fn go(q *Pair) !void {
    (*q).left = id((*q).left)?
    return
}
fn id(move x []i32) ![]i32 {
    return x
}"#,
            "cannot move",
        ),
        (
            r#"
    p := &Pair{left: fresh(3), right: fresh(2), tag: 1}
    v := (*p).left
    if len(v) == 3 { p = &Pair{left: fresh(1), right: fresh(2), tag: 1} }
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    print(to_str(len(hold[[]i32]([]i32{1}))))
"#,
            r#"fn hold[T](x T) T {
    return x
}"#,
            "is borrowed",
        ),
        (
            r#"
    a := fresh(3)
    for {
        if len(a) == 3 {
            keep(a)
            break
        }
    }
    keep(a)
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    a := fresh(3)
    for i := 0; i < 3; i += 1 {
        if i == 0 {
            keep(a)
            continue
        }
        print(to_str(len(a)))
    }
"#,
            r#""#,
            "moved on line",
        ),
        (
            r#"
    var s Shape = Shape.One("x")
    look(s)
"#,
            r#"fn look(s Shape) void {
    xs := []str{"q"}
    v := xs[0:1]
    match make() {
    case Shape.Many(m) { v = m.items }
    else { }
    }
    print(v[0])
}
fn make() Shape {
    return Shape.Many([]str{"a" + to_str(1)})
}"#,
            "ended with its block",
        ),
        (
            r#"
    a := fresh(3)
    v := a[0:1]
    for {
        a := "x"
        if len(a) == 1 { break }
    }
    a = []i32{}
    print(to_str(v[0]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    f(x)
    print(to_str(len(x.left)))
    print(to_str(x.left[1]))
"#,
            r#"fn f(p Pair) void { clear(&p) }"#,
            "cannot change a part",
        ),
        (
            r#"
    x := fresh(3)
    f(x)
    print(to_str(x[1]))
"#,
            r#"fn f(xs []i32) void { q := &xs
   (*q) = fresh(2) }"#,
            "cannot change a part",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    x.wipe()
    print(to_str(x.left[1]))
"#,
            r#"fn (p Pair) wipe() void { q := &p
  (*q).left = []i32{} }"#,
            "cannot change a part",
        ),
        (
            r#"
    a := [2][]i32{fresh(3), fresh(2)}
    f(a)
    print(to_str(a[0][1]))
"#,
            r#"fn f(a [2][]i32) void { p := &a[0]
  (*p) = fresh(1) }"#,
            "cannot change a part",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    v := x.left
    set(&v)
    print(to_str(x.left[1]))
"#,
            r#"fn set(p *[]i32) void { (*p) = fresh(2) }"#,
            "cannot change a part",
        ),
        (
            r#"
    m := map[str]Pair{"a": Pair{left: fresh(3), right: fresh(1), tag: 0}}
    v := m["a"] or |err| { return 1 }
    clear(&v)
    w := m["a"] or |err| { return 1 }
    print(to_str(len(w.left)))
    print(to_str(w.left[1]))
"#,
            r#""#,
            "cannot change a part",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    print(to_str(f(&x)))
    print(to_str(x.left[1]))
"#,
            r#"fn f(p *Pair) i32 { q := *p
  r := &q
  (*r).left = fresh(1)
  return len((*p).left) }"#,
            "cannot change a part",
        ),
        (
            r#"
    o := &Mem{lines: []str{"a" + to_str(1)}}
    all := []Mem{Mem{lines: []str{"a" + to_str(1)}}}
    m := all[0]
    (&m).put("b")
    print(to_str(len(all[0].lines)) + all[0].lines[0])
"#,
            r#""#,
            "cannot change a part",
        ),
        (
            r#"
    bad(Mem{lines: []str{}})
"#,
            r#"fn add(s Sink) void { s.put("x") }
fn bad(m Mem) void { add(&m) }"#,
            "cannot change a part",
        ),
        (
            r#"
    go(&N{items: fresh(3), next: &N{items: fresh(3), next: nil}})
"#,
            r#"struct N { items []i32
 next *N }
fn go(head *N) void {
    v := (*(*head).next).items
    node := head
    for i := 0; i < 1; i += 1 { node = (*node).next }
    (*node).items = []i32{}
    print(to_str(v[1]))
}"#,
            "changed on line",
        ),
        (
            r#"
    go(false)
"#,
            r#"fn go(c bool) void {
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    p := &x.left
    if c { p = &x.right }
    v := x.left
    (*p) = []i32{}
    print(to_str(v[1]))
}"#,
            "changed on line",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    p := &x
    pp := &p
    v := x.left
    (**pp).left = []i32{}
    print(to_str(v[1]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    y := Pair{left: fresh(4), right: fresh(1), tag: 0}
    p := &x
    pp := &p
    q := *pp
    p = &y
    v := x.left
    (*q).left = []i32{}
    print(to_str(v[1]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    a := [][]i32{fresh(3)}
    v := a[0]
    q := &v
    a = [][]i32{}
    print(to_str((*q)[1]))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    v := p.left
    print(to_str(apply(&p, fn() i32 { return v[1] })))
"#,
            r#"fn apply(p *Pair, f fn() i32) i32 { clear(p)
    return f() }"#,
            "overlaps",
        ),
        (
            r#"
    s := "old" + to_str(2)
    print(use2(&s, fn() str { return s }))
"#,
            r#"fn use2(a *str, f fn() str) str { (*a) = "new" + to_str(1)
    return f() }"#,
            "overlaps",
        ),
        (
            r#"
    m := &Mem{lines: []str{"a" + to_str(1), "b"}}
    print(to_str(m.drain(fn(s str) i32 { return len((*m).lines[0]) })))
"#,
            r#"fn (m *Mem) each(f fn(str) void) void { for i := 0; i < len((*m).lines); i += 1 { f((*m).lines[i]) } }
fn (m *Mem) drain(f fn(str) i32) i32 { (*m).lines = []str{}
   return f("q") }"#,
            "overlaps",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    q := &p
    n := fn(xs []i32) i32 { clear(q)
        return xs[1] }(p.left)
    print(to_str(n))
"#,
            r#""#,
            "changes another argument",
        ),
        (
            r#"
    a := fresh(3)
    h := FF{f: fn(p *FF) i32 { (*p).f = fn(q *FF) i32 { return 1 }
       return len(a) }}
    g := h.f
    print(to_str(g(&h)))
"#,
            r#"struct FF { f fn(*FF) i32 }"#,
            "overlaps the called",
        ),
        (
            r#"
    a := fresh(3)
    h := FF{fs: []fn(*FF) i32{fn(p *FF) i32 { (*p).fs = []fn(*FF) i32{}
       return len(a) }}}
    print(to_str(h.fs[0](&h)))
"#,
            r#"struct FF { fs []fn(*FF) i32 }"#,
            "overlaps the called",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    print(to_str(total2(p.left[ch(&p):])))
    print(to_str(total2(p.left[0:ch(&p)])))
    print(to_str(p.left[ch(&p)]))
    q := &Pair{left: fresh(3), right: fresh(1), tag: 0}
    print(to_str((*q).left[ch(q)]))
"#,
            r#"fn total2(xs []i32) i32 { return xs[0] }
fn ch(p *Pair) i32 { (*p).left = []i32{1, 1, 1}
    return 1 }"#,
            "this operand changes",
        ),
        (
            r#"
    h := H{m: map[str]i32{"a": 1}}
    print(to_str(h.m[ch(&h)] or |err| { return 7 }))
"#,
            r#"struct H { m map[str]i32 }
fn ch(h *H) str { (*h).m = map[str]i32{}
    return "a" }"#,
            "this operand changes",
        ),
        (
            r#"
    h := H{m: map[str]i32{"a": 1}}
    delete(h.m, ch(&h))
    print(to_str(len(h.m)))
"#,
            r#"struct H { m map[str]i32 }
fn ch(h *H) str { (*h).m = map[str]i32{}
    return "a" }"#,
            "this operand changes",
        ),
        (
            r#"
    h := H{m: map[str]i32{"a": 1}}
    h.m[ch(&h)] = 3
    print(to_str(len(h.m)))
"#,
            r#"struct H { m map[str]i32 }
fn ch(h *H) str { (*h).m = map[str]i32{}
    return "k" }"#,
            "this operand changes",
        ),
        (
            r#"
    p := G{g: [][]i32{fresh(3), fresh(3)}}
    print(to_str(p.g[1][ch(&p)]))
    p.g[1][ch(&p)] = 9
    print(to_str(p.g[1][1]))
"#,
            r#"struct G { g [][]i32 }
fn ch(p *G) i32 { (*p).g = [][]i32{fresh(3), fresh(3)}
    return 1 }"#,
            "this operand changes",
        ),
        (
            r#"
    m := Mem{lines: []str{"a" + to_str(1)}}
    m.lines[0] += ch(&m)
    print(m.lines[0])
"#,
            r#"fn ch(m *Mem) str { (*m).lines = []str{"n" + to_str(1)}
    return "x" + to_str(2) }"#,
            "changes the assignment target",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    p.left[1] += ch(&p)
    print(to_str(p.left[1]))
"#,
            r#"fn ch(p *Pair) i32 { (*p).left = []i32{1, 1, 1}
    return 1 }"#,
            "changes the assignment target",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    g(&p)
    print(to_str(p.left[0]))
"#,
            r#"fn f(move x []i32, y []i32) []i32 { x = []i32{}
   return append(x, y[1]) }
fn g(p *Pair) void { (*p).left = f((*p).left, (*p).left[0:2]) }"#,
            "uses the assignment target",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    g(&p)
    print(to_str(len(p.left)) + " " + to_str(p.left[3]))
"#,
            r#"fn f(move x []i32, p *Pair) []i32 { return append(x, len((*p).left)) }
fn g(p *Pair) void { (*p).left = f((*p).left, p) }"#,
            "uses the assignment target",
        ),
        (
            r#"
    p := G{g: [][]i32{fresh(3), fresh(2)}, i: 1}
    go(&p)
    print(to_str(len(p.g[0])))
"#,
            r#"struct G { g [][]i32
 i i32 }
fn f(move x []i32, n i32) []i32 { return append(x, n) }
fn ch(p *G) i32 { (*p).g = [][]i32{fresh(5)}
   (*p).i = 0
   return 7 }
fn go(p *G) void { (*p).g[(*p).i] = f((*p).g[(*p).i], ch(p)) }"#,
            "uses the assignment target",
        ),
        (
            r#"
    h := H{m: map[str]i32{"a": 1}, n: 1}
    q := &h
    km(h.m)
    print(to_str(len((*q).m)))
"#,
            r#"struct H { m map[str]i32
 n i32 }
fn km(move m map[str]i32) i32 { return len(m) }"#,
            "changed on line",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    q := &p
    print(to_str(f(p.left, q)))
"#,
            r#"fn f(move x []i32, p *Pair) i32 { return len((*p).left) }"#,
            "changed on line",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(3), tag: 0}
    v0 := x.right
    v1 := x.right
    v2 := x.right
    v3 := x.right
    v4 := x.right
    v5 := x.right
    v6 := x.right
    v7 := x.right
    v8 := x.right
    v9 := x.right
    v10 := x.right
    v11 := x.right
    v12 := x.right
    v13 := x.right
    v14 := x.right
    v15 := x.right
    v16 := x.right
    v17 := x.right
    v18 := x.right
    v19 := x.right
    for i := 0; i < 30; i += 1 {
      v19 = v18
      v18 = v17
      v17 = v16
      v16 = v15
      v15 = v14
      v14 = v13
      v13 = v12
      v12 = v11
      v11 = v10
      v10 = v9
      v9 = v8
      v8 = v7
      v7 = v6
      v6 = v5
      v5 = v4
      v4 = v3
      v3 = v2
      v2 = v1
      v1 = v0
      v0 = x.left
    }
    x.left = []i32{}
    print(to_str(v19[1]) + " ")
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    x := T{xs: fresh(2)}
    var c Closer = x
    print(to_str(c.close()))
    print(to_str(c.close()))
"#,
            r#"interface Closer { close() i32 }
struct T { xs []i32 }
fn (move t T) close() i32 { return keep(t.xs) }"#,
            "does not match interface",
        ),
        (
            r#"
    s := Shape.Many([]str{"a"})
    o := Shape.Many([]str{"b"})
    match s {
    case Shape.Many(m) { match o { case Shape.Many(n) { m = n }
     else {} } }
    else {}
    }
"#,
            r#""#,
            "part of the matched value",
        ),
        (
            r#"
    x := &Pair{left: fresh(3), right: fresh(1), tag: 0}
    v := (*x).left
    print(to_str(do(fn() i32 { clear(x)
       return v[1] })))
"#,
            r#"fn do(f fn() i32) i32 { return f() }"#,
            "changed on line",
        ),
        (
            r#"
    print(to_str(go(&Node{value: 1, next: &Node{value: 2, next: nil}})))
"#,
            r#"fn do(f fn() i32) i32 { return f() }
fn go(h *Node) i32 { c := (*h).next
   return do(fn() i32 { (*h).next = nil
      return (*c).value }) }"#,
            "changed on line",
        ),
        (
            r#"
    x := &Pair{left: fresh(3), right: fresh(1), tag: 0}
    v := (*x).left
    print(to_str(fn() i32 { clear(x)
       return v[1] }()))
"#,
            r#""#,
            "changed on line",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    p := &x
    print(to_str(do(fn() i32 { v := x.left
       clear(p)
       return v[1] })))
"#,
            r#"fn do(f fn() i32) i32 { return f() }"#,
            "changed on line",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    go(x)
    print(to_str(x.left[1]))
"#,
            r#"fn do(f fn() void) void { f() }
fn go(t Pair) void { q := &t
   do(fn() void { clear(q) }) }"#,
            "cannot change a part",
        ),
        (
            r#"
    x := Pair{left: fresh(3), right: fresh(1), tag: 0}
    v := x.left
    q := &v
    do(fn() void { set(q) })
    print(to_str(x.left[1]))
"#,
            r#"fn set(p *[]i32) void { (*p) = fresh(2) }
fn do(f fn() void) void { f() }"#,
            "cannot change a part",
        ),
        (
            r#"
    m := Mem{lines: []str{"a" + to_str(1)}}
    go(m)
    print(m.lines[0])
"#,
            r#"fn do(f fn() void) void { f() }
fn go(m Mem) void { var s Sink = &m
   do(fn() void { s.put("b") }) }"#,
            "cannot change a part",
        ),
        (
            r#"
    m := []U{U.A(fresh(3))}
    v := m[0]
    match v { case U.A(k) { m[0] = U.No
       print(to_str(k.xs[1])) } else {} }
"#,
            r#"enum U { A { xs []i32 }
 No }"#,
            "changed on line",
        ),
        (
            r#"
    m := V.W{u: U.A(fresh(3)), n: 1}
    match m { case V.W(w) { v := w.u
       match v { case U.A(k) { m = V.No
         print(to_str(k.xs[1])) } else {} } } else {} }
"#,
            r#"enum U { A { xs []i32 }
 No }
enum V { W { u U
 n i32 }
 No }"#,
            "changed on line",
        ),
        (
            r#"
    go([]U{U.A(fresh(2)), U.B{n: 7, m: 8, k: 9, s: []str{}}})
"#,
            r#"enum U { A { xs []i32 }
 B { n i32
 m i32
 k i32
 s []str } }
fn go(us []U) void { v := us[0]
   match v { case U.A(a) { v = us[1]
      print(to_str(a.xs[0])) } else {} } }"#,
            "changed on line",
        ),
        (
            r#"
    go(U.A(fresh(2)), U.B{n: 7, m: 8, k: 9, s: []str{}})
"#,
            r#"enum U { A { xs []i32 }
 B { n i32
 m i32
 k i32
 s []str } }
fn go(v U, w U) void {
   match v { case U.A(a) { v = w
      print(to_str(a.xs[0])) } else {} } }"#,
            "changed on line",
        ),
        (
            r#"
    m := map[str]Shape{"a": Shape.Many([]str{"x" + to_str(1)})}
    match m["a"] or |err| { return 1 } {
    case Shape.Many(k) { p := &k
       (*p).items = []str{"z", "y"} }
    else {}
    }
    match m["a"] or |err| { return 1 } {
    case Shape.Many(k) { print(to_str(len(k.items)) + k.items[0]) }
    else {}
    }
"#,
            r#""#,
            "cannot change a part",
        ),
        (
            r#"
    s := Cn.C{n: 1, xs: fresh(2)}
    inc(&s)
    match s { case Cn.C(c) { print(to_str(c.n * 10 + c.xs[0])) } else {} }
    m := map[str]Cn{"a": Cn.C{n: 1, xs: fresh(1)}}
    match m["a"] or |err| { return 1 } { case Cn.C(c) { c.n = 5 } else {} }
    match m["a"] or |err| { return 1 } { case Cn.C(c) { print(to_str(c.n)) } else {} }
"#,
            r#"enum Cn { C { n i32
 xs []i32 }
 No }
fn inc(p *Cn) void { match *p { case Cn.C(c) { c.n = c.n + 1
   c.xs[0] = 9 }
   else {} } }"#,
            "cannot change a part",
        ),
        (
            r#"
    m := map[i32][]i32{1: fresh(3)}
    i := 1
    m[i] = append(m[i] or |err| { return 1 }, bump(&i))
"#,
            r#"fn bump(p *i32) i32 {
    (*p) += 1
    return 1
}"#,
            "changes the assignment target",
        ),
        (
            r#"
    p := Pair{left: fresh(3), right: fresh(1), tag: 0}
    q := &p
    w := p.left
    twice(fn() i32 {
        n := w[0]
        clear(q)
        return n
    })
"#,
            r#"fn twice(f fn() i32) i32 {
    return f() + f()
}"#,
            "changed on line",
        ),
    ];

    #[test]
    fn rejects_programs_that_break_ownership() {
        let mut wrong = Vec::new();
        for (body, declarations, expected) in REJECTED {
            let source =
                format!("{PRELUDE}\n{declarations}\nfn main() i32 {{{body}    return 0\n}}\n");
            let (program, diagnostics) = parse_file("main.yar", &source);
            assert_eq!(diagnostics, Vec::new(), "{source}");
            let (program, diagnostics) = monomorphize_program(&program);
            assert_eq!(diagnostics, Vec::new(), "{source}");
            let (_info, diagnostics) = check_program(&program);
            if !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains(expected))
            {
                wrong.push(format!("want {expected:?}, got {diagnostics:?}\n{body}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
