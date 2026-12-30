package sql

import "std/strings"

enum ExprKind {
    Literal
    Parameter
    Column
    // A column of a source after the names are resolved.
    Slot
    // A column of the result, for "order by".
    Output
    And
    Or
    Not
    Negate
    Compare
    Arithmetic
    Join
    Like
    IsNull
    IsSame
    Between
    In
    InQuery
    Exists
    Query
    Case
    Call
    Aggregate
    Cast
}

// Expr is one node of an expression. Which fields matter depends on its kind.
struct Expr {
    kind ExprKind
    // The operator, or the name of a function, column, or type.
    name str
    table str
    value Value
    args []*Expr
    query *Select
    // "not" before "like", "in", "between", and after "is".
    negated bool
    // "*" or "distinct" in a call. "else" in a case.
    star bool
    distinct bool
    has_operand bool
    has_else bool
    source i32
    index i32
    // The last source that the expression reads.
    level i32
    correlated bool
    cache *Cache
}

// Cache has the rows of a query that does not depend on the outer row.
struct Cache {
    keys map[str]bool
    has_null bool
    first Value
    count i32
}

struct Projection {
    expr *Expr
    alias str
    // "*" or "table.*".
    star bool
    table str
}

struct From {
    table str
    alias str
    query *Select
    is_left bool
    on *Expr
}

struct OrderTerm {
    expr *Expr
    descending bool
}

struct Union {
    all bool
    query *Select
}

struct With {
    name str
    columns []str
    query *Select
}

struct Select {
    with []With
    recursive bool
    distinct bool
    projections []Projection
    from []From
    condition *Expr
    group []*Expr
    having *Expr
    unions []Union
    order []OrderTerm
    limit *Expr
    offset *Expr
    // Set when the names are resolved.
    resolved bool
    names []str
    outputs []*Expr
    aggregates []*Expr
    sorted_by i32
}

enum StatementKind {
    Query
    Insert
    Update
    Delete
    CreateTable
    DropTable
    CreateIndex
    DropIndex
    AddColumn
    DropColumn
}

struct Assignment {
    column str
    value *Expr
}

struct Tuple {
    exprs []*Expr
}

struct ColumnDefinition {
    name str
    kind ColumnKind
    primary bool
    unique bool
    not_null bool
    default *Expr
}

struct Key {
    columns []str
    primary bool
}

struct Reference {
    columns []str
    table str
    targets []str
    // "restrict", "cascade", or "set null".
    on_delete str
}

struct Statement {
    kind StatementKind
    text str
    name str
    table str
    // "if exists" or "if not exists".
    lenient bool
    unique bool
    columns []str
    // The rows to write, or the rows to update or delete.
    query *Select
    tuples []Tuple
    has_conflict bool
    conflict []str
    assignments []Assignment
    conflict_condition *Expr
    returning []Projection
    definitions []ColumnDefinition
    keys []Key
    references []Reference
    checks []*Expr
}

enum ColumnKind {
    Integer
    Text
    Boolean
    Decimal
    Blob
}

struct Parser {
    sql str
    token Token
    // The end of the previous token.
    end i32
    parameters i32
    depth i32
    message str
}

fn new_expr(kind ExprKind) *Expr {
    return &Expr{kind: kind, value: Value.Null, level: -1}
}

fn literal(move value Value) *Expr {
    e := new_expr(ExprKind.Literal)
    e.value = value
    return e
}

fn new_statement(kind StatementKind) Statement {
    return Statement{kind: kind}
}

fn new_parser(sql str) !Parser {
    return Parser{sql: sql, token: next_token(sql, 0)?}
}

fn advance(p *Parser) !void {
    p.end = p.token.end
    p.token = next_token(p.sql, p.end) or |err| {
        p.message = "unknown text at the end of: ${near(p.sql, p.end)}"
        return err
    }
}

fn near(sql str, end i32) str {
    start := end - 40
    if start < 0 {
        start = 0
    }
    return sql[start:end]
}

