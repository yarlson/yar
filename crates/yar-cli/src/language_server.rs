//! The Language Server Protocol over a pair of streams.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
};

use serde_json::{Value, json};
use yar_compiler::{
    analysis::{Analysis, COMPLETION_NAME, Definition, NameKind, Sources, analyze, outline},
    token::Position,
};

const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
const METHOD_NOT_FOUND: i32 = -32601;

/// Answers requests until the client sends `exit` or closes the input.
pub fn serve(input: impl Read + Send + 'static, output: impl Write) -> io::Result<()> {
    let (sender, messages) = channel();
    // A thread reads ahead, so that a burst of edits is analyzed once.
    thread::spawn(move || {
        let mut input = BufReader::new(input);
        loop {
            let message = read_message(&mut input);
            let is_last = !matches!(message, Ok(Some(_)));
            if sender.send(message).is_err() || is_last {
                return;
            }
        }
    });
    let mut server = Server {
        output,
        documents: BTreeMap::new(),
        sources: Sources::new(),
        packages: BTreeMap::new(),
        published: BTreeSet::new(),
        is_stale: false,
    };
    server.run(&messages)
}

fn read_message(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let length = length
        .filter(|length| *length <= MAX_MESSAGE_BYTES)
        .ok_or_else(|| invalid_data("a message needs a valid Content-Length"))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|error| invalid_data(&error.to_string()))
}

fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

struct Server<W> {
    output: W,
    /// The URI of each open file, by canonical path.
    documents: BTreeMap<PathBuf, String>,
    sources: Sources,
    /// The analysis of each directory with an open file, or why it failed.
    packages: BTreeMap<PathBuf, Result<Analysis, String>>,
    published: BTreeSet<PathBuf>,
    is_stale: bool,
}

impl<W: Write> Server<W> {
    fn run(&mut self, messages: &Receiver<io::Result<Option<Value>>>) -> io::Result<()> {
        loop {
            let message = match messages.try_recv() {
                Ok(message) => message,
                Err(TryRecvError::Empty) => {
                    self.refresh()?;
                    match messages.recv() {
                        Ok(message) => message,
                        Err(_) => return Ok(()),
                    }
                }
                Err(TryRecvError::Disconnected) => return Ok(()),
            };
            let Some(message) = message? else {
                return Ok(());
            };
            let method = message["method"].as_str().unwrap_or_default();
            if method == "exit" {
                return Ok(());
            }
            let params = &message["params"];
            match message.get("id") {
                Some(id) if !method.is_empty() => {
                    let response = match self.answer(method, params)? {
                        Some(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                        None => json!({"jsonrpc": "2.0", "id": id, "error": {
                            "code": METHOD_NOT_FOUND,
                            "message": format!("method {method:?} is not supported"),
                        }}),
                    };
                    self.send(&response)?;
                }
                Some(_) => {}
                None => self.notify(method, params),
            }
        }
    }

    fn send(&mut self, message: &Value) -> io::Result<()> {
        let body = message.to_string();
        write!(self.output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
        self.output.flush()
    }

    fn notify(&mut self, method: &str, params: &Value) {
        let document = &params["textDocument"];
        let Some(uri) = document["uri"].as_str() else {
            return;
        };
        let Some(path) = uri_to_path(uri) else {
            return;
        };
        match method {
            "textDocument/didOpen" => {
                self.documents.insert(path.clone(), uri.to_string());
                self.set_source(path, &document["text"]);
            }
            "textDocument/didChange" => {
                if let Some(change) = params["contentChanges"]
                    .as_array()
                    .and_then(|all| all.last())
                {
                    self.set_source(path, &change["text"]);
                }
            }
            "textDocument/didClose" => {
                self.documents.remove(&path);
                self.sources.remove(&path);
                self.is_stale = true;
            }
            "textDocument/didSave" => self.is_stale = true,
            _ => {}
        }
    }

    fn set_source(&mut self, path: PathBuf, text: &Value) {
        if let Some(text) = text.as_str() {
            self.sources.insert(path, text.to_string());
            self.is_stale = true;
        }
    }

    /// Analyzes the packages of the open files again and reports the errors.
    fn refresh(&mut self) -> io::Result<()> {
        if !self.is_stale {
            return Ok(());
        }
        self.is_stale = false;
        let directories = self
            .documents
            .keys()
            .filter_map(|path| path.parent().map(Path::to_path_buf))
            .collect::<BTreeSet<_>>();
        self.packages = directories
            .into_iter()
            .map(|directory| {
                let analysis =
                    analyze(&directory, &self.sources).map_err(|error| error.to_string());
                (directory, analysis)
            })
            .collect();

        let mut reports = BTreeMap::<PathBuf, Vec<Value>>::new();
        for path in self.documents.keys().chain(&self.published) {
            reports.insert(path.clone(), Vec::new());
        }
        for (directory, package) in &self.packages {
            match package {
                Ok(analysis) => {
                    for diagnostic in &analysis.diagnostics {
                        let path = PathBuf::from(&diagnostic.pos.file);
                        let report = json!({
                            "range": self.range(&diagnostic.pos, None),
                            "severity": 1,
                            "source": "yar",
                            "message": diagnostic.message,
                        });
                        let reports = reports.entry(path).or_default();
                        if !reports.contains(&report) {
                            reports.push(report);
                        }
                    }
                }
                Err(error) => {
                    let start = json!({"line": 0, "character": 0});
                    let mut open = self.documents.keys();
                    if let Some(path) = open.find(|path| path.parent() == Some(directory)) {
                        reports.entry(path.clone()).or_default().push(json!({
                            "range": {"start": start, "end": start},
                            "severity": 1,
                            "source": "yar",
                            "message": error,
                        }));
                    }
                }
            }
        }
        reports.retain(|path, _| path.is_absolute());
        self.published = reports
            .iter()
            .filter(|(_, diagnostics)| !diagnostics.is_empty())
            .map(|(path, _)| path.clone())
            .collect();
        for (path, diagnostics) in reports {
            self.send(&json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": self.uri(&path), "diagnostics": diagnostics},
            }))?;
        }
        Ok(())
    }

