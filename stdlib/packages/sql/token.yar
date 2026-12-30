package sql

enum TokenKind {
    // The text of a word is in lower case.
    Word
    Name
    Number
    Text
    Blob
    Parameter
    Symbol
    End
}

struct Token {
    kind TokenKind
    text str
    // The place of the token in the SQL text.
    start i32
    end i32
}

fn is_word_start(c i32) bool {
    return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c == '_' || c >= 128
}

fn is_digit(c i32) bool {
    return c >= '0' && c <= '9'
}

fn lower(text str) str {
    out := sb_new()
    for i := 0; i < len(text); i += 1 {
        c := text[i]
        if c >= 'A' && c <= 'Z' {
            c += 32
        }
        sb_write(out, chr(c))
    }
    return sb_finish(out)
}

fn upper(text str) str {
    out := sb_new()
    for i := 0; i < len(text); i += 1 {
        c := text[i]
        if c >= 'a' && c <= 'z' {
            c -= 32
        }
        sb_write(out, chr(c))
    }
    return sb_finish(out)
}

// skip_space returns the place after spaces and comments.
fn skip_space(sql str, at i32) i32 {
    for at < len(sql) {
        c := sql[at]
        if c == ' ' || c == '\n' || c == '\t' || c == '\r' {
            at += 1
        } else if c == '-' && at + 1 < len(sql) && sql[at + 1] == '-' {
            for at < len(sql) && sql[at] != '\n' {
                at += 1
            }
        } else if c == '/' && at + 1 < len(sql) && sql[at + 1] == '*' {
            at += 2
            for at < len(sql) && !(sql[at] == '/' && sql[at - 1] == '*') {
                at += 1
            }
            at += 1
        } else {
            return at
        }
    }
    return len(sql)
}

// quoted reads a text or name in quotes. A doubled quote stands for one.
fn quoted(kind TokenKind, sql str, start i32) !Token {
    quote := sql[start]
    out := sb_new()
    at := start + 1
    from := at
    for at < len(sql) {
        if sql[at] == quote {
            sb_write(out, sql[from:at])
            if at + 1 == len(sql) || sql[at + 1] != quote {
                return Token{kind: kind, text: sb_finish(out), start: start, end: at + 1}
            }
            at += 1
            from = at
        }
        at += 1
    }
    sb_discard(out)
    return error.InvalidSQL
}

fn next_token(sql str, from i32) !Token {
    start := skip_space(sql, from)
    if start >= len(sql) {
        return Token{kind: TokenKind.End, text: "", start: len(sql), end: len(sql)}
    }
    c := sql[start]
    at := start + 1
    if (c == 'x' || c == 'X') && at < len(sql) && sql[at] == '\'' {
        hex := quoted(TokenKind.Blob, sql, at)?
        return Token{kind: TokenKind.Blob, text: bytes_from_hex(hex.text)?, start: start, end: hex.end}
    }
    if is_word_start(c) {
        for at < len(sql) && (is_word_start(sql[at]) || is_digit(sql[at])) {
            at += 1
        }
        return Token{kind: TokenKind.Word, text: lower(sql[start:at]), start: start, end: at}
    }
    if is_digit(c) || c == '.' && at < len(sql) && is_digit(sql[at]) {
        for at < len(sql) && (is_digit(sql[at]) || sql[at] == '.') {
            at += 1
        }
        if at < len(sql) && is_word_start(sql[at]) {
            return error.InvalidSQL
        }
        return Token{kind: TokenKind.Number, text: sql[start:at], start: start, end: at}
    }
    if c == '\'' {
        return quoted(TokenKind.Text, sql, start)
    }
    if c == '"' {
        return quoted(TokenKind.Name, sql, start)
    }
    if c == '?' {
        for at < len(sql) && is_digit(sql[at]) {
            at += 1
        }
        return Token{kind: TokenKind.Parameter, text: sql[start + 1:at], start: start, end: at}
    }
    if at < len(sql) {
        pair := sql[start:at + 1]
        if pair == "<=" || pair == ">=" || pair == "<>" || pair == "!=" || pair == "||" || pair == "==" {
            return Token{kind: TokenKind.Symbol, text: pair, start: start, end: at + 1}
        }
    }
    return Token{kind: TokenKind.Symbol, text: sql[start:at], start: start, end: at}
}

fn bytes_from_hex(text str) !str {
    if len(text) % 2 != 0 {
        return error.InvalidSQL
    }
    out := sb_new()
    high := 0
    text = lower(text)
    for i := 0; i < len(text); i += 1 {
        digit := text[i] - '0'
        if text[i] >= 'a' && text[i] <= 'f' {
            digit = text[i] - 'a' + 10
        } else if !is_digit(text[i]) {
            sb_discard(out)
            return error.InvalidSQL
        }
        if i % 2 == 0 {
            high = digit
        } else {
            sb_write(out, chr(high << 4 | digit))
        }
    }
    return sb_finish(out)
}