fn unexpected(p *Parser, want str) error {
    if p.token.kind == TokenKind.End {
        p.message = "the SQL ends too early: ${want} is missing"
    } else {
        p.message = "near \"${p.sql[p.token.start:p.token.end]}\": expected ${want}"
    }
    return error.InvalidSQL
}

fn at_word(p *Parser, word str) bool {
    return p.token.kind == TokenKind.Word && p.token.text == word
}

fn accept_word(p *Parser, word str) !bool {
    if !at_word(p, word) {
        return false
    }
    advance(p)?
    return true
}

fn expect_word(p *Parser, word str) !void {
    if !accept_word(p, word)? {
        return unexpected(p, word)
    }
}

fn accept_symbol(p *Parser, symbol str) !bool {
    if p.token.kind != TokenKind.Symbol || p.token.text != symbol {
        return false
    }
    advance(p)?
    return true
}

fn expect_symbol(p *Parser, symbol str) !void {
    if !accept_symbol(p, symbol)? {
        return unexpected(p, "\"${symbol}\"")
    }
}

fn is_reserved(word str) bool {
    return word == "all" || word == "and" || word == "as" || word == "asc" || word == "between" ||
        word == "by" || word == "case" || word == "check" || word == "collate" || word == "conflict" ||
        word == "constraint" || word == "create" || word == "cross" || word == "default" ||
        word == "delete" || word == "desc" || word == "distinct" || word == "drop" || word == "else" ||
        word == "end" || word == "except" || word == "exists" || word == "for" || word == "foreign" ||
        word == "from" || word == "full" || word == "group" || word == "having" || word == "in" ||
        word == "index" || word == "inner" || word == "insert" || word == "intersect" || word == "into" ||
        word == "is" || word == "join" || word == "left" || word == "like" || word == "limit" ||
        word == "natural" || word == "not" || word == "null" || word == "offset" || word == "on" ||
        word == "or" || word == "order" || word == "outer" || word == "primary" || word == "references" ||
        word == "returning" || word == "right" || word == "select" || word == "set" || word == "table" ||
        word == "then" || word == "to" || word == "union" || word == "unique" || word == "update" ||
        word == "using" || word == "values" || word == "when" || word == "where" || word == "with"
}

fn at_name(p *Parser) bool {
    return p.token.kind == TokenKind.Name || p.token.kind == TokenKind.Word && !is_reserved(p.token.text)
}

fn expect_name(p *Parser, what str) !str {
    if !at_name(p) {
        return unexpected(p, what)
    }
    name := p.token.text
    advance(p)?
    return name
}

fn parse_names(p *Parser) ![]str {
    names := []str{}
    expect_symbol(p, "(")?
    for {
        names = append(names, expect_name(p, "a column name")?)
        if !accept_symbol(p, ",")? {
            break
        }
    }
    expect_symbol(p, ")")?
    return names
}

fn parse_statement(p *Parser) !Statement {
    start := p.token.start
    statement := parse_kind(p)?
    statement.text = p.sql[start:p.end]
    if p.token.kind != TokenKind.End && !(p.token.kind == TokenKind.Symbol && p.token.text == ";") {
        return unexpected(p, "the end of the statement")
    }
    return statement
}

fn parse_kind(p *Parser) !Statement {
    if at_word(p, "select") || at_word(p, "with") || at_word(p, "values") {
        return parse_query(p)
    }
    if accept_word(p, "insert")? {
        return parse_insert(p)
    }
    if accept_word(p, "update")? {
        return parse_update(p)
    }
    if accept_word(p, "delete")? {
        statement := new_statement(StatementKind.Delete)
        expect_word(p, "from")?
        statement.table = expect_name(p, "a table name")?
        statement.query = parse_rows_of(p, statement.table)?
        statement.returning = parse_returning(p)?
        return statement
    }
    if accept_word(p, "create")? {
        return parse_create(p)
    }
    if accept_word(p, "drop")? {
        return parse_drop(p)
    }
    if accept_word(p, "alter")? {
        return parse_alter(p)
    }
    if at_word(p, "begin") || at_word(p, "commit") || at_word(p, "rollback") {
        p.message = "use db.transaction for a transaction"
        return error.InvalidSQL
    }
    return unexpected(p, "a statement")
}

