//! Source generation for `@derive(http)` on an interface: a function that serves
//! requests with any implementation, and a client that is an implementation.
//! The rules for requests are in `stdlib/packages/http/api.yar`.

use std::fmt::Write;

use crate::{
    ast::{InterfaceDecl, InterfaceMethodDecl, Param, TypeRef, TypeRefKind},
    derive::{Generator, snake_case},
    token::Position,
};

/// `@get("/todos/{id}")` before a method.
pub(crate) struct Route {
    pub pos: Position,
    pub verb: String,
    pub pattern: String,
}

/// `@status(404, error.NotFound)` before the interface.
pub(crate) struct Status {
    pub pos: Position,
    pub code: String,
    pub error: String,
}

type Diagnostic = (Position, String);

enum Segment<'a> {
    Literal(&'a str),
    Param(&'a str),
    Rest(&'a str),
}

enum Source<'a> {
    Path,
    Query { kind: &'a str, optional: bool },
    Body,
}

/// Generates `fn api_serve(derived_api Api, derived_request http.Request) !http.Response`,
/// `struct ApiClient`, and `fn api_client(derived_client http.Client) ApiClient`.
/// `routes` has one entry for each method.
pub(crate) fn http(
    decl: &InterfaceDecl,
    routes: &[Option<Route>],
    statuses: &[Status],
) -> Result<String, Diagnostic> {
    let mut endpoints = Vec::<(&str, Vec<Segment>)>::new();
    for (method, route) in decl.methods.iter().zip(routes) {
        let Some(route) = route else {
            return Err((
                method.name_pos.clone(),
                format!(
                    "@derive(http) needs a route for method {:?}, such as @get(\"/{}\")",
                    method.name, method.name
                ),
            ));
        };
        let segments =
            parse_pattern(&route.pattern).map_err(|message| (route.pos.clone(), message))?;
        if endpoints
            .iter()
            .any(|(verb, other)| *verb == route.verb && same_shape(other, &segments))
        {
            return Err((
                route.pos.clone(),
                format!(
                    "@{}({:?}) matches the same requests as an earlier route",
                    route.verb, route.pattern
                ),
            ));
        }
        endpoints.push((&route.verb, segments));
    }
    let failures = Failures::new(statuses)?;

    let name = &decl.name;
    let visibility = if decl.exported { "pub " } else { "" };
    let prefix = snake_case(name);
    let mut serve = String::new();
    let mut client = String::new();
    let mut bodies = String::new();
    let mut list = String::new();
    for (index, (method, (verb, segments))) in decl.methods.iter().zip(&endpoints).enumerate() {
        let verb = verb.to_uppercase();
        let pattern = routes[index].as_ref().map_or("", |route| &route.pattern);
        let _ = write!(list, "\"{verb} {pattern}\", ");
        let sources = sources(method, &verb, segments)?;
        serve_method(&mut serve, &mut bodies, &prefix, index, method, &sources)?;
        client_method(&mut client, decl, method, &verb, segments, &sources)?;
    }
    Ok(format!(
        "{visibility}fn {prefix}_serve(derived_api {name}, derived_request http.Request) !http.Response {{\n\
         derived_call := derived_request.call([]str{{{list}}})?\n\
         {serve}return derived_call.response()\n}}\n\
         fn {prefix}_failure(derived_error error) !http.Response {{\n{}return derived_error\n}}\n\
         {bodies}\
         {visibility}struct {name}Client {{\nclient http.Client\n}}\n\
         {visibility}fn {prefix}_client(move derived_client http.Client) {name}Client {{\n\
         return {name}Client{{client: derived_client}}\n}}\n\
         fn {prefix}_error(derived_response http.Response) error {{\n\
         derived_name := derived_response.failure()\n{}\
         return http.call_error(derived_response)\n}}\n\
         {client}",
        failures.serve, failures.client
    ))
}

struct Failures {
    serve: String,
    client: String,
}

impl Failures {
    fn new(statuses: &[Status]) -> Result<Self, Diagnostic> {
        let (mut serve, mut client) = (String::new(), String::new());
        for (index, Status { pos, code, error }) in statuses.iter().enumerate() {
            if !code
                .parse()
                .is_ok_and(|code: u16| (400..=599).contains(&code))
            {
                return Err((
                    pos.clone(),
                    format!("@status needs a code from 400 to 599, but has {code}"),
                ));
            }
            if statuses[..index].iter().any(|other| other.error == *error) {
                return Err((pos.clone(), format!("{error} already has a status")));
            }
            let name = error.strip_prefix("error.").unwrap_or(error);
            let _ = writeln!(
                serve,
                "if derived_error == {error} {{\nreturn http.failure({code}, \"{name}\")\n}}"
            );
            let _ = writeln!(
                client,
                "if derived_response.status() == {code} && derived_name == \"{name}\" {{\nreturn {error}\n}}"
            );
        }
        Ok(Self { serve, client })
    }
}

fn sources<'a>(
    method: &'a InterfaceMethodDecl,
    verb: &str,
    segments: &[Segment],
) -> Result<Vec<Source<'a>>, Diagnostic> {
    if !method.return_is_bang {
        return Err((
            method.return_type.pos.clone(),
            format!(
                "@derive(http) needs an error result for method {:?}: a call can fail, so use !{}",
                method.name, method.return_type
            ),
        ));
    }
    let mut sources = Vec::new();
    for param in &method.params {
        let in_path = segments.iter().find_map(|segment| match segment {
            Segment::Param(name) if *name == param.name => Some(false),
            Segment::Rest(name) if *name == param.name => Some(true),
            _ => None,
        });
        let kind = scalar(&param.type_ref);
        let source = if let Some(rest) = in_path {
            if !matches!(kind, Some("str")) && (rest || !matches!(kind, Some("i32" | "i64"))) {
                return Err(unsupported(param, "; a path has text and integers"));
            }
            Source::Path
        } else if let Some(kind) = kind {
            Source::Query {
                kind,
                optional: false,
            }
        } else if param.type_ref.kind == TypeRefKind::Pointer
            && let Some(kind) = param.type_ref.elem.as_deref().and_then(scalar)
        {
            Source::Query {
                kind,
                optional: true,
            }
        } else if matches!(verb, "GET" | "DELETE") {
            return Err(unsupported(
                param,
                &format!("; a {verb} request has no body"),
            ));
        } else if sources.iter().any(|source| matches!(source, Source::Body)) {
            return Err(unsupported(param, "; a request has only one body"));
        } else {
            Source::Body
        };
        sources.push(source);
    }
    for segment in segments {
        if let Segment::Param(name) | Segment::Rest(name) = segment
            && !method.params.iter().any(|param| param.name == *name)
        {
            return Err((
                method.name_pos.clone(),
                format!(
                    "the route of method {:?} has {{{name}}}, but the method has no parameter {name:?}",
                    method.name
                ),
            ));
        }
    }
    Ok(sources)
}

