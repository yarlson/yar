use crate::{
    checker::INTERPOLATE_BUILTIN,
    diag::{Diagnostic, List},
    token::{Kind, Position, Token},
};

pub struct Lexer<'a> {
    src: &'a str,
    file: String,
    offset: usize,
    line: usize,
    column: usize,
    diag: List,
    spans: Vec<(usize, usize)>,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Self {
        Self::new_file(src, "")
    }

    pub fn new_file(src: &'a str, file: impl Into<String>) -> Self {
        Self {
            src,
            file: file.into(),
            offset: 0,
            line: 1,
            column: 1,
            diag: List::default(),
            spans: Vec::new(),
        }
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diag.items()
    }

    pub fn lex(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            self.skip_trivia();
            let start = self.offset;
            let done = self.lex_token(&mut tokens);
            self.spans.resize(tokens.len(), (start, self.offset));
            if done {
                return tokens;
            }
        }
    }

    /// Source byte ranges parallel to the tokens returned by `lex`. Every token
    /// of an interpolated string has the range of the whole string.
    pub(crate) fn spans(&self) -> &[(usize, usize)] {
        &self.spans
    }

    fn lex_token(&mut self, tokens: &mut Vec<Token>) -> bool {
        let pos = self.position();
        let Some(r) = self.peek_char() else {
            tokens.push(Token {
                kind: Kind::Eof,
                text: String::new(),
                pos,
            });
            return true;
        };

        if is_ident_start(r) {
            let text = self.lex_ident();
            tokens.push(Token {
                kind: lookup_keyword(&text),
                text,
                pos,
            });
            return false;
        }
        if r.is_ascii_digit() {
            tokens.push(Token {
                kind: Kind::Int,
                text: self.lex_digits(),
                pos,
            });
            return false;
        }

        self.advance_char(r);
        match r {
            ':' => {
                if self.match_char('=') {
                    tokens.push(self.fixed(Kind::ColonAssign, ":=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Colon, ":", pos));
                }
            }
            ';' => tokens.push(self.fixed(Kind::Semicolon, ";", pos)),
            '=' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::EqualEqual, "==", pos));
                } else {
                    tokens.push(self.fixed(Kind::Assign, "=", pos));
                }
            }
            '!' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::BangEqual, "!=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Bang, "!", pos));
                }
            }
            '?' => tokens.push(self.fixed(Kind::Question, "?", pos)),
            ',' => tokens.push(self.fixed(Kind::Comma, ",", pos)),
            '.' => tokens.push(self.fixed(Kind::Dot, ".", pos)),
            '@' => tokens.push(self.fixed(Kind::At, "@", pos)),
            '&' => {
                if self.match_char('&') {
                    tokens.push(self.fixed(Kind::AmpAmp, "&&", pos));
                } else if self.match_equals() {
                    tokens.push(self.fixed(Kind::AmpAssign, "&=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Amp, "&", pos));
                }
            }
            '(' => tokens.push(self.fixed(Kind::LParen, "(", pos)),
            ')' => tokens.push(self.fixed(Kind::RParen, ")", pos)),
            '{' => tokens.push(self.fixed(Kind::LBrace, "{", pos)),
            '}' => tokens.push(self.fixed(Kind::RBrace, "}", pos)),
            '[' => tokens.push(self.fixed(Kind::LBracket, "[", pos)),
            ']' => tokens.push(self.fixed(Kind::RBracket, "]", pos)),
            '|' => {
                if self.match_char('|') {
                    tokens.push(self.fixed(Kind::PipePipe, "||", pos));
                } else if self.match_equals() {
                    tokens.push(self.fixed(Kind::PipeAssign, "|=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Pipe, "|", pos));
                }
            }
            '+' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::PlusAssign, "+=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Plus, "+", pos));
                }
            }
            '-' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::MinusAssign, "-=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Minus, "-", pos));
                }
            }
            '*' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::StarAssign, "*=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Star, "*", pos));
                }
            }
            '/' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::SlashAssign, "/=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Slash, "/", pos));
                }
            }
            '^' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::CaretAssign, "^=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Caret, "^", pos));
                }
            }
            '%' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::PercentAssign, "%=", pos));
                } else {
                    tokens.push(self.fixed(Kind::Percent, "%", pos));
                }
            }
            '<' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::LessEqual, "<=", pos));
                } else if self.match_char('<') {
                    if self.match_equals() {
                        tokens.push(self.fixed(Kind::ShiftLeftAssign, "<<=", pos));
                    } else {
                        tokens.push(self.fixed(Kind::ShiftLeft, "<<", pos));
                    }
                } else {
                    tokens.push(self.fixed(Kind::Less, "<", pos));
                }
            }
            '>' => {
                if self.match_equals() {
                    tokens.push(self.fixed(Kind::GreaterEqual, ">=", pos));
                } else if self.match_char('>') {
                    let logical = self.match_char('>');
                    let (kind, text) = match (logical, self.match_equals()) {
                        (false, false) => (Kind::ShiftRight, ">>"),
                        (false, true) => (Kind::ShiftRightAssign, ">>="),
                        (true, false) => (Kind::ShiftRightLogical, ">>>"),
                        (true, true) => (Kind::ShiftRightLogicalAssign, ">>>="),
                    };
                    tokens.push(self.fixed(kind, text, pos));
                } else {
                    tokens.push(self.fixed(Kind::Greater, ">", pos));
                }
            }
            '"' => {
                self.lex_string_tokens(&pos, tokens);
            }
            '\'' => {
                let value = self.lex_char(&pos);
                tokens.push(Token {
                    kind: Kind::Char,
                    text: value.to_string(),
                    pos,
                });
            }
            _ => {
                self.diag
                    .add(pos.clone(), format!("unexpected character {:?}", r));
                tokens.push(Token {
                    kind: Kind::Illegal,
                    text: r.to_string(),
                    pos,
                });
            }
        }
        false
    }

    fn skip_trivia(&mut self) {
        loop {
            let Some(r) = self.peek_char() else {
                return;
            };
            if r == '/' && self.peek_next_char() == Some('/') {
                self.advance_char('/');
                self.advance_char('/');
                while let Some(comment_char) = self.peek_char() {
                    self.advance_char(comment_char);
                    if comment_char == '\n' {
                        break;
                    }
                }
                continue;
            }
            if !r.is_whitespace() {
                return;
            }
            self.advance_char(r);
        }
    }

    fn lex_ident(&mut self) -> String {
        let start = self.offset;
        while let Some(r) = self.peek_char() {
            if !is_ident_part(r) {
                break;
            }
            self.advance_char(r);
        }
        self.src[start..self.offset].to_owned()
    }

    fn lex_digits(&mut self) -> String {
        let start = self.offset;
        let hex = self.src[start..].starts_with("0x");
        while let Some(r) = self.peek_char() {
            let in_prefix = hex && self.offset < start + 2;
            if !(r.is_ascii_digit() || in_prefix || hex && r.is_ascii_hexdigit()) {
                break;
            }
            self.advance_char(r);
        }
        self.src[start..self.offset].to_owned()
    }

    /// Rewrites `"a${x}b"` to the tokens of `("a" + $to_str(x) + "b")`.
    /// The `$` keeps a local named `to_str` from capturing the call.
    fn lex_string_tokens(&mut self, pos: &Position, tokens: &mut Vec<Token>) {
        let (text, mut interpolated) = self.lex_string(pos);
        let literal = |text: String| Token {
            kind: Kind::String,
            text,
            pos: pos.clone(),
        };
        if !interpolated {
            tokens.push(literal(text));
            return;
        }
        tokens.push(self.fixed(Kind::LParen, "(", pos.clone()));
        tokens.push(literal(text));
        while interpolated {
            tokens.push(self.fixed(Kind::Plus, "+", pos.clone()));
            tokens.push(self.fixed(Kind::Ident, INTERPOLATE_BUILTIN, self.position()));
            tokens.push(self.fixed(Kind::LParen, "(", self.position()));
            if !self.lex_interpolation(pos, tokens) {
                return;
            }
            tokens.push(self.fixed(Kind::RParen, ")", self.position()));
            let (text, more) = self.lex_string(pos);
            interpolated = more;
            if !text.is_empty() {
                tokens.push(self.fixed(Kind::Plus, "+", pos.clone()));
                tokens.push(literal(text));
            }
        }
        tokens.push(self.fixed(Kind::RParen, ")", self.position()));
    }

    /// Lexes the expression after `${` and consumes its closing `}`.
    fn lex_interpolation(&mut self, pos: &Position, tokens: &mut Vec<Token>) -> bool {
        let start = tokens.len();
        let mut open = Vec::new();
        loop {
            self.skip_trivia();
            let before = tokens.len();
            if self.lex_token(tokens) {
                tokens.truncate(before);
                self.diag
                    .add(pos.clone(), "unterminated string interpolation");
                return false;
            }
            if tokens.len() != before + 1 {
                continue;
            }
            let kind = tokens[before].kind;
            match kind {
                Kind::LParen | Kind::LBracket | Kind::LBrace => open.push(kind),
                Kind::RBrace if open.is_empty() => {
                    let closing = tokens.pop().map_or_else(|| pos.clone(), |token| token.pos);
                    if tokens.len() == start {
                        self.diag.add(closing, "empty string interpolation");
                    }
                    return true;
                }
                Kind::RParen | Kind::RBracket | Kind::RBrace => {
                    let expected = match kind {
                        Kind::RParen => Kind::LParen,
                        Kind::RBracket => Kind::LBracket,
                        _ => Kind::LBrace,
                    };
                    if open.pop() != Some(expected) {
                        self.diag.add(
                            tokens[before].pos.clone(),
                            "unbalanced brackets in string interpolation",
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// Returns the decoded text and whether it ended at `${` instead of `"`.
    fn lex_string(&mut self, pos: &Position) -> (String, bool) {
        let mut out = String::new();
        while let Some(r) = self.peek_char() {
            self.advance_char(r);
            match r {
                '"' => return (out, false),
                '\\' => {
                    let Some(esc) = self.peek_char() else {
                        self.diag.add(pos.clone(), "unterminated string literal");
                        return (out, false);
                    };
                    self.advance_char(esc);
                    match esc {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        '$' => out.push('$'),
                        'r' => out.push('\r'),
                        '0' => out.push('\0'),
                        _ => self.diag.add(
                            pos.clone(),
                            format!("unsupported string escape {:?}", format!("\\{esc}")),
                        ),
                    }
                }
                '\n' => {
                    self.diag.add(pos.clone(), "unterminated string literal");
                    return (out, false);
                }
                '$' if self.peek_char() == Some('{') => {
                    self.advance_char('{');
                    return (out, true);
                }
                _ => out.push(r),
            }
        }
        self.diag.add(pos.clone(), "unterminated string literal");
        (out, false)
    }

    fn lex_char(&mut self, pos: &Position) -> char {
        let Some(r) = self.peek_char() else {
            self.diag.add(pos.clone(), "unterminated character literal");
            return '\0';
        };
        self.advance_char(r);

        let value = match r {
            '\'' => {
                self.diag.add(pos.clone(), "empty character literal");
                return '\0';
            }
            '\n' => {
                self.diag.add(pos.clone(), "unterminated character literal");
                return '\0';
            }
            '\\' => {
                let Some(esc) = self.peek_char() else {
                    self.diag.add(pos.clone(), "unterminated character literal");
                    return '\0';
                };
                self.advance_char(esc);
                match esc {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    '\\' => '\\',
                    '\'' => '\'',
                    '0' => '\0',
                    _ => {
                        self.diag.add(
                            pos.clone(),
                            format!("unsupported character escape {:?}", format!("\\{esc}")),
                        );
                        esc
                    }
                }
            }
            _ => r,
        };

        if self.peek_char() != Some('\'') {
            self.diag.add(pos.clone(), "unterminated character literal");
            return value;
        }
        self.advance_char('\'');
        value
    }

    fn match_equals(&mut self) -> bool {
        self.match_char('=')
    }

    fn match_char(&mut self, want: char) -> bool {
        if self.peek_char() != Some(want) {
            return false;
        }
        self.advance_char(want);
        true
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.offset..].chars().next()
    }

    fn peek_next_char(&self) -> Option<char> {
        let mut chars = self.src[self.offset..].chars();
        chars.next()?;
        chars.next()
    }

    fn advance_char(&mut self, r: char) {
        self.offset += r.len_utf8();
        if r == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
    }

    fn position(&self) -> Position {
        Position {
            file: self.file.clone(),
            line: self.line,
            column: self.column,
        }
    }

    fn fixed(&self, kind: Kind, text: &str, pos: Position) -> Token {
        Token {
            kind,
            text: text.to_owned(),
            pos,
        }
    }
}

pub fn parse_char_literal(tok: &Token) -> char {
    tok.text.chars().next().unwrap_or('\0')
}

pub fn parse_int_literal(tok: &Token) -> Result<i64, std::num::ParseIntError> {
    match tok.text.strip_prefix("0x") {
        Some(digits) => i64::from_str_radix(digits, 16),
        None => tok.text.parse(),
    }
}

fn is_ident_start(r: char) -> bool {
    r == '_' || r.is_alphabetic()
}

fn is_ident_part(r: char) -> bool {
    is_ident_start(r) || r.is_ascii_digit()
}

fn lookup_keyword(text: &str) -> Kind {
    match text {
        "package" => Kind::Package,
        "import" => Kind::Import,
        "fn" => Kind::Fn,
        "pub" => Kind::Pub,
        "let" => Kind::Let,
        "var" => Kind::Var,
        "struct" => Kind::Struct,
        "interface" => Kind::Interface,
        "enum" => Kind::Enum,
        "or" => Kind::Or,
        "if" => Kind::If,
        "else" => Kind::Else,
        "for" => Kind::For,
        "break" => Kind::Break,
        "continue" => Kind::Continue,
        "return" => Kind::Return,
        "match" => Kind::Match,
        "case" => Kind::Case,
        "taskgroup" => Kind::Taskgroup,
        "spawn" => Kind::Spawn,
        "true" => Kind::True,
        "false" => Kind::False,
        "nil" => Kind::Nil,
        "error" => Kind::Error,
        "map" => Kind::Map,
        "chan" => Kind::Chan,
        _ => Kind::Ident,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use super::*;

    #[test]
    fn lexes_basic_tokens() {
        let mut lexer = Lexer::new("package main\nfn main() i32 { return 42 }\n");
        let tokens = lexer.lex();

        assert_eq!(lexer.diagnostics(), Vec::new());
        assert_eq!(tokens[0].kind, Kind::Package);
        assert_eq!(tokens[1].kind, Kind::Ident);
        assert_eq!(tokens[1].text, "main");
        assert_eq!(tokens[3].kind, Kind::Ident);
        assert_eq!(tokens[9].kind, Kind::Int);
        assert_eq!(tokens.last().map(|token| token.kind), Some(Kind::Eof));
    }

    #[test]
    fn decodes_string_and_char_escapes() {
        let mut lexer = Lexer::new("\"a\\n\\t\\r\\0\\\\\\\"\" '\\n' '\\0'");
        let tokens = lexer.lex();

        assert_eq!(lexer.diagnostics(), Vec::new());
        assert_eq!(tokens[0].kind, Kind::String);
        assert_eq!(tokens[0].text, "a\n\t\r\0\\\"");
        assert_eq!(tokens[1].kind, Kind::Char);
        assert_eq!(parse_char_literal(&tokens[1]), '\n');
        assert_eq!(tokens[2].kind, Kind::Char);
        assert_eq!(parse_char_literal(&tokens[2]), '\0');
    }

    #[test]
    fn rewrites_string_interpolation_to_concatenation() {
        let mut lexer = Lexer::new(r#""a${m["k"] + "${n}"}b \${x} $5""#);
        let text = lexer
            .lex()
            .iter()
            .map(|token| token.text.clone())
            .collect::<Vec<_>>()
            .join(" ");

        assert_eq!(lexer.diagnostics(), Vec::new());
        assert_eq!(
            text,
            "( a + $to_str ( m [ k ] + (  + $to_str ( n ) ) ) + b ${x} $5 ) "
        );
    }

    #[test]
    fn rejects_malformed_string_interpolation() {
        for (src, message) in [
            ("\"${}\"", "empty string interpolation"),
            (
                "\"${a) + (b}\"",
                "unbalanced brackets in string interpolation",
            ),
            ("\"${a", "unterminated string interpolation"),
        ] {
            let mut lexer = Lexer::new(src);
            lexer.lex();
            let messages = lexer
                .diagnostics()
                .into_iter()
                .map(|diagnostic| diagnostic.message)
                .collect::<Vec<_>>();
            assert!(
                messages.iter().any(|got| got == message),
                "{src}: {messages:?}"
            );
        }
    }

    #[test]
    fn lexes_current_yar_corpus_without_diagnostics() {
        let root = repo_root();
        let mut files = Vec::new();
        collect_yar_files(&root.join("stdlib/packages"), &mut files);
        collect_yar_files(&root.join("testdata"), &mut files);
        files.sort();

        assert!(!files.is_empty(), "expected checked-in Yar fixtures");

        let mut failures = Vec::new();
        for path in files {
            let src = fs::read_to_string(&path).unwrap_or_else(|err| {
                panic!("read {}: {err}", path.display());
            });
            let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy();
            let mut lexer = Lexer::new_file(&src, rel.as_ref());
            let tokens = lexer.lex();
            let diagnostics = lexer.diagnostics();
            if !diagnostics.is_empty() {
                failures.push(format!("{}: {:?}", path.display(), diagnostics));
                continue;
            }
            if tokens.iter().any(|token| token.kind == Kind::Illegal) {
                failures.push(format!("{}: illegal token produced", path.display()));
                continue;
            }
            if tokens.last().map(|token| token.kind) != Some(Kind::Eof) {
                failures.push(format!("{}: missing EOF token", path.display()));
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

    fn collect_yar_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap_or_else(|err| panic!("read {}: {err}", dir.display()))
        {
            let path = entry
                .unwrap_or_else(|err| panic!("read entry in {}: {err}", dir.display()))
                .path();
            if path.is_dir() {
                collect_yar_files(&path, out);
                continue;
            }
            if path.extension().is_some_and(|ext| ext == "yar") {
                out.push(path);
            }
        }
    }
}