// parse_query reads a select, or an insert with "with" before it.
fn parse_query(p *Parser) !Statement {
    if !at_word(p, "with") {
        statement := new_statement(StatementKind.Query)
        statement.query = parse_select(p)?
        return statement
    }
    advance(p)?
    recursive := accept_word(p, "recursive")?
    with := parse_with(p)?
    statement := new_statement(StatementKind.Query)
    if accept_word(p, "insert")? {
        statement = parse_insert(p)?
        if statement.query == nil {
            return unexpected(p, "select")
        }
    } else {
        statement.query = parse_select(p)?
    }
    statement.query.with = with
    statement.query.recursive = recursive
    return statement
}

// parse_rows_of reads the condition of an update or delete.
fn parse_rows_of(p *Parser, table str) !*Select {
    query := &Select{sorted_by: -1}
    query.from = append(query.from, From{table: table, alias: table})
    if accept_word(p, "where")? {
        query.condition = parse_expr(p)?
    }
    return query
}

fn parse_returning(p *Parser) ![]Projection {
    if accept_word(p, "returning")? {
        return parse_projections(p)
    }
    return []Projection{}
}

fn parse_assignments(p *Parser) ![]Assignment {
    assignments := []Assignment{}
    for {
        column := expect_name(p, "a column name")?
        expect_symbol(p, "=")?
        assignments = append(assignments, Assignment{column: column, value: parse_expr(p)?})
        if !accept_symbol(p, ",")? {
            break
        }
    }
    return assignments
}

fn parse_update(p *Parser) !Statement {
    statement := new_statement(StatementKind.Update)
    statement.table = expect_name(p, "a table name")?
    expect_word(p, "set")?
    statement.assignments = parse_assignments(p)?
    statement.query = parse_rows_of(p, statement.table)?
    statement.returning = parse_returning(p)?
    return statement
}

fn parse_insert(p *Parser) !Statement {
    statement := new_statement(StatementKind.Insert)
    expect_word(p, "into")?
    statement.table = expect_name(p, "a table name")?
    if p.token.kind == TokenKind.Symbol && p.token.text == "(" {
        statement.columns = parse_names(p)?
    }
    if accept_word(p, "default")? {
        expect_word(p, "values")?
        statement.lenient = true
        statement.tuples = append(statement.tuples, Tuple{exprs: []*Expr{}})
    } else if accept_word(p, "values")? {
        statement.tuples = parse_tuples(p)?
    } else {
        statement.query = parse_select(p)?
    }
    if accept_word(p, "on")? {
        expect_word(p, "conflict")?
        statement.has_conflict = true
        if p.token.kind == TokenKind.Symbol && p.token.text == "(" {
            statement.conflict = parse_names(p)?
        }
        expect_word(p, "do")?
        if !accept_word(p, "nothing")? {
            expect_word(p, "update")?
            expect_word(p, "set")?
            if len(statement.conflict) == 0 {
                p.message = "\"do update\" needs the columns of the conflict"
                return error.InvalidSQL
            }
            statement.assignments = parse_assignments(p)?
            if accept_word(p, "where")? {
                statement.conflict_condition = parse_expr(p)?
            }
        }
    }
    statement.returning = parse_returning(p)?
    return statement
}

fn parse_tuples(p *Parser) ![]Tuple {
    tuples := []Tuple{}
    for {
        expect_symbol(p, "(")?
        tuples = append(tuples, Tuple{exprs: parse_list(p)?})
        expect_symbol(p, ")")?
        if !accept_symbol(p, ",")? {
            break
        }
    }
    return tuples
}

fn parse_list(p *Parser) ![]*Expr {
    list := []*Expr{}
    for {
        list = append(list, parse_expr(p)?)
        if !accept_symbol(p, ",")? {
            break
        }
    }
    return list
}

