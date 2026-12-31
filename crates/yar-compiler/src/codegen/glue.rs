//! Drop and clone functions for every type that owns memory.
//!
//! Dropping a zero value does nothing, so a move zeroes its source instead of
//! tracking which paths moved it.

use super::*;
use crate::checker::TYPE_TASK;

/// A closure environment and an interface table start with the drop function,
/// the clone function, and the size of the data.
pub(super) const GLUE_HEADER: &str = "ptr, ptr, i64";
pub(super) const GLUE_FIELDS: usize = 3;

impl Generator<'_> {
    /// The function that drops a value in place, or `null`.
    pub(super) fn drop_glue(&mut self, type_: &str) -> Result<String, CodegenError> {
        self.glue(Glue::Drop, type_)
    }

    /// The function that turns a bitwise copy into a second owner, or `null`.
    pub(super) fn clone_glue(&mut self, type_: &str) -> Result<String, CodegenError> {
        self.glue(Glue::Clone, type_)
    }

    fn glue(&mut self, kind: Glue, type_: &str) -> Result<String, CodegenError> {
        if !self.info.owns_memory(type_) {
            return Ok("null".to_string());
        }
        let key = (kind, type_.to_string());
        if let Some(name) = self.glue_names.get(&key) {
            return Ok(format!("@{name}"));
        }
        let name = format!("yar.{}.{}", kind.name(), self.glue_names.len());
        self.glue_names.insert(key, name.clone());
        let mut body = GlueBody::default();
        self.emit_glue_body(kind, type_, &mut body)?;
        self.glue_functions.push(format!(
            "; {} {type_}\ndefine internal void @{name}(ptr %value) {{\nentry:\n{}  ret void\n}}\n",
            kind.name(),
            body.text
        ));
        Ok(format!("@{name}"))
    }

    pub(super) fn env_type(&self, captures: &[CaptureInfo]) -> Result<String, CodegenError> {
        let mut type_ = format!("{{ {GLUE_HEADER}");
        for capture in captures {
            type_.push_str(", ");
            type_.push_str(&self.llvm_type(&capture.type_)?);
        }
        type_.push_str(" }");
        Ok(type_)
    }

    /// Drop and clone functions for the environment of a closure.
    pub(super) fn env_glue(
        &mut self,
        captures: &[CaptureInfo],
    ) -> Result<(String, String), CodegenError> {
        let env_type = self.env_type(captures)?;
        let mut names = Vec::new();
        for kind in [Glue::Drop, Glue::Clone] {
            let mut body = GlueBody::default();
            for (index, capture) in captures.iter().enumerate() {
                let place = format!("{env_type}, ptr %value, i32 0, i32 {}", index + GLUE_FIELDS);
                self.emit_part_glue(kind, &capture.type_, &place, &mut body)?;
            }
            let name = format!("yar.env.{}.{}", kind.name(), self.glue_functions.len());
            self.glue_functions.push(format!(
                "define internal void @{name}(ptr %value) {{\nentry:\n{}  ret void\n}}\n",
                body.text
            ));
            names.push(format!("@{name}"));
        }
        let clone = names.pop().unwrap_or_default();
        Ok((names.pop().unwrap_or_default(), clone))
    }

    fn emit_glue_body(
        &mut self,
        kind: Glue,
        type_: &str,
        body: &mut GlueBody,
    ) -> Result<(), CodegenError> {
        if let Some(inner) = type_.strip_prefix('!') {
            let result = result_type_name(inner);
            return self.emit_part_glue(
                kind,
                inner,
                &format!("{result}, ptr %value, i32 0, i32 2"),
                body,
            );
        }
        if type_ == "str" || parse_chan_type(type_).is_some() {
            body.line("%data = load ptr, ptr %value");
            body.line(match (kind, type_) {
                (Glue::Clone, _) => "call void @yar_retain(ptr %data)",
                (Glue::Drop, "str") => "call void @yar_str_release(ptr %data)",
                (Glue::Drop, _) => "call void @yar_chan_release(ptr %data)",
            });
            return Ok(());
        }
        if type_ == TYPE_TASK {
            match kind {
                Glue::Drop => {
                    body.line("%data = load ptr, ptr %value");
                    body.line("call void @yar_task_release(ptr %data)");
                }
                // Only the original value owns the task.
                Glue::Clone => body.line("store ptr null, ptr %value"),
            }
            return Ok(());
        }
        if let Some(element) = parse_slice_type(type_) {
            return self.emit_slice_glue(kind, &element, body);
        }
        if let Some(element) = parse_pointer_type(type_) {
            let glue = self.glue(kind, &element)?;
            let size = self.type_size(&element)?;
            body.line("%data = load ptr, ptr %value");
            match kind {
                Glue::Drop => {
                    body.line(&format!(
                        "call void @yar_box_drop(ptr %data, i64 1, i64 {size}, ptr {glue})"
                    ));
                }
                Glue::Clone => {
                    body.line(&format!(
                        "%copy = call ptr @yar_box_clone(ptr %data, i64 1, i64 {size}, ptr {glue})"
                    ));
                    body.line("store ptr %copy, ptr %value");
                }
            }
            return Ok(());
        }
        if parse_map_type(type_).is_some() {
            body.line("%data = load ptr, ptr %value");
            match kind {
                Glue::Drop => body.line("call void @yar_map_free(ptr %data)"),
                Glue::Clone => {
                    body.line("%copy = call ptr @yar_map_clone(ptr %data)");
                    body.line("store ptr %copy, ptr %value");
                }
            }
            return Ok(());
        }
        if parse_function_type(type_).is_some() {
            body.line("%env.ptr = getelementptr inbounds %yar.closure, ptr %value, i32 0, i32 1");
            emit_erased_glue(kind, "%env.ptr", "%env.ptr", body);
            return Ok(());
        }
        if self.info.interfaces.contains_key(type_) {
            body.line("%table.ptr = getelementptr inbounds %yar.iface, ptr %value, i32 0, i32 1");
            emit_erased_glue(kind, "%value", "%table.ptr", body);
            return Ok(());
        }
        if let Some((len, element)) = parse_array_type(type_) {
            let glue = self.glue(kind, &element)?;
            let element = self.llvm_type(&element)?;
            emit_element_loop("%value", &len.to_string(), &element, &glue, body);
            return Ok(());
        }
        if let Some(info) = self.info.structs.get(type_).cloned() {
            let struct_type = struct_type_name(type_);
            for (index, field) in info.fields.iter().enumerate() {
                self.emit_part_glue(
                    kind,
                    &field.type_,
                    &format!("{struct_type}, ptr %value, i32 0, i32 {index}"),
                    body,
                )?;
            }
            return Ok(());
        }
        if let Some(info) = self.info.enums.get(type_).cloned() {
            return self.emit_enum_glue(kind, type_, &info, body);
        }
        Err(CodegenError::unsupported(format!("ownership of {type_:?}")))
    }

    fn emit_part_glue(
        &mut self,
        kind: Glue,
        type_: &str,
        place: &str,
        body: &mut GlueBody,
    ) -> Result<(), CodegenError> {
        let glue = self.glue(kind, type_)?;
        if glue != "null" {
            let part = body.temp();
            body.line(&format!("{part} = getelementptr inbounds {place}"));
            body.line(&format!("call void {glue}(ptr {part})"));
        }
        Ok(())
    }

    fn emit_slice_glue(
        &mut self,
        kind: Glue,
        element: &str,
        body: &mut GlueBody,
    ) -> Result<(), CodegenError> {
        let glue = self.glue(kind, element)?;
        // A task group without results gives a `[]void`.
        let size = if element == "void" {
            0
        } else {
            self.type_size(element)?
        };
        body.line("%data = load ptr, ptr %value");
        body.line("%len.ptr = getelementptr inbounds %yar.slice, ptr %value, i32 0, i32 1");
        body.line("%len32 = load i32, ptr %len.ptr");
        body.line("%len = sext i32 %len32 to i64");
        match kind {
            Glue::Drop => {
                body.line(&format!(
                    "call void @yar_box_drop(ptr %data, i64 %len, i64 {size}, ptr {glue})"
                ));
            }
            Glue::Clone => {
                body.line(&format!(
                    "%copy = call ptr @yar_box_clone(ptr %data, i64 %len, i64 {size}, ptr {glue})"
                ));
                body.line("store ptr %copy, ptr %value");
                body.line("%cap.ptr = getelementptr inbounds %yar.slice, ptr %value, i32 0, i32 2");
                body.line("store i32 %len32, ptr %cap.ptr");
            }
        }
        Ok(())
    }

    fn emit_enum_glue(
        &mut self,
        kind: Glue,
        type_: &str,
        info: &EnumInfo,
        body: &mut GlueBody,
    ) -> Result<(), CodegenError> {
        let mut cases = Vec::new();
        for case in &info.cases {
            if case.payload_type.is_empty() {
                continue;
            }
            let glue = self.glue(kind, &case.payload_type)?;
            if glue != "null" {
                cases.push((case.tag, glue));
            }
        }
        body.line("%tag = load i32, ptr %value");
        body.line(&format!(
            "%payload = getelementptr inbounds {}, ptr %value, i32 0, i32 1",
            struct_type_name(type_)
        ));
        body.line("switch i32 %tag, label %done [");
        for (tag, _) in &cases {
            body.line(&format!("  i32 {tag}, label %case.{tag}"));
        }
        body.line("]");
        for (tag, glue) in &cases {
            body.label(&format!("case.{tag}"));
            body.line(&format!("call void {glue}(ptr %payload)"));
            body.line("br label %done");
        }
        body.label("done");
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Glue {
    Drop,
    Clone,
}

impl Glue {
    fn name(self) -> &'static str {
        match self {
            Glue::Drop => "drop",
            Glue::Clone => "clone",
        }
    }
}