    /// The result of a request, or `None` for an unknown method.
    fn answer(&mut self, method: &str, params: &Value) -> io::Result<Option<Value>> {
        let result = match method {
            "initialize" => json!({
                "capabilities": {
                    "textDocumentSync": {"openClose": true, "change": 1, "save": true},
                    "hoverProvider": true,
                    "definitionProvider": true,
                    "referencesProvider": true,
                    "documentSymbolProvider": true,
                    "completionProvider": {"triggerCharacters": ["."]},
                },
                "serverInfo": {"name": "yar", "version": crate::invocation::version()},
            }),
            "shutdown" => Value::Null,
            "textDocument/hover" => {
                self.refresh()?;
                self.hover(params).unwrap_or_default()
            }
            "textDocument/definition" => {
                self.refresh()?;
                self.definition(params).unwrap_or_default()
            }
            "textDocument/references" => {
                self.refresh()?;
                self.references(params).unwrap_or_default()
            }
            "textDocument/documentSymbol" => self.symbols(params).unwrap_or_default(),
            "textDocument/completion" => self.completion(params).unwrap_or_default(),
            _ => return Ok(None),
        };
        Ok(Some(result))
    }

    fn hover(&self, params: &Value) -> Option<Value> {
        let (_, definition) = self.definition_at(params)?;
        let (code, comment) = definition
            .detail
            .split_once("\n\n")
            .unwrap_or((&definition.detail, ""));
        Some(json!({
            "contents": {"kind": "markdown", "value": format!("```yar\n{code}\n```\n{comment}")},
        }))
    }

    fn definition(&self, params: &Value) -> Option<Value> {
        let (_, definition) = self.definition_at(params)?;
        self.location(&definition.pos, &definition.name)
    }

    fn references(&self, params: &Value) -> Option<Value> {
        let (analysis, definition) = self.definition_at(params)?;
        let includes_declaration = params["context"]["includeDeclaration"] != json!(false);
        let locations = analysis
            .references(definition)
            .filter(|pos| includes_declaration || **pos != definition.pos)
            .filter_map(|pos| self.location(pos, &definition.name))
            .collect();
        Some(Value::Array(locations))
    }

    fn definition_at(&self, params: &Value) -> Option<(&Analysis, &Definition)> {
        let path = uri_to_path(params["textDocument"]["uri"].as_str()?)?;
        let analysis = self.packages.get(path.parent()?)?.as_ref().ok()?;
        let (line, column) = self.cursor(&path, &params["position"])?;
        let definition = analysis.definition(&Position {
            file: path.to_string_lossy().into_owned(),
            line: line + 1,
            column: column + 1,
        })?;
        Some((analysis, definition))
    }

    fn symbols(&self, params: &Value) -> Option<Value> {
        let path = uri_to_path(params["textDocument"]["uri"].as_str()?)?;
        let symbols = outline(&path.to_string_lossy(), &self.text(&path)?)
            .iter()
            .map(|definition| {
                let range = self.range(&definition.pos, Some(&definition.name));
                json!({
                    "name": if definition.name.is_empty() { "test" } else { &definition.name },
                    "kind": symbol_kind(definition.kind),
                    "range": range,
                    "selectionRange": range,
                })
            })
            .collect();
        Some(Value::Array(symbols))
    }