fn serve_method(
    out: &mut String,
    bodies: &mut String,
    prefix: &str,
    index: usize,
    method: &InterfaceMethodDecl,
    sources: &[Source],
) -> Result<(), Diagnostic> {
    let _ = writeln!(out, "if derived_call.index() == {index} {{");
    let mut args = String::new();
    for (position, (param, source)) in method.params.iter().zip(sources).enumerate() {
        let (name, local) = (&param.name, format!("derived_p{position}"));
        let bad_input = format!("or |err| {{\nreturn http.bad_input(\"{name}\")\n}}");
        let _ = match source {
            Source::Path => writeln!(
                out,
                "{local} := derived_call.path_{}(\"{name}\") {bad_input}",
                param.type_ref.name
            ),
            Source::Query {
                kind,
                optional: false,
            } => writeln!(
                out,
                "{local} := derived_call.query_{kind}(\"{name}\") {bad_input}"
            ),
            Source::Query {
                kind,
                optional: true,
            } => writeln!(
                out,
                "var {local} *{kind} = nil\n\
                 if derived_call.has_query(\"{name}\") {{\n\
                 {local}_value := derived_call.query_{kind}(\"{name}\") {bad_input}\n\
                 {local} = &{local}_value\n}}"
            ),
            Source::Body => {
                let function = format!("{prefix}_{}_body", snake_case(&method.name));
                let mut decode = String::new();
                let value = Generator::default()
                    .decode(&param.type_ref, "derived_input", &mut decode)
                    .ok_or_else(|| unsupported(param, ""))?;
                let _ = write!(
                    bodies,
                    "fn {function}(derived_call http.Call) !{} {{\n\
                     derived_input := derived_call.json_body()?\n{decode}\
                     return {value}\n}}\n",
                    param.type_ref
                );
                writeln!(
                    out,
                    "{local} := {function}(derived_call) or |err| {{\nreturn http.bad_body(err)\n}}"
                )
            }
        };
        let _ = write!(args, "{local}, ");
    }
    let args = args.trim_end_matches(", ");
    let failure = format!("or |err| {{\nreturn {prefix}_failure(err)\n}}");
    if is_void(&method.return_type) {
        let _ = writeln!(
            out,
            "derived_api.{}({args}) {failure}\nreturn http.response(204, \"\")\n}}",
            method.name
        );
        return Ok(());
    }
    let _ = writeln!(
        out,
        "derived_result := derived_api.{}({args}) {failure}",
        method.name
    );
    let value = Generator::default()
        .encode(&method.return_type, "derived_result", out)
        .ok_or_else(|| unsupported_result(method))?;
    let _ = writeln!(out, "return http.json(200, json.encode({value})?)\n}}");
    Ok(())
}