#[derive(Default)]
struct GlueBody {
    text: String,
    temps: usize,
}

impl GlueBody {
    fn line(&mut self, line: &str) {
        self.text.push_str("  ");
        self.text.push_str(line);
        self.text.push('\n');
    }

    fn label(&mut self, label: &str) {
        self.text.push_str(label);
        self.text.push_str(":\n");
    }

    fn temp(&mut self) -> String {
        self.temps += 1;
        format!("%part.{}", self.temps)
    }
}

/// Runs glue on data whose type only its table or environment knows. `header`
/// holds a pointer to that table; it is null for an empty value.
fn emit_erased_glue(kind: Glue, data: &str, header: &str, body: &mut GlueBody) {
    body.line(&format!("%header = load ptr, ptr {header}"));
    body.line("%empty = icmp eq ptr %header, null");
    body.line("br i1 %empty, label %done, label %present");
    body.label("present");
    body.line(&format!("%data = load ptr, ptr {data}"));
    match kind {
        Glue::Drop => {
            body.line("%glue = load ptr, ptr %header");
            body.line("call void @yar_box_drop(ptr %data, i64 1, i64 0, ptr %glue)");
        }
        Glue::Clone => {
            for (name, index) in [("glue", 1), ("size", 2)] {
                body.line(&format!(
                    "%{name}.ptr = getelementptr inbounds {{ {GLUE_HEADER} }}, ptr %header, i32 0, i32 {index}"
                ));
            }
            body.line("%glue = load ptr, ptr %glue.ptr");
            body.line("%size = load i64, ptr %size.ptr");
            body.line("%copy = call ptr @yar_box_clone(ptr %data, i64 1, i64 %size, ptr %glue)");
            body.line(&format!("store ptr %copy, ptr {data}"));
        }
    }
    body.line("br label %done");
    body.label("done");
}

fn emit_element_loop(data: &str, len: &str, element: &str, glue: &str, body: &mut GlueBody) {
    body.line("%index.slot = alloca i64");
    body.line("store i64 0, ptr %index.slot");
    body.line("br label %each.cond");
    body.label("each.cond");
    body.line("%index = load i64, ptr %index.slot");
    body.line(&format!("%more = icmp slt i64 %index, {len}"));
    body.line("br i1 %more, label %each.body, label %each.end");
    body.label("each.body");
    body.line(&format!(
        "%element = getelementptr {element}, ptr {data}, i64 %index"
    ));
    body.line(&format!("call void {glue}(ptr %element)"));
    body.line("%next = add i64 %index, 1");
    body.line("store i64 %next, ptr %index.slot");
    body.line("br label %each.cond");
    body.label("each.end");
}