    fn completion(&self, params: &Value) -> Option<Value> {
        let path = uri_to_path(params["textDocument"]["uri"].as_str()?)?;
        let (line, column) = self.cursor(&path, &params["position"])?;
        let text = self.text(&path)?;
        let mut lines = text.split('\n').map(str::to_string).collect::<Vec<_>>();
        let current = lines.get(line)?.chars().collect::<Vec<_>>();
        let is_word = |ch: &&char| **ch == '_' || ch.is_alphanumeric();
        let before = column - current[..column].iter().rev().take_while(is_word).count();
        let after = column + current[column..].iter().take_while(is_word).count();
        lines[line] = current[..before]
            .iter()
            .copied()
            .chain(COMPLETION_NAME.chars())
            .chain(current[after..].iter().copied())
            .collect();

        let mut sources = self.sources.clone();
        sources.insert(path.clone(), lines.join("\n"));
        let analysis = analyze(path.parent()?, &sources).ok()?;
        let items = analysis
            .completions
            .iter()
            .map(|item| {
                json!({
                    "label": item.name,
                    "kind": completion_kind(item.kind),
                    "detail": item.detail,
                })
            })
            .collect();
        Some(Value::Array(items))
    }

    fn text(&self, path: &Path) -> Option<String> {
        match self.sources.get(path) {
            Some(text) => Some(text.clone()),
            None => fs::read_to_string(path).ok(),
        }
    }

    /// The line and the column in characters of a protocol position.
    fn cursor(&self, path: &Path, position: &Value) -> Option<(usize, usize)> {
        let line = usize::try_from(position["line"].as_u64()?).ok()?;
        let units = usize::try_from(position["character"].as_u64()?).ok()?;
        let text = self.text(path)?;
        let mut left = units;
        let column = text
            .split('\n')
            .nth(line)?
            .chars()
            .take_while(|ch| {
                let fits = left >= ch.len_utf16();
                left = left.saturating_sub(ch.len_utf16());
                fits
            })
            .count();
        Some((line, column))
    }

    fn location(&self, pos: &Position, name: &str) -> Option<Value> {
        let path = Path::new(&pos.file);
        // The files of the standard library are part of the compiler.
        path.is_absolute()
            .then(|| json!({"uri": self.uri(path), "range": self.range(pos, Some(name))}))
    }

    /// The range of a name, or of the word at the position.
    fn range(&self, pos: &Position, name: Option<&str>) -> Value {
        let text = self.text(Path::new(&pos.file)).unwrap_or_default();
        let line = pos.line.saturating_sub(1);
        let mut rest = text.split('\n').nth(line).unwrap_or_default().chars();
        let start = rest
            .by_ref()
            .take(pos.column.saturating_sub(1))
            .map(char::len_utf16)
            .sum::<usize>();
        let length = match name {
            Some(name) => name.encode_utf16().count(),
            None => rest
                .take_while(|ch| *ch == '_' || ch.is_alphanumeric())
                .map(char::len_utf16)
                .sum::<usize>()
                .max(1),
        };
        json!({
            "start": {"line": line, "character": start},
            "end": {"line": line, "character": start + length},
        })
    }

    /// The URI that the client uses for an open file.
    fn uri(&self, path: &Path) -> String {
        match self.documents.get(path) {
            Some(uri) => uri.clone(),
            None => path_to_uri(path),
        }
    }
}

fn symbol_kind(kind: NameKind) -> u32 {
    match kind {
        NameKind::Package => 4,
        NameKind::Method | NameKind::Test => 6,
        NameKind::Field => 8,
        NameKind::Enum => 10,
        NameKind::Interface => 11,
        NameKind::Function => 12,
        NameKind::Local | NameKind::Keyword => 13,
        NameKind::Error => 14,
        NameKind::EnumCase => 22,
        NameKind::Struct | NameKind::Type => 23,
    }
}

fn completion_kind(kind: NameKind) -> u32 {
    match kind {
        NameKind::Method => 2,
        NameKind::Function | NameKind::Test => 3,
        NameKind::Field => 5,
        NameKind::Local => 6,
        NameKind::Interface => 8,
        NameKind::Package => 9,
        NameKind::Enum => 13,
        NameKind::Keyword | NameKind::Type => 14,
        NameKind::EnumCase => 20,
        NameKind::Error => 21,
        NameKind::Struct => 22,
    }
}

/// The path of a file URI. The directory is canonical, as in positions; the
/// file itself does not have to exist.
fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let encoded = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut rest = encoded.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digits = [rest.next()?, rest.next()?];
        bytes.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
    }
    let path = String::from_utf8(bytes).ok()?;
    let path = if cfg!(windows) {
        path.trim_start_matches('/')
    } else {
        &path
    };
    let path = Path::new(path);
    Some(
        fs::canonicalize(path.parent()?)
            .ok()?
            .join(path.file_name()?),
    )
}

fn path_to_uri(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = if cfg!(windows) {
        format!("/{}", path.trim_start_matches(r"\\?\").replace('\\', "/"))
    } else {
        path.into_owned()
    };
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}