fn parse_create(p *Parser) !Statement {
    if accept_word(p, "table")? {
        statement := new_statement(StatementKind.CreateTable)
        statement.lenient = accept_if(p, true)?
        statement.table = expect_name(p, "a table name")?
        expect_symbol(p, "(")?
        for {
            if !parse_table_rule(p, &statement)? {
                parse_column(p, &statement)?
            }
            if !accept_symbol(p, ",")? {
                break
            }
        }
        expect_symbol(p, ")")?
        return statement
    }
    statement := new_statement(StatementKind.CreateIndex)
    statement.unique = accept_word(p, "unique")?
    if !accept_word(p, "index")? {
        return unexpected(p, "table or index")
    }
    statement.lenient = accept_if(p, true)?
    statement.name = expect_name(p, "an index name")?
    expect_word(p, "on")?
    statement.table = expect_name(p, "a table name")?
    statement.columns = parse_names(p)?
    return statement
}

fn accept_if(p *Parser, negated bool) !bool {
    if !accept_word(p, "if")? {
        return false
    }
    if negated {
        expect_word(p, "not")?
    }
    expect_word(p, "exists")?
    return true
}

fn parse_drop(p *Parser) !Statement {
    if accept_word(p, "table")? {
        statement := new_statement(StatementKind.DropTable)
        statement.lenient = accept_if(p, false)?
        statement.table = expect_name(p, "a table name")?
        return statement
    }
    if !accept_word(p, "index")? {
        return unexpected(p, "table or index")
    }
    statement := new_statement(StatementKind.DropIndex)
    statement.lenient = accept_if(p, false)?
    statement.name = expect_name(p, "an index name")?
    return statement
}

fn parse_alter(p *Parser) !Statement {
    expect_word(p, "table")?
    table := expect_name(p, "a table name")?
    if accept_word(p, "add")? {
        accept_word(p, "column")?
        statement := new_statement(StatementKind.AddColumn)
        statement.table = table
        parse_column(p, &statement)?
        return statement
    }
    if !accept_word(p, "drop")? {
        return unexpected(p, "add or drop")
    }
    accept_word(p, "column")?
    statement := new_statement(StatementKind.DropColumn)
    statement.table = table
    statement.name = expect_name(p, "a column name")?
    return statement
}

// parse_table_rule reads a rule for more than one column.
fn parse_table_rule(p *Parser, statement *Statement) !bool {
    named := accept_word(p, "constraint")?
    if named {
        expect_name(p, "a constraint name")?
    }
    if accept_word(p, "primary")? {
        expect_word(p, "key")?
        statement.keys = append(statement.keys, Key{columns: parse_names(p)?, primary: true})
        return true
    }
    if accept_word(p, "unique")? {
        statement.keys = append(statement.keys, Key{columns: parse_names(p)?, primary: false})
        return true
    }
    if accept_word(p, "check")? {
        parse_check(p, statement)?
        return true
    }
    if accept_word(p, "foreign")? {
        expect_word(p, "key")?
        columns := parse_names(p)?
        expect_word(p, "references")?
        statement.references = append(statement.references, parse_reference(p, columns)?)
        return true
    }
    if named {
        return unexpected(p, "a constraint")
    }
    return false
}

fn parse_check(p *Parser, statement *Statement) !void {
    expect_symbol(p, "(")?
    statement.checks = append(statement.checks, parse_expr(p)?)
    expect_symbol(p, ")")?
}

fn parse_reference(p *Parser, columns []str) !Reference {
    reference := Reference{columns: clone(columns), table: expect_name(p, "a table name")?, on_delete: "restrict"}
    if p.token.kind == TokenKind.Symbol && p.token.text == "(" {
        reference.targets = parse_names(p)?
    }
    if accept_word(p, "on")? {
        expect_word(p, "delete")?
        if accept_word(p, "cascade")? {
            reference.on_delete = "cascade"
        } else if accept_word(p, "set")? {
            expect_word(p, "null")?
            reference.on_delete = "set null"
        } else if !accept_word(p, "restrict")? {
            return unexpected(p, "cascade, set null, or restrict")
        }
    }
    return reference
}

