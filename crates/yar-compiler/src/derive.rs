//! Source generation for `@derive(json)`, `@derive(cli)`, and
//! `@derive(sql)`.
//!
//! Derived code is ordinary Yar source that the parser reads back, so it obeys
//! the same rules as code that a user writes.

use std::fmt::Write;

use crate::ast::{StructDecl, TypeRef, TypeRefKind};

#[derive(Clone, Copy)]
pub(crate) enum Derive {
    Json,
    Cli,
    Sql,
    Http,
}

impl Derive {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "json" => Some(Self::Json),
            "cli" => Some(Self::Cli),
            "sql" => Some(Self::Sql),
            "http" => Some(Self::Http),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Cli => "cli",
            Self::Sql => "sql",
            Self::Http => "http",
        }
    }
}

pub(crate) struct Unsupported<'a> {
    pub field: &'a str,
    pub type_ref: &'a TypeRef,
    pub reason: &'static str,
}

/// Generates `fn (value T) to_json() json.Value` and
/// `fn t_from_json(derived_input json.Value) !T`. No line may start with `(` or `[`:
/// every generated token gets the position of the derive attribute.
pub(crate) fn json(decl: &StructDecl) -> Result<String, Unsupported<'_>> {
    let name = &decl.name;
    let visibility = if decl.exported { "pub " } else { "" };
    let mut generator = Generator::default();
    let mut members = String::new();
    let mut fields = String::new();
    let mut encode = String::new();
    let mut decode = String::new();
    for field in &decl.fields {
        let unsupported = || Unsupported {
            field: &field.name,
            type_ref: &field.type_ref,
            reason: "",
        };
        let encoded = generator
            .encode(
                &field.type_ref,
                &format!("value.{}", field.name),
                &mut encode,
            )
            .ok_or_else(unsupported)?;
        let _ = write!(
            members,
            "json.Member{{name: \"{}\", value: {encoded}}}, ",
            field.name
        );
        let lookup = if field.type_ref.kind == TypeRefKind::Pointer {
            "get_optional"
        } else {
            "get"
        };
        let input = generator.local();
        let _ = writeln!(
            decode,
            "{input} := json.{lookup}(derived_input, \"{}\")?",
            field.name
        );
        let decoded = generator
            .decode(&field.type_ref, &input, &mut decode)
            .ok_or_else(unsupported)?;
        let result = generator.local();
        let _ = writeln!(decode, "{result} := {decoded}");
        let _ = write!(fields, "{}: {result}, ", field.name);
    }
    if decl.fields.is_empty() {
        let _ = writeln!(
            decode,
            "{} := json.as_object(derived_input)?",
            generator.local()
        );
    }
    Ok(format!(
        "{visibility}fn (value {name}) to_json() json.Value {{\n{encode}\
         return json.Value.Object([]json.Member{{{members}}})\n}}\n\
         {visibility}fn {}(derived_input json.Value) !{name} {{\n{decode}\
         return {name}{{{fields}}}\n}}\n",
        from_json_name(name)
    ))
}

/// Generates `fn t_from_args(derived_input *cli.Args) !T`. `comment` gives the
/// comment above a line of the source.
pub(crate) fn cli<'a>(
    decl: &'a StructDecl,
    comment: impl Fn(usize) -> String,
) -> Result<String, Unsupported<'a>> {
    let name = &decl.name;
    let visibility = if decl.exported { "pub " } else { "" };
    let mut describe = format!(
        "derived_input.describe({})\n",
        string_literal(&comment(decl.struct_pos.line))
    );
    let mut decode = String::new();
    let mut fields = String::new();
    let mut has_rest = false;
    for (index, field) in decl.fields.iter().enumerate() {
        let unsupported = |reason| Unsupported {
            field: &field.name,
            type_ref: &field.type_ref,
            reason,
        };
        let shape = match field.type_ref.kind {
            TypeRefKind::Named if field.type_ref.name == "bool" => "flag",
            TypeRefKind::Named => "argument",
            TypeRefKind::Pointer => "option",
            TypeRefKind::Slice => "rest",
            _ => return Err(unsupported("")),
        };
        let value = field.type_ref.elem.as_deref().unwrap_or(&field.type_ref);
        let kind = value.name.as_str();
        if value.kind != TypeRefKind::Named
            || !(matches!(kind, "str" | "i32" | "i64") || shape == "flag")
        {
            return Err(unsupported(""));
        }
        if matches!(shape, "flag" | "option") && field.name == "help" {
            return Err(unsupported("; --help is built in"));
        }
        if matches!(shape, "argument" | "rest") && has_rest {
            return Err(unsupported(
                "; no argument can follow a slice, which takes all that are left",
            ));
        }
        has_rest |= shape == "rest";

        let (field_name, local) = (&field.name, format!("derived_{index}"));
        let help = string_literal(&comment(field.name_pos.line));
        let _ = match shape {
            "flag" => writeln!(describe, "derived_input.flag(\"{field_name}\", {help})"),
            _ => writeln!(
                describe,
                "derived_input.{shape}(\"{field_name}\", \"{kind}\", {help})"
            ),
        };
        let _ = match shape {
            "flag" => writeln!(decode, "{local} := derived_input.has(\"{field_name}\")"),
            "argument" => writeln!(
                decode,
                "{local} := derived_input.as_{kind}(\"{field_name}\", 0)?"
            ),
            "option" => writeln!(
                decode,
                "var {local} *{kind} = nil\n\
                 if derived_input.has(\"{field_name}\") {{\n\
                 {local}_value := derived_input.as_{kind}(\"{field_name}\", 0)?\n\
                 {local} = &{local}_value\n}}"
            ),
            _ => writeln!(
                decode,
                "{local} := []{kind}{{}}\n\
                 for {local}_index := 0; {local}_index < derived_input.count(\"{field_name}\"); {local}_index += 1 {{\n\
                 {local} = append({local}, derived_input.as_{kind}(\"{field_name}\", {local}_index)?)\n}}"
            ),
        };
        let _ = write!(fields, "{field_name}: {local}, ");
    }
    Ok(format!(
        "{visibility}fn {}_from_args(derived_input *cli.Args) !{name} {{\n{describe}\
         derived_input.parse()?\n{decode}\
         return {name}{{{fields}}}\n}}\n",
        snake_case(name)
    ))
}

