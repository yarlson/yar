//! Who frees each value that generated code handles.
//!
//! An expression yields a value that a statement slot, a place, or nobody
//! owns. A consumer either reads the value or takes it with `consume`. A move
//! zeroes the place that it leaves, so scopes drop every slot unconditionally.

use super::*;

/// How code may use the memory behind an address.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Access {
    /// The value can be moved out: a local owns it by value.
    pub movable: bool,
    /// No call in the same statement can change or free the value.
    pub stable: bool,
    /// The memory ends with the current statement.
    pub temporary: bool,
    /// A borrowed parameter or a view, whose owner is elsewhere.
    pub view: bool,
}

impl Access {
    /// Access through a pointer or an element.
    pub(super) fn indirect(self) -> Self {
        Self {
            temporary: self.temporary,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Origin {
    /// Needs no drop: a scalar, static data, or a zero value.
    None,
    /// The slot of the current statement holds the only copy.
    Temp(String),
    /// Memory with another owner holds the value.
    Place { ptr: String, access: Access },
    /// Another owner holds the value, at no known address.
    Borrowed { temporary: bool },
    /// `&place`: a borrow until something must own it. Then the value moves
    /// into a box.
    Reference(Address),
    /// An interface value that still borrows its data.
    Interface { source: Box<Value>, table: String },
    /// A function literal whose environment still borrows its captures.
    Closure {
        code: String,
        captures: Vec<CaptureInfo>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Slot {
    pub ptr: String,
    pub type_: String,
}

impl FunctionEmitter<'_, '_> {
    pub(super) fn needs_drop(&self, type_: &str) -> bool {
        self.generator.info.owns_memory(type_)
    }

    /// Gives a fresh value that no one owns yet to the current statement.
    pub(super) fn adopt(&mut self, value: Value) -> Result<Value, CodegenError> {
        if value.origin != Origin::None
            || matches!(value.repr.as_str(), "null" | "zeroinitializer")
            || !self.needs_drop(&value.type_)
        {
            return Ok(value);
        }
        let llvm_type = self.llvm_type(&value.type_)?;
        let slot = format!("%{}", self.temp("owned"));
        self.zeroed_slots
            .push(format!("  store {llvm_type} zeroinitializer, ptr {slot}\n"));
        self.body.push_str(&format!(
            "  {slot} = alloca {llvm_type}\n  store {llvm_type} {}, ptr {slot}\n",
            value.repr
        ));
        self.temps.push(Slot {
            ptr: slot.clone(),
            type_: value.type_.clone(),
        });
        Ok(Value {
            origin: Origin::Temp(slot),
            ..value
        })
    }

    /// Keeps a shared value alive while the rest of the statement runs.
    pub(super) fn hold(&mut self, value: Value) -> Result<Value, CodegenError> {
        let shared = matches!(value.origin, Origin::Place { .. } | Origin::Borrowed { .. })
            && !self.generator.info.is_move_only(&value.type_);
        if shared {
            let owned = self.consume(value)?;
            return self.adopt(owned);
        }
        Ok(value)
    }

    /// Prepares an argument that the callee borrows.
    pub(super) fn borrow(&mut self, value: Value) -> Result<Value, CodegenError> {
        match value.origin {
            Origin::Place { access, .. } if access.stable => Ok(value),
            _ => self.hold(value),
        }
    }

    /// Takes the value. The caller must store it somewhere that is dropped.
    pub(super) fn consume(&mut self, value: Value) -> Result<Value, CodegenError> {
        let Value {
            type_,
            repr,
            origin,
        } = value;
        let repr = match origin {
            Origin::None => repr,
            Origin::Temp(ptr) => self.take(&ptr, &type_)?,
            Origin::Place { ptr, access } if self.generator.info.is_move_only(&type_) => {
                if !access.movable {
                    return Err(CodegenError::unsupported(format!(
                        "move of a borrowed {type_}"
                    )));
                }
                self.take(&ptr, &type_)?
            }
            Origin::Borrowed { .. } if self.generator.info.is_move_only(&type_) => {
                return Err(CodegenError::unsupported(format!(
                    "move of a borrowed {type_}"
                )));
            }
            Origin::Place { .. } | Origin::Borrowed { .. } => self.duplicate(&type_, &repr)?,
            Origin::Reference(address) => {
                let value = self.load_address(&address)?;
                let value = self.consume(value)?;
                self.emit_box(&value)?
            }
            Origin::Interface { source, table } => {
                let source = self.consume(*source)?;
                let data = if parse_pointer_type(&source.type_).is_some() {
                    source.repr
                } else {
                    self.emit_box(&source)?
                };
                self.emit_interface_value(&data, &table)
            }
            Origin::Closure { code, captures } => self.emit_owned_closure(&code, &captures)?,
        };
        Ok(Value::plain(type_, repr))
    }

    /// Loads the value and leaves zero, which owns nothing, in its place.
    fn take(&mut self, ptr: &str, type_: &str) -> Result<String, CodegenError> {
        let llvm_type = self.llvm_type(type_)?;
        let taken = self.temp("taken");
        self.body.push_str(&format!(
            "  %{taken} = load {llvm_type}, ptr {ptr}\n  store {llvm_type} zeroinitializer, ptr {ptr}\n"
        ));
        Ok(format!("%{taken}"))
    }

    pub(super) fn duplicate(&mut self, type_: &str, repr: &str) -> Result<String, CodegenError> {
        let glue = self.generator.clone_glue(type_)?;
        if glue == "null" {
            return Ok(repr.to_string());
        }
        let slot = self.emit_stack_slot("clone.slot", type_, repr)?;
        self.body
            .push_str(&format!("  call void {glue}(ptr {slot})\n"));
        let copy = self.temp("clone");
        let llvm_type = self.llvm_type(type_)?;
        self.body
            .push_str(&format!("  %{copy} = load {llvm_type}, ptr {slot}\n"));
        Ok(format!("%{copy}"))
    }

    fn emit_box(&mut self, value: &Value) -> Result<String, CodegenError> {
        let data = self.emit_alloc_type(&value.type_)?;
        self.body.push_str(&format!(
            "  store {} {}, ptr {data}\n",
            self.llvm_type(&value.type_)?,
            value.repr
        ));
        Ok(data)
    }

    fn emit_owned_closure(
        &mut self,
        code: &str,
        captures: &[CaptureInfo],
    ) -> Result<String, CodegenError> {
        let size = self.closure_env_size(captures)?;
        let env = self.emit_alloc_bytes(&size.to_string());
        self.emit_closure_env(&env, captures, true)?;
        Ok(self.emit_closure_value(code, &env))
    }

    pub(super) fn emit_closure_env(
        &mut self,
        env: &str,
        captures: &[CaptureInfo],
        owned: bool,
    ) -> Result<(), CodegenError> {
        let env_type = self.closure_env_type_literal(captures)?;
        let (drop, clone) = self.generator.env_glue(captures)?;
        let size = self.closure_env_size(captures)?.to_string();
        let header = [("ptr", drop), ("ptr", clone), ("i64", size)];
        for (index, (type_, field)) in header.iter().enumerate() {
            self.emit_env_field(&env_type, env, index, type_, field);
        }
        for (index, capture) in captures.iter().enumerate() {
            let local = self.locals.get(&capture.name).cloned().ok_or_else(|| {
                CodegenError::unsupported(format!("missing captured local {:?}", capture.name))
            })?;
            let mut value = self.load_local(&local)?;
            if owned && self.generator.info.copies_capture(capture) {
                value.repr = self.duplicate(&value.type_, &value.repr)?;
            } else if owned {
                value = self.consume(value)?;
            }
            let llvm_type = self.llvm_type(&capture.type_)?;
            self.emit_env_field(&env_type, env, index + GLUE_FIELDS, &llvm_type, &value.repr);
        }
        Ok(())
    }

    fn emit_env_field(
        &mut self,
        env_type: &str,
        env: &str,
        index: usize,
        type_: &str,
        value: &str,
    ) {
        let field = self.temp("closure.env.ptr");
        self.body.push_str(&format!(
            "  %{field} = getelementptr inbounds {env_type}, ptr {env}, i32 0, i32 {index}\n  store {type_} {value}, ptr %{field}\n"
        ));
    }

    /// Stores an owned value and drops the one that it replaces.
    pub(super) fn replace(&mut self, address: &Address, value: Value) -> Result<(), CodegenError> {
        if !self.needs_drop(&address.type_) {
            return self.store_address(address, &value);
        }
        if address.access.view {
            return Err(CodegenError::unsupported(format!(
                "assignment to a part of a borrowed {}",
                address.type_
            )));
        }
        let value = self.consume(value)?;
        let old = self.load_address(address)?;
        let slot = self.emit_stack_slot("replaced", &address.type_, &old.repr)?;
        self.store_address(address, &value)?;
        self.emit_drop(&Slot {
            ptr: slot,
            type_: address.type_.clone(),
        })
    }

    pub(super) fn emit_drop(&mut self, slot: &Slot) -> Result<(), CodegenError> {
        let glue = self.generator.drop_glue(&slot.type_)?;
        if glue != "null" {
            self.body
                .push_str(&format!("  call void {glue}(ptr {})\n", slot.ptr));
        }
        Ok(())
    }

    /// Drops the statement slots from `start` on. They are zeroed because a
    /// loop can skip the code that fills them on its next pass.
    pub(super) fn end_temps(&mut self, start: usize) -> Result<(), CodegenError> {
        let ended = self.temps.split_off(start);
        if self.terminated {
            return Ok(());
        }
        for slot in ended.iter().rev() {
            self.emit_drop(slot)?;
            self.body.push_str(&format!(
                "  store {} zeroinitializer, ptr {}\n",
                self.llvm_type(&slot.type_)?,
                slot.ptr
            ));
        }
        Ok(())
    }

    pub(super) fn end_scope(&mut self) -> Result<(), CodegenError> {
        let ended = self.scopes.pop().unwrap_or_default();
        if self.terminated {
            return Ok(());
        }
        for slot in ended.iter().rev() {
            self.emit_drop(slot)?;
        }
        Ok(())
    }

    /// Drops what a jump out of the current scopes and statements leaves.
    pub(super) fn emit_exit_drops(
        &mut self,
        scopes: usize,
        temps: usize,
    ) -> Result<(), CodegenError> {
        let mut slots = self.temps[temps..]
            .iter()
            .rev()
            .cloned()
            .collect::<Vec<_>>();
        for scope in self.scopes[scopes..].iter().rev() {
            slots.extend(scope.iter().rev().cloned());
        }
        for slot in &slots {
            self.emit_drop(slot)?;
        }
        Ok(())
    }
}