fn parse_type(p *Parser) !ColumnKind {
    if p.token.kind != TokenKind.Word {
        return unexpected(p, "a column type")
    }
    word := p.token.text
    kind := ColumnKind.Integer
    if word == "text" || word == "varchar" || word == "string" {
        kind = ColumnKind.Text
    } else if word == "boolean" || word == "bool" {
        kind = ColumnKind.Boolean
    } else if word == "decimal" || word == "numeric" || word == "real" {
        kind = ColumnKind.Decimal
    } else if word == "blob" || word == "bytea" {
        kind = ColumnKind.Blob
    } else if word != "integer" && word != "int" && word != "bigint" {
        return unexpected(p, "integer, text, boolean, decimal, or blob")
    }
    advance(p)?
    return kind
}

fn parse_column(p *Parser, statement *Statement) !void {
    name := expect_name(p, "a column name")?
    column := ColumnDefinition{name: name, kind: parse_type(p)?}
    for {
        if accept_word(p, "primary")? {
            expect_word(p, "key")?
            accept_word(p, "autoincrement")?
            column.primary = true
        } else if accept_word(p, "not")? {
            expect_word(p, "null")?
            column.not_null = true
        } else if accept_word(p, "null")? {
            column.not_null = false
        } else if accept_word(p, "unique")? {
            column.unique = true
        } else if accept_word(p, "default")? {
            column.default = parse_primary(p)?
        } else if accept_word(p, "check")? {
            parse_check(p, statement)?
        } else if accept_word(p, "references")? {
            statement.references = append(statement.references, parse_reference(p, []str{name})?)
        } else {
            break
        }
    }
    statement.definitions = append(statement.definitions, column)
}

fn parse_select(p *Parser) !*Select {
    p.depth += 1
    if p.depth > 100 {
        p.message = "the SQL is nested too deep"
        return error.InvalidSQL
    }
    recursive := false
    with := []With{}
    if accept_word(p, "with")? {
        recursive = accept_word(p, "recursive")?
        with = parse_with(p)?
    }
    query := parse_core(p)?
    query.with = with
    query.recursive = recursive
    for accept_word(p, "union")? {
        all := accept_word(p, "all")?
        query.unions = append(query.unions, Union{all: all, query: parse_core(p)?})
    }
    if accept_word(p, "order")? {
        expect_word(p, "by")?
        for {
            term := OrderTerm{expr: parse_expr(p)?}
            if accept_word(p, "desc")? {
                term.descending = true
            } else {
                accept_word(p, "asc")?
            }
            query.order = append(query.order, term)
            if !accept_symbol(p, ",")? {
                break
            }
        }
    }
    if accept_word(p, "limit")? {
        query.limit = parse_expr(p)?
    }
    if accept_word(p, "offset")? {
        query.offset = parse_expr(p)?
    }
    p.depth -= 1
    return query
}

fn parse_with(p *Parser) ![]With {
    with := []With{}
    for {
        name := expect_name(p, "a name")?
        columns := []str{}
        if p.token.kind == TokenKind.Symbol && p.token.text == "(" {
            columns = parse_names(p)?
        }
        expect_word(p, "as")?
        expect_symbol(p, "(")?
        with = append(with, With{name: name, columns: columns, query: parse_select(p)?})
        expect_symbol(p, ")")?
        if !accept_symbol(p, ",")? {
            break
        }
    }
    return with
}

fn parse_core(p *Parser) !*Select {
    query := &Select{sorted_by: -1}
    if accept_word(p, "values")? {
        tuples := parse_tuples(p)?
        for i := 0; i < len(tuples); i += 1 {
            part := &Select{sorted_by: -1}
            for j := 0; j < len(tuples[i].exprs); j += 1 {
                part.projections = append(part.projections, Projection{expr: clone(tuples[i].exprs[j]), alias: "column${j + 1}"})
            }
            if i == 0 {
                query = part
            } else {
                query.unions = append(query.unions, Union{all: true, query: part})
            }
        }
        return query
    }
    expect_word(p, "select")?
    if accept_word(p, "distinct")? {
        query.distinct = true
    } else {
        accept_word(p, "all")?
    }
    query.projections = parse_projections(p)?
    if accept_word(p, "from")? {
        parse_from(p, query)?
    }
    if accept_word(p, "where")? {
        query.condition = parse_expr(p)?
    }
    if accept_word(p, "group")? {
        expect_word(p, "by")?
        query.group = parse_list(p)?
    }
    if accept_word(p, "having")? {
        query.having = parse_expr(p)?
    }
    return query
}