/// Generates `fn t_from_row(derived_input sql.Row) !T`.
pub(crate) fn sql(decl: &StructDecl) -> Result<String, Unsupported<'_>> {
    let name = &decl.name;
    let visibility = if decl.exported { "pub " } else { "" };
    let mut decode = String::new();
    let mut fields = String::new();
    for (index, field) in decl.fields.iter().enumerate() {
        let is_optional = field.type_ref.kind == TypeRefKind::Pointer;
        let value = match &field.type_ref.elem {
            Some(elem) if is_optional => elem,
            _ => &field.type_ref,
        };
        let kind = value.name.as_str();
        if value.kind != TypeRefKind::Named || !matches!(kind, "bool" | "i32" | "i64" | "str") {
            return Err(Unsupported {
                field: &field.name,
                type_ref: &field.type_ref,
                reason: "",
            });
        }
        let (field_name, local) = (&field.name, format!("derived_{index}"));
        let _ = if is_optional {
            writeln!(
                decode,
                "var {local} *{kind} = nil\n\
                 if !derived_input.is_null(\"{field_name}\")? {{\n\
                 {local}_value := derived_input.as_{kind}(\"{field_name}\")?\n\
                 {local} = &{local}_value\n}}"
            )
        } else {
            writeln!(
                decode,
                "{local} := derived_input.as_{kind}(\"{field_name}\")?"
            )
        };
        let _ = write!(fields, "{field_name}: {local}, ");
    }
    Ok(format!(
        "{visibility}fn {}_from_row(derived_input sql.Row) !{name} {{\n{decode}\
         return {name}{{{fields}}}\n}}\n",
        snake_case(name)
    ))
}

fn string_literal(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '"' | '\\' | '$' => out.extend(['\\', ch]),
            _ => out.push(ch),
        }
    }
    out + "\""
}

/// Joins the comment lines directly above a declaration. `lines` starts at the
/// line above it and goes up.
pub(crate) fn comment_above(lines: impl Iterator<Item = impl AsRef<str>>) -> String {
    let mut comments = Vec::new();
    for line in lines {
        let line = line.as_ref().trim_start();
        if let Some(comment) = line.strip_prefix("//") {
            comments.push(comment.strip_prefix(' ').unwrap_or(comment).to_string());
        } else if !line.starts_with('@') {
            break;
        }
    }
    comments.reverse();
    comments.join("\n")
}

#[derive(Default)]
pub(crate) struct Generator {
    locals: usize,
}

impl Generator {
    fn local(&mut self) -> String {
        self.locals += 1;
        format!("derived_{}", self.locals)
    }