fn client_method(
    out: &mut String,
    decl: &InterfaceDecl,
    method: &InterfaceMethodDecl,
    verb: &str,
    segments: &[Segment],
    sources: &[Source],
) -> Result<(), Diagnostic> {
    let (name, prefix) = (&decl.name, snake_case(&decl.name));
    let visibility = if decl.exported { "pub " } else { "" };
    let mut params = String::new();
    for (position, param) in method.params.iter().enumerate() {
        let moved = if param.moved { "move " } else { "" };
        let _ = write!(params, "{moved}derived_p{position} {}, ", param.type_ref);
    }
    let _ = writeln!(
        out,
        "{visibility}fn (derived_client {name}Client) {}({}) !{} {{\nderived_target := \"\"",
        method.name,
        params.trim_end_matches(", "),
        method.return_type
    );
    for segment in segments {
        let (function, param) = match segment {
            Segment::Literal(text) => {
                let _ = writeln!(out, "derived_target += \"/{text}\"");
                continue;
            }
            Segment::Param(param) => ("path_segment", param),
            Segment::Rest(param) => ("path_rest", param),
        };
        let position = method.params.iter().position(|other| other.name == *param);
        let _ = writeln!(
            out,
            "derived_target += \"/\" + http.{function}(\"${{derived_p{}}}\")?",
            position.unwrap_or_default()
        );
    }
    let mut body = "\"\"".to_string();
    for (position, (param, source)) in method.params.iter().zip(sources).enumerate() {
        let (field, local) = (&param.name, format!("derived_p{position}"));
        match source {
            Source::Path => {}
            Source::Query {
                optional: false, ..
            } => {
                let _ = writeln!(
                    out,
                    "derived_target = http.with_query(derived_target, \"{field}\", \"${{{local}}}\")"
                );
            }
            Source::Query { optional: true, .. } => {
                let _ = writeln!(
                    out,
                    "if {local} != nil {{\n{local}_value := *{local}\n\
                     derived_target = http.with_query(derived_target, \"{field}\", \"${{{local}_value}}\")\n}}"
                );
            }
            Source::Body => {
                let value = Generator::default()
                    .encode(&param.type_ref, &local, out)
                    .ok_or_else(|| unsupported(param, ""))?;
                body = format!("json.encode({value})?");
            }
        }
    }
    let status = if is_void(&method.return_type) {
        204
    } else {
        200
    };
    let _ = writeln!(
        out,
        "derived_response := derived_client.client.call(\"{verb}\", derived_target, {body})?\n\
         if derived_response.status() != {status} {{\n\
         return {prefix}_error(derived_response)\n}}"
    );
    if is_void(&method.return_type) {
        let _ = writeln!(out, "return\n}}");
        return Ok(());
    }
    let _ = writeln!(out, "derived_input := json.parse(derived_response.body())?");
    let value = Generator::default()
        .decode(&method.return_type, "derived_input", out)
        .ok_or_else(|| unsupported_result(method))?;
    let _ = writeln!(out, "return {value}\n}}");
    Ok(())
}

fn scalar(type_ref: &TypeRef) -> Option<&str> {
    let name = type_ref.name.as_str();
    (type_ref.kind == TypeRefKind::Named && matches!(name, "bool" | "i32" | "i64" | "str"))
        .then_some(name)
}

fn is_void(type_ref: &TypeRef) -> bool {
    type_ref.kind == TypeRefKind::Named && type_ref.name == "void"
}

fn unsupported(param: &Param, reason: &str) -> Diagnostic {
    (
        param.type_ref.pos.clone(),
        format!(
            "@derive(http) does not support parameter {:?} of type {}{reason}",
            param.name, param.type_ref
        ),
    )
}

fn unsupported_result(method: &InterfaceMethodDecl) -> Diagnostic {
    (
        method.return_type.pos.clone(),
        format!(
            "@derive(http) does not support result type {} of method {:?}",
            method.return_type, method.name
        ),
    )
}

/// Applies the rules of `parse_pattern` in `stdlib/packages/http/router.yar`, so
/// that a wrong pattern is a compile-time error.
fn parse_pattern(pattern: &str) -> Result<Vec<Segment<'_>>, String> {
    let invalid = |reason: &str| format!("route {pattern:?} {reason}");
    let path = pattern
        .strip_prefix('/')
        .ok_or_else(|| invalid("must start with \"/\""))?;
    let count = path.split('/').count();
    let mut names = Vec::new();
    let mut segments = Vec::new();
    for (index, part) in path.split('/').enumerate() {
        let last = index + 1 == count;
        let Some(name) = part
            .strip_prefix('{')
            .and_then(|part| part.strip_suffix('}'))
        else {
            let valid =
                |byte: u8| byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&byte);
            if !part.bytes().all(valid) || (part.is_empty() && !last) {
                return Err(invalid(&format!("has the invalid segment {part:?}")));
            }
            segments.push(Segment::Literal(part));
            continue;
        };
        let rest = name.strip_suffix("...");
        if rest.is_some() && !last {
            return Err(invalid("can have \"...\" only in the last segment"));
        }
        let name = rest.unwrap_or(name);
        if names.contains(&name) {
            return Err(invalid(&format!("has {{{name}}} twice")));
        }
        names.push(name);
        segments.push(if rest.is_some() {
            Segment::Rest(name)
        } else {
            Segment::Param(name)
        });
    }
    Ok(segments)
}

fn same_shape(left: &[Segment], right: &[Segment]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|pair| match pair {
            (Segment::Literal(left), Segment::Literal(right)) => left == right,
            (Segment::Param(_), Segment::Param(_)) | (Segment::Rest(_), Segment::Rest(_)) => true,
            _ => false,
        })
}