fn parse_projections(p *Parser) ![]Projection {
    out := []Projection{}
    for {
        if accept_symbol(p, "*")? {
            out = append(out, Projection{star: true})
        } else {
            start := p.token.start
            expr := parse_expr(p)?
            if expr.star && expr.kind == ExprKind.Column {
                out = append(out, Projection{star: true, table: expr.table})
            } else {
                alias := p.sql[start:p.end]
                if expr.kind == ExprKind.Column {
                    alias = expr.name
                }
                if accept_word(p, "as")? || at_name(p) {
                    alias = expect_name(p, "a name")?
                }
                out = append(out, Projection{expr: expr, alias: alias})
            }
        }
        if !accept_symbol(p, ",")? {
            break
        }
    }
    return out
}

fn parse_from(p *Parser, query *Select) !void {
    query.from = append(query.from, parse_source(p)?)
    for {
        if accept_symbol(p, ",")? {
            query.from = append(query.from, parse_source(p)?)
            continue
        }
        left := accept_word(p, "left")?
        needs_on := true
        if left {
            accept_word(p, "outer")?
        } else if accept_word(p, "cross")? {
            needs_on = false
        } else {
            accept_word(p, "inner")?
        }
        if at_word(p, "right") || at_word(p, "full") || at_word(p, "natural") {
            return unexpected(p, "join, left join, or cross join")
        }
        if !at_word(p, "join") {
            if left || !needs_on {
                return unexpected(p, "join")
            }
            return
        }
        advance(p)?
        source := parse_source(p)?
        source.is_left = left
        if needs_on {
            expect_word(p, "on")?
            source.on = parse_expr(p)?
        }
        query.from = append(query.from, source)
    }
}

fn parse_source(p *Parser) !From {
    source := From{}
    if accept_symbol(p, "(")? {
        source.query = parse_select(p)?
        expect_symbol(p, ")")?
    } else {
        source.table = expect_name(p, "a table name")?
        source.alias = source.table
    }
    if accept_word(p, "as")? || at_name(p) {
        source.alias = expect_name(p, "a name")?
    }
    return source
}

fn parse_expr(p *Parser) !*Expr {
    p.depth += 1
    if p.depth > 100 {
        p.message = "the SQL is nested too deep"
        return error.InvalidSQL
    }
    e := parse_and(p)?
    if at_word(p, "or") {
        any := new_expr(ExprKind.Or)
        any.args = append(any.args, e)
        for accept_word(p, "or")? {
            any.args = append(any.args, parse_and(p)?)
        }
        p.depth -= 1
        return any
    }
    p.depth -= 1
    return e
}

fn parse_and(p *Parser) !*Expr {
    e := parse_not(p)?
    if at_word(p, "and") {
        all := new_expr(ExprKind.And)
        all.args = append(all.args, e)
        for accept_word(p, "and")? {
            all.args = append(all.args, parse_not(p)?)
        }
        return all
    }
    return e
}

fn parse_not(p *Parser) !*Expr {
    negated := false
    for accept_word(p, "not")? {
        negated = !negated
    }
    e := parse_compare(p)?
    if negated {
        return with_one(ExprKind.Not, e)
    }
    return e
}

fn with_one(kind ExprKind, move arg *Expr) *Expr {
    e := new_expr(kind)
    e.args = append(e.args, arg)
    return e
}

fn with_two(kind ExprKind, name str, move first *Expr, move second *Expr) *Expr {
    e := new_expr(kind)
    e.name = name
    e.args = append(e.args, first)
    e.args = append(e.args, second)
    return e
}