    /// Appends the statements that encode `expr` and returns the encoded value.
    pub(crate) fn encode(
        &mut self,
        type_ref: &TypeRef,
        expr: &str,
        out: &mut String,
    ) -> Option<String> {
        match type_ref.kind {
            TypeRefKind::Named if type_ref.type_args.is_empty() => {
                Some(match type_ref.name.as_str() {
                    "bool" => format!("json.Value.Bool({expr})"),
                    "i32" => format!("json.int(i32_to_i64({expr}))"),
                    "i64" => format!("json.int({expr})"),
                    "str" => format!("json.Value.String({expr})"),
                    "void" | "noreturn" | "error" => return None,
                    _ => format!("{expr}.to_json()"),
                })
            }
            TypeRefKind::Slice => {
                let (items, index) = (self.local(), self.local());
                let _ = writeln!(out, "{items} := []json.Value{{}}");
                let _ = writeln!(
                    out,
                    "for {index} := 0; {index} < len({expr}); {index} += 1 {{"
                );
                let item =
                    self.encode(type_ref.elem.as_deref()?, &format!("{expr}[{index}]"), out)?;
                let _ = writeln!(out, "{items} = append({items}, {item})\n}}");
                Some(format!("json.Value.Array({items})"))
            }
            TypeRefKind::Map if is_str(type_ref.key.as_deref()?) => {
                let (members, names, index, item) =
                    (self.local(), self.local(), self.local(), self.local());
                let _ = writeln!(out, "{members} := []json.Member{{}}");
                let _ = writeln!(out, "{names} := keys({expr})");
                let _ = writeln!(
                    out,
                    "for {index} := 0; {index} < len({names}); {index} += 1 {{"
                );
                let _ = writeln!(
                    out,
                    "{item} := {expr}[{names}[{index}]] or |err| {{ continue }}"
                );
                let encoded = self.encode(type_ref.value.as_deref()?, &item, out)?;
                let _ = writeln!(
                    out,
                    "{members} = append({members}, json.Member{{name: {names}[{index}], value: {encoded}}})\n}}"
                );
                Some(format!("json.Value.Object({members})"))
            }
            TypeRefKind::Pointer => {
                let (result, target) = (self.local(), self.local());
                let _ = writeln!(out, "var {result} json.Value = json.Value.Null");
                let _ = writeln!(out, "if {expr} != nil {{\n{target} := *{expr}");
                let encoded = self.encode(type_ref.elem.as_deref()?, &target, out)?;
                let _ = writeln!(out, "{result} = {encoded}\n}}");
                Some(result)
            }
            _ => None,
        }
    }

    /// Appends the statements that decode the `json.Value` in `input` and
    /// returns the decoded value.
    pub(crate) fn decode(
        &mut self,
        type_ref: &TypeRef,
        input: &str,
        out: &mut String,
    ) -> Option<String> {
        match type_ref.kind {
            TypeRefKind::Named if type_ref.type_args.is_empty() => {
                Some(match type_ref.name.as_str() {
                    name @ ("bool" | "i32" | "i64" | "str") => {
                        format!("json.as_{name}({input})?")
                    }
                    "void" | "noreturn" | "error" => return None,
                    name => match name.rsplit_once('.') {
                        Some((package, name)) => {
                            format!("{package}.{}({input})?", from_json_name(name))
                        }
                        None => format!("{}({input})?", from_json_name(name)),
                    },
                })
            }
            TypeRefKind::Slice => {
                let elem = type_ref.elem.as_deref()?;
                let (raw, items, index) = (self.local(), self.local(), self.local());
                let _ = writeln!(out, "{raw} := json.as_array({input})?");
                let _ = writeln!(out, "{items} := []{elem}{{}}");
                let _ = writeln!(
                    out,
                    "for {index} := 0; {index} < len({raw}); {index} += 1 {{"
                );
                let item = self.decode(elem, &format!("{raw}[{index}]"), out)?;
                let _ = writeln!(out, "{items} = append({items}, {item})\n}}");
                Some(items)
            }
            TypeRefKind::Map if is_str(type_ref.key.as_deref()?) => {
                let value = type_ref.value.as_deref()?;
                let (raw, entries, index) = (self.local(), self.local(), self.local());
                let _ = writeln!(out, "{raw} := json.as_object({input})?");
                let _ = writeln!(out, "{entries} := map[str]{value}{{}}");
                let _ = writeln!(
                    out,
                    "for {index} := 0; {index} < len({raw}); {index} += 1 {{"
                );
                let item = self.decode(value, &format!("{raw}[{index}].value"), out)?;
                let _ = writeln!(out, "{entries}[{raw}[{index}].name] = {item}\n}}");
                Some(entries)
            }
            TypeRefKind::Pointer => {
                let elem = type_ref.elem.as_deref()?;
                let (result, target) = (self.local(), self.local());
                let _ = writeln!(out, "var {result} *{elem} = nil");
                let _ = writeln!(out, "if !json.is_null({input}) {{");
                let decoded = self.decode(elem, input, out)?;
                let _ = writeln!(out, "{target} := {decoded}\n{result} = &{target}\n}}");
                Some(result)
            }
            _ => None,
        }
    }
}

fn is_str(type_ref: &TypeRef) -> bool {
    type_ref.kind == TypeRefKind::Named && type_ref.name == "str"
}

/// `HttpRoute` becomes `http_route_from_json`.
pub(crate) fn from_json_name(name: &str) -> String {
    snake_case(name) + "_from_json"
}

pub(crate) fn snake_case(name: &str) -> String {
    let chars = name.chars().collect::<Vec<_>>();
    let mut out = String::new();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_uppercase() && index > 0 {
            let after_lower = !chars[index - 1].is_uppercase() && chars[index - 1] != '_';
            let before_lower = chars.get(index + 1).is_some_and(|next| next.is_lowercase());
            if after_lower || (before_lower && chars[index - 1].is_uppercase()) {
                out.push('_');
            }
        }
        out.extend(ch.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::from_json_name;

    #[test]
    fn names_decoders_in_snake_case() {
        for (name, want) in [
            ("Todo", "todo_from_json"),
            ("HttpRoute", "http_route_from_json"),
            ("HTTPServer", "http_server_from_json"),
            ("V2Item", "v2_item_from_json"),
        ] {
            assert_eq!(from_json_name(name), want);
        }
    }
}