fn parse_compare(p *Parser) !*Expr {
    e := parse_sum(p)?
    for {
        if p.token.kind == TokenKind.Symbol {
            symbol := p.token.text
            if symbol == "==" {
                symbol = "="
            }
            if symbol == "!=" {
                symbol = "<>"
            }
            if symbol != "=" && symbol != "<>" && symbol != "<" && symbol != "<=" && symbol != ">" && symbol != ">=" {
                return e
            }
            advance(p)?
            e = with_two(ExprKind.Compare, symbol, e, parse_sum(p)?)
            continue
        }
        if accept_word(p, "is")? {
            negated := accept_word(p, "not")?
            if accept_word(p, "null")? {
                e = with_one(ExprKind.IsNull, e)
            } else {
                if accept_word(p, "distinct")? {
                    expect_word(p, "from")?
                    negated = !negated
                }
                e = with_two(ExprKind.IsSame, "is", e, parse_sum(p)?)
            }
            e.negated = negated
            continue
        }
        negated := accept_word(p, "not")?
        if accept_word(p, "like")? {
            e = with_two(ExprKind.Like, "like", e, parse_sum(p)?)
        } else if accept_word(p, "between")? {
            e = with_two(ExprKind.Between, "between", e, parse_sum(p)?)
            expect_word(p, "and")?
            e.args = append(e.args, parse_sum(p)?)
        } else if accept_word(p, "in")? {
            expect_symbol(p, "(")?
            if at_word(p, "select") || at_word(p, "with") || at_word(p, "values") {
                e = with_one(ExprKind.InQuery, e)
                e.query = parse_select(p)?
            } else {
                e = with_one(ExprKind.In, e)
                if p.token.text != ")" {
                    list := parse_list(p)?
                    for i := 0; i < len(list); i += 1 {
                        e.args = append(e.args, clone(list[i]))
                    }
                }
            }
            expect_symbol(p, ")")?
        } else if negated {
            return unexpected(p, "like, between, or in")
        } else {
            return e
        }
        e.negated = negated
    }
    return e
}

fn parse_sum(p *Parser) !*Expr {
    e := parse_product(p)?
    for p.token.kind == TokenKind.Symbol && (p.token.text == "+" || p.token.text == "-" || p.token.text == "||") {
        symbol := p.token.text
        advance(p)?
        kind := ExprKind.Arithmetic
        if symbol == "||" {
            kind = ExprKind.Join
        }
        e = with_two(kind, symbol, e, parse_product(p)?)
    }
    return e
}

fn parse_product(p *Parser) !*Expr {
    e := parse_primary(p)?
    for p.token.kind == TokenKind.Symbol && (p.token.text == "*" || p.token.text == "/" || p.token.text == "%") {
        symbol := p.token.text
        advance(p)?
        e = with_two(ExprKind.Arithmetic, symbol, e, parse_primary(p)?)
    }
    return e
}

fn parse_number(p *Parser, negative bool) !*Expr {
    text := p.token.text
    if negative {
        text = "-" + text
    }
    advance(p)?
    if strings.contains(text, ".") {
        number := number_from_text(text) or |err| {
            p.message = "the number ${text} has more than 18 digits"
            return error.InvalidSQL
        }
        return literal(Value.Decimal(number_to_text(number)))
    }
    value := strings.parse_i64(text) or |err| {
        p.message = "the number ${text} is out of range"
        return error.InvalidSQL
    }
    return literal(Value.Integer(value))
}

fn parse_primary(p *Parser) !*Expr {
    kind := p.token.kind
    text := p.token.text
    if kind == TokenKind.Number {
        return parse_number(p, false)
    }
    if kind == TokenKind.Text {
        advance(p)?
        return literal(Value.Text(text))
    }
    if kind == TokenKind.Blob {
        advance(p)?
        return literal(Value.Blob(text))
    }
    if kind == TokenKind.Parameter {
        return parse_parameter(p)
    }
    if kind == TokenKind.Symbol && text == "-" {
        advance(p)?
        if p.token.kind == TokenKind.Number {
            return parse_number(p, true)
        }
        return with_one(ExprKind.Negate, parse_nested_primary(p)?)
    }
    if kind == TokenKind.Symbol && text == "+" {
        advance(p)?
        return parse_nested_primary(p)
    }
    if kind == TokenKind.Symbol && text == "(" {
        advance(p)?
        if at_word(p, "select") || at_word(p, "with") || at_word(p, "values") {
            e := new_expr(ExprKind.Query)
            e.query = parse_select(p)?
            expect_symbol(p, ")")?
            return e
        }
        e := parse_expr(p)?
        expect_symbol(p, ")")?
        return e
    }
    if kind == TokenKind.Word {
        if text == "null" {
            advance(p)?
            return literal(Value.Null)
        }
        if text == "true" || text == "false" {
            advance(p)?
            return literal(Value.Boolean(text == "true"))
        }
        if text == "case" {
            return parse_case(p)
        }
        if text == "exists" {
            advance(p)?
            expect_symbol(p, "(")?
            e := new_expr(ExprKind.Exists)
            e.query = parse_select(p)?
            expect_symbol(p, ")")?
            return e
        }
    }
    if !at_name(p) {
        return unexpected(p, "a value")
    }
    advance(p)?
    if kind == TokenKind.Word && p.token.kind == TokenKind.Symbol && p.token.text == "(" {
        return parse_call(p, text)
    }
    e := new_expr(ExprKind.Column)
    e.name = text
    if accept_symbol(p, ".")? {
        e.table = text
        if accept_symbol(p, "*")? {
            e.star = true
            return e
        }
        e.name = expect_name(p, "a column name")?
    }
    return e
}

fn parse_nested_primary(p *Parser) !*Expr {
    p.depth += 1
    if p.depth > 100 {
        p.message = "the SQL is nested too deep"
        return error.InvalidSQL
    }
    e := parse_primary(p)?
    p.depth -= 1
    return e
}

fn parse_parameter(p *Parser) !*Expr {
    e := new_expr(ExprKind.Parameter)
    e.index = p.parameters
    if len(p.token.text) > 0 {
        if len(p.token.text) > 4 {
            return unexpected(p, "a smaller parameter number")
        }
        number := i64_to_i32(strings.parse_i64(p.token.text)?)
        if number == 0 {
            return unexpected(p, "a parameter number from 1")
        }
        e.index = number - 1
    }
    if e.index >= p.parameters {
        p.parameters = e.index + 1
    }
    advance(p)?
    return e
}

fn parse_call(p *Parser, name str) !*Expr {
    advance(p)?
    if name == "cast" {
        e := with_one(ExprKind.Cast, parse_expr(p)?)
        expect_word(p, "as")?
        e.name = p.token.text
        parse_type(p)?
        expect_symbol(p, ")")?
        return e
    }
    e := new_expr(ExprKind.Call)
    e.name = name
    if accept_symbol(p, "*")? {
        e.star = true
    } else if !(p.token.kind == TokenKind.Symbol && p.token.text == ")") {
        e.distinct = accept_word(p, "distinct")?
        e.args = parse_list(p)?
    }
    expect_symbol(p, ")")?
    return e
}

// parse_case puts the operand first, then pairs of a condition and a result, and
// then the "else" value.
fn parse_case(p *Parser) !*Expr {
    advance(p)?
    e := new_expr(ExprKind.Case)
    if !at_word(p, "when") {
        e.has_operand = true
        e.args = append(e.args, parse_expr(p)?)
    }
    for accept_word(p, "when")? {
        e.args = append(e.args, parse_expr(p)?)
        expect_word(p, "then")?
        e.args = append(e.args, parse_expr(p)?)
    }
    if len(e.args) < 2 {
        return unexpected(p, "when")
    }
    if accept_word(p, "else")? {
        e.has_else = true
        e.args = append(e.args, parse_expr(p)?)
    }
    expect_word(p, "end")?
    return e
}
