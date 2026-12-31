package sql

import "std/strings"

// Pending is a reference to check when the statement has done all its changes.
struct Pending {
    child i32
    foreign i32
    key []Value
    // The row with the reference changed, and not the row that it names.
    from_child bool
}

struct Written {
    values []Value
    id i64
}

struct Work {
    pending []Pending
    query *Select
    result Result
}

fn needs_table(db *State, ctx *Context, name str) !i32 {
    t := find_table(db, name)
    if t < 0 {
        return wrong(ctx, "no such table: ${name}")
    }
    return t
}

fn needs_column(db *State, ctx *Context, t i32, name str) !i32 {
    column := find_column(&db.tables[t], name)
    if column < 0 {
        return wrong(ctx, "the table ${db.tables[t].name} has no column ${name}")
    }
    return column
}

fn needs_columns(db *State, ctx *Context, t i32, names []str) ![]i32 {
    columns := []i32{}
    for i := 0; i < len(names); i += 1 {
        columns = append(columns, needs_column(db, ctx, t, names[i])?)
    }
    return columns
}

fn run_statement(db *State, ctx *Context, statement *Statement) !Result {
    kind := statement.kind
    if kind == StatementKind.Query {
        return run_select(db, ctx, statement.query)
    }
    if kind == StatementKind.Insert || kind == StatementKind.Update || kind == StatementKind.Delete {
        work := Work{query: &Select{sorted_by: -1, projections: clone(statement.returning)}}
        if kind == StatementKind.Insert {
            insert_rows(db, ctx, statement, &work)?
        } else if kind == StatementKind.Update {
            update_rows(db, ctx, statement, &work)?
        } else {
            delete_rows(db, ctx, statement, &work)?
        }
        check_references(db, ctx, &work)?
        return clone(work.result)
    }
    if kind == StatementKind.CreateTable {
        create_table(db, ctx, statement)?
    } else if kind == StatementKind.DropTable {
        drop_table(db, ctx, statement)?
    } else if kind == StatementKind.CreateIndex {
        create_index(db, ctx, statement)?
    } else if kind == StatementKind.DropIndex {
        drop_index(db, ctx, statement)?
    } else if kind == StatementKind.AddColumn {
        add_column(db, ctx, statement)?
    } else {
        drop_column(db, ctx, statement)?
    }
    return Result{changed: 0}
}

fn schema_text(text str) str {
    return "S" + sized(text)
}

// resolve_alone resolves an expression that is not part of a query.
fn resolve_alone(ctx *Context, e *Expr) !void {
    none := []*Expr{}
    resolve(ctx, e, &none, 0, true)?
}

fn has_query(e *Expr) bool {
    if e.query != nil {
        return true
    }
    for i := 0; i < len(e.args); i += 1 {
        if has_query(e.args[i]) {
            return true
        }
    }
    return false
}

fn uses_column(e *Expr, column i32) bool {
    if e.kind == ExprKind.Slot && e.index == column {
        return true
    }
    for i := 0; i < len(e.args); i += 1 {
        if uses_column(e.args[i], column) {
            return true
        }
    }
    return false
}

fn new_column(db *State, ctx *Context, definition *ColumnDefinition) !Column {
    column := Column{name: definition.name, kind: definition.kind, not_null: definition.not_null, missing: Value.Null}
    if definition.default != nil {
        if has_query(definition.default) {
            return wrong(ctx, "a default value cannot have a query")
        }
        ctx.depth = 0
        resolve_alone(ctx, definition.default)?
        column.default = clone(definition.default)
    }
    return column
}

fn create_table(db *State, ctx *Context, statement *Statement) !void {
    if find_table(db, statement.table) >= 0 {
        if statement.lenient {
            return
        }
        return wrong(ctx, "the table ${statement.table} exists already")
    }
    table := Table{name: statement.table, id_column: -1, next_id: 1}
    table.indexes = append(table.indexes, Index{})
    keys := clone(statement.keys)
    for i := 0; i < len(statement.definitions); i += 1 {
        definition := &statement.definitions[i]
        if find_column(&table, definition.name) >= 0 {
            return wrong(ctx, "the column ${definition.name} is there twice")
        }
        table.columns = append(table.columns, new_column(db, ctx, definition)?)
        if definition.primary || definition.unique {
            keys = append(keys, Key{columns: []str{definition.name}, primary: definition.primary})
        }
    }
    if len(table.columns) == 0 {
        return wrong(ctx, "a table needs a column")
    }
    primaries := 0
    for i := 0; i < len(keys); i += 1 {
        columns := []i32{}
        for c := 0; c < len(keys[i].columns); c += 1 {
            column := find_column(&table, keys[i].columns[c])
            if column < 0 {
                return wrong(ctx, "no such column: ${keys[i].columns[c]}")
            }
            columns = append(columns, column)
            if keys[i].primary {
                table.columns[column].not_null = true
            }
        }
        if keys[i].primary {
            primaries += 1
            if primaries > 1 {
                return wrong(ctx, "a table can have only one primary key")
            }
            if len(columns) == 1 && table.columns[columns[0]].kind == ColumnKind.Integer {
                table.id_column = columns[0]
                continue
            }
        }
        table.indexes = append(table.indexes, Index{columns: columns, unique: true})
    }
    ctx.depth = 0
    push_source(ctx, Source{name: table.name, scope: 0, table: -1, columns: table_columns(&table), current: 0})
    for i := 0; i < len(statement.checks); i += 1 {
        if has_query(statement.checks[i]) {
            return wrong(ctx, "a check cannot have a query")
        }
        resolve_alone(ctx, statement.checks[i])?
        table.checks = append(table.checks, clone(statement.checks[i]))
    }
    ctx.depth = 0
    table.history = append(table.history, statement.text)
    db.tables = append(db.tables, table)
    t := len(db.tables) - 1
    record(db, Undo{kind: UndoKind.CreateTable, table: t}, schema_text(statement.text))
    add_references(db, ctx, t, statement)?
}

fn add_references(db *State, ctx *Context, t i32, statement *Statement) !void {
    for i := 0; i < len(statement.references); i += 1 {
        reference := &statement.references[i]
        parent := needs_table(db, ctx, reference.table)?
        columns := needs_columns(db, ctx, t, reference.columns)?
        targets := clone(reference.targets)
        if len(targets) == 0 {
            targets = primary_key(&db.tables[parent])
        }
        key := needs_columns(db, ctx, parent, targets)?
        if len(key) != len(columns) || len(key) == 0 || !is_key(&db.tables[parent], key) {
            return wrong(ctx, "a reference to ${reference.table} needs the columns of a primary key or unique index")
        }
        db.tables[t].foreign = append(db.tables[t].foreign, ForeignKey{columns: columns, table: reference.table, targets: targets, on_delete: reference.on_delete})
    }
}

fn primary_key(table *Table) []str {
    names := []str{}
    if table.id_column >= 0 {
        return append(names, table.columns[table.id_column].name)
    }
    if len(table.indexes) > 1 {
        for i := 0; i < len(table.indexes[1].columns); i += 1 {
            names = append(names, table.columns[table.indexes[1].columns[i]].name)
        }
    }
    return names
}

fn same_columns(a []i32, b []i32) bool {
    if len(a) != len(b) {
        return false
    }
    for i := 0; i < len(a); i += 1 {
        if a[i] != b[i] {
            return false
        }
    }
    return true
}

fn is_key(table *Table, columns []i32) bool {
    if len(columns) == 1 && columns[0] == table.id_column {
        return true
    }
    for i := 1; i < len(table.indexes); i += 1 {
        if table.indexes[i].unique && !table.indexes[i].dropped && same_columns(table.indexes[i].columns, columns) {
            return true
        }
    }
    return false
}

fn drop_table(db *State, ctx *Context, statement *Statement) !void {
    t := find_table(db, statement.table)
    if t < 0 && statement.lenient {
        return
    }
    t = needs_table(db, ctx, statement.table)?
    for i := 0; i < len(db.tables); i += 1 {
        for f := 0; f < len(db.tables[i].foreign) && i != t && !db.tables[i].dropped; f += 1 {
            if db.tables[i].foreign[f].table == statement.table {
                return fail(ctx, error.Constraint, "the table ${db.tables[i].name} refers to ${statement.table}")
            }
        }
    }
    db.tables[t].dropped = true
    record(db, Undo{kind: UndoKind.DropTable, table: t}, schema_text(statement.text))
}

struct Found {
    table i32
    index i32
}

fn find_index(db *State, name str) Found {
    for t := 0; t < len(db.tables); t += 1 {
        for i := 1; i < len(db.tables[t].indexes) && !db.tables[t].dropped; i += 1 {
            if db.tables[t].indexes[i].name == name && !db.tables[t].indexes[i].dropped {
                return Found{table: t, index: i}
            }
        }
    }
    return Found{table: -1, index: -1}
}

fn create_index(db *State, ctx *Context, statement *Statement) !void {
    if find_index(db, statement.name).table >= 0 {
        if statement.lenient {
            return
        }
        return wrong(ctx, "the index ${statement.name} exists already")
    }
    t := needs_table(db, ctx, statement.table)?
    columns := needs_columns(db, ctx, t, statement.columns)?
    table := &db.tables[t]
    table.indexes = append(table.indexes, Index{name: statement.name, columns: columns, unique: statement.unique})
    which := len(table.indexes) - 1
    table.history = append(table.history, statement.text)
    record(db, Undo{kind: UndoKind.CreateIndex, table: t, index: which}, schema_text(statement.text))
    table = &db.tables[t]
    for cursor := (Cursor{block: 0, at: 0}); cursor.block < table.indexes[0].used; cursor = next_cursor(table, 0, cursor) {
        step(ctx)?
        place := place_at(table, 0, cursor)
        if statement.unique && conflicting(table, which, index_key(table, which, place)) >= 0 {
            return not_unique(ctx, table, which)
        }
        index_add(table, which, place)
    }
}

fn drop_index(db *State, ctx *Context, statement *Statement) !void {
    found := find_index(db, statement.name)
    if found.table < 0 {
        if statement.lenient {
            return
        }
        return wrong(ctx, "no such index: ${statement.name}")
    }
    table := &db.tables[found.table]
    table.indexes[found.index].dropped = true
    table.history = append(table.history, statement.text)
    record(db, Undo{kind: UndoKind.DropIndex, table: found.table, index: found.index}, schema_text(statement.text))
    table = &db.tables[found.table]
    for t := 0; t < len(db.tables); t += 1 {
        for f := 0; f < len(db.tables[t].foreign) && !db.tables[t].dropped; f += 1 {
            if db.tables[t].foreign[f].table == table.name &&
                !is_key(table, needs_columns(db, ctx, found.table, db.tables[t].foreign[f].targets)?) {
                return fail(ctx, error.Constraint, "the table ${db.tables[t].name} refers to the columns of ${statement.name}")
            }
        }
    }
}

fn add_column(db *State, ctx *Context, statement *Statement) !void {
    t := needs_table(db, ctx, statement.table)?
    definition := &statement.definitions[0]
    if find_column(&db.tables[t], definition.name) >= 0 {
        return wrong(ctx, "the column ${definition.name} exists already")
    }
    if definition.primary || definition.unique || len(statement.checks) > 0 || len(statement.references) > 0 {
        return wrong(ctx, "a new column cannot have a primary key, unique, check, or references")
    }
    column := new_column(db, ctx, definition)?
    if column.default != nil {
        if column.default.kind != ExprKind.Literal {
            return wrong(ctx, "the default value of a new column must be a constant")
        }
        column.missing = fit(ctx, column, column.default.value)?
    }
    if column.not_null && is_null(column.missing) {
        return wrong(ctx, "a new column with not null needs a default value")
    }
    table := &db.tables[t]
    table.columns = append(table.columns, column)
    table.history = append(table.history, statement.text)
    record(db, Undo{kind: UndoKind.AddColumn, table: t, index: len(table.columns) - 1}, schema_text(statement.text))
}

fn drop_column(db *State, ctx *Context, statement *Statement) !void {
    t := needs_table(db, ctx, statement.table)?
    column := needs_column(db, ctx, t, statement.name)?
    table := &db.tables[t]
    used := column == table.id_column
    for i := 1; i < len(table.indexes); i += 1 {
        used = used || !table.indexes[i].dropped && has_column(table.indexes[i].columns, column)
    }
    for i := 0; i < len(table.foreign); i += 1 {
        used = used || has_column(table.foreign[i].columns, column)
    }
    for i := 0; i < len(table.checks); i += 1 {
        used = used || uses_column(table.checks[i], column)
    }
    if used {
        return fail(ctx, error.Constraint, "a key, index, check, or reference uses the column ${statement.name}")
    }
    table.columns[column].dropped = true
    table.history = append(table.history, statement.text)
    record(db, Undo{kind: UndoKind.DropColumn, table: t, index: column}, schema_text(statement.text))
}

fn has_column(columns []i32, column i32) bool {
    for i := 0; i < len(columns); i += 1 {
        if columns[i] == column {
            return true
        }
    }
    return false
}

// fit gives a value the type of its column, or fails.
fn fit(ctx *Context, column Column, value Value) !Value {
    rank := type_rank(value)
    if rank == 0 {
        return Value.Null
    }
    ok := false
    if column.kind == ColumnKind.Decimal {
        if rank == 2 {
            return Value.Decimal(number_to_text(number_of(value)?))
        }
    } else if column.kind == ColumnKind.Integer {
        ok = is_integer(value)
    } else if column.kind == ColumnKind.Text {
        ok = rank == 3
    } else if column.kind == ColumnKind.Blob {
        ok = rank == 4
    } else {
        ok = rank == 1
    }
    if !ok {
        return fail(ctx, error.TypeMismatch, "the column ${column.name} cannot hold a value of type ${type_name(value)}")
    }
    return clone(value)
}

// conflicting returns the row that has the key already, or -1.
fn conflicting(table *Table, which i32, key []Value) i32 {
    for i := 0; i < len(key); i += 1 {
        if is_null(key[i]) {
            return -1
        }
    }
    place := place_at(table, which, seek(table, which, key, false, 0, false))
    if place >= 0 && compare_place(table, which, place, key, false, 0) == 0 {
        return place
    }
    return -1
}

fn not_unique(ctx *Context, table *Table, which i32) error {
    names := []str{}
    for i := 0; i < len(table.indexes[which].columns); i += 1 {
        names = append(names, table.columns[table.indexes[which].columns[i]].name)
    }
    if which == 0 {
        names = append(names, table.columns[table.id_column].name)
    }
    return fail(ctx, error.Constraint, "not unique: ${table.name} (${strings.join(names, ", ")})")
}

fn pick(values []Value, columns []i32) []Value {
    out := []Value{}
    for i := 0; i < len(columns); i += 1 {
        out = append(out, clone(values[columns[i]]))
    }
    return out
}

// check_values checks the rules that need only the row.
fn check_values(db *State, ctx *Context, t i32, values []Value) !void {
    table := &db.tables[t]
    for i := 0; i < len(table.columns); i += 1 {
        if table.columns[i].not_null && !table.columns[i].dropped && is_null(values[i]) {
            return fail(ctx, error.Constraint, "the column ${table.name}.${table.columns[i].name} cannot be null")
        }
    }
    if len(table.checks) == 0 {
        return
    }
    blank := State{clock: clone(db.clock)}
    alone := Context{}
    push_source(&alone, Source{name: "", table: -1, rows: []Row{Row{columns: []str{}, values: clone(values)}}, current: 0})
    for i := 0; i < len(table.checks); i += 1 {
        value := eval(&blank, &alone, table.checks[i]) or |err| {
            ctx.message = alone.message
            return err
        }
        if !is_null(value) && !is_true(ctx, value)? {
            return fail(ctx, error.Constraint, "a check of ${table.name} failed")
        }
    }
}

struct Clash {
    // The index with the conflict, or -1.
    index i32
    place i32
}

fn find_clash(table *Table, id i64, values []Value) Clash {
    if table.id_column >= 0 {
        place := find_id(table, id)
        if place >= 0 {
            return Clash{index: 0, place: place}
        }
    }
    for i := 1; i < len(table.indexes); i += 1 {
        if table.indexes[i].unique && !table.indexes[i].dropped {
            place := conflicting(table, i, pick(values, table.indexes[i].columns))
            if place >= 0 {
                return Clash{index: i, place: place}
            }
        }
    }
    return Clash{index: -1, place: -1}
}

// note_references remembers the references of a new row.
fn note_references(db *State, t i32, values []Value, work *Work) void {
    for i := 0; i < len(db.tables[t].foreign); i += 1 {
        work.pending = append(work.pending, Pending{child: t, foreign: i, key: pick(values, db.tables[t].foreign[i].columns), from_child: true})
    }
}

fn check_references(db *State, ctx *Context, work *Work) !void {
    for i := 0; i < len(work.pending); i += 1 {
        step(ctx)?
        pending := &work.pending[i]
        foreign := &db.tables[pending.child].foreign[pending.foreign]
        unknown := false
        for k := 0; k < len(pending.key); k += 1 {
            unknown = unknown || is_null(pending.key[k])
        }
        if unknown {
            continue
        }
        parent := needs_table(db, ctx, foreign.table)?
        columns := needs_columns(db, ctx, parent, foreign.targets)?
        if len(matching(db, ctx, parent, columns, pending.key, 1)?) > 0 {
            continue
        }
        if pending.from_child {
            return fail(ctx, error.Constraint, "${db.tables[pending.child].name} refers to a row that ${foreign.table} does not have")
        }
        if len(matching(db, ctx, pending.child, foreign.columns, pending.key, 1)?) > 0 {
            return fail(ctx, error.Constraint, "a row of ${db.tables[pending.child].name} refers to a row of ${foreign.table} that goes away")
        }
    }
}

// matching returns the ids of the rows with these values.
fn matching(db *State, ctx *Context, t i32, columns []i32, key []Value, limit i32) ![]i64 {
    table := &db.tables[t]
    ids := []i64{}
    if len(columns) == 1 && columns[0] == table.id_column {
        if is_integer(key[0]) && find_id(table, whole(key[0])) >= 0 {
            ids = append(ids, whole(key[0]))
        }
        return ids
    }
    for i := 1; i < len(table.indexes); i += 1 {
        if table.indexes[i].dropped || len(table.indexes[i].columns) < len(columns) ||
            !same_columns(table.indexes[i].columns[:len(columns)], columns) {
            continue
        }
        for cursor := seek(table, i, key, false, 0, false); len(ids) < limit; cursor = next_cursor(table, i, cursor) {
            place := place_at(table, i, cursor)
            if place < 0 || compare_place(table, i, place, key, false, 0) != 0 {
                break
            }
            ids = append(ids, table.rows[place].id)
        }
        return ids
    }
    for cursor := (Cursor{block: 0, at: 0}); cursor.block < table.indexes[0].used && len(ids) < limit; cursor = next_cursor(table, 0, cursor) {
        step(ctx)?
        place := place_at(table, 0, cursor)
        same := true
        for c := 0; c < len(columns) && same; c += 1 {
            same = compare_values(column_value(table, place, columns[c]), key[c]) == 0
        }
        if same {
            ids = append(ids, table.rows[place].id)
        }
    }
    return ids
}

// row_values returns a value for each column, also for the ones added later.
fn row_values(table *Table, place i32) []Value {
    values := []Value{}
    for i := 0; i < len(table.columns); i += 1 {
        values = append(values, column_value(table, place, i))
    }
    return values
}

// return_row adds the "returning" values of a row that is in the table now.
fn return_row(db *State, ctx *Context, t i32, place i32, work *Work) !void {
    work.result.changed += 1
    if len(work.query.projections) == 0 {
        return
    }
    depth := ctx.depth
    ctx.depth = 0
    source := table_source(db, ctx, t, db.tables[t].name)
    source.current = place
    push_source(ctx, source)
    if !work.query.resolved {
        prepare(db, ctx, work.query, 0)?
        if len(work.query.aggregates) > 0 {
            return wrong(ctx, "returning cannot have an aggregate")
        }
        work.result.columns = clone(work.query.names)
    }
    values := []Value{}
    for i := 0; i < len(work.query.outputs); i += 1 {
        values = append(values, eval(db, ctx, work.query.outputs[i])?)
    }
    charge(ctx, values)?
    work.result.rows = append(work.result.rows, Row{columns: clone(work.result.columns), values: values})
    ctx.depth = depth
}

fn insert_rows(db *State, ctx *Context, statement *Statement, work *Work) !void {
    t := needs_table(db, ctx, statement.table)?
    columns := []i32{}
    if len(statement.columns) > 0 {
        columns = needs_columns(db, ctx, t, statement.columns)?
        for i := 0; i < len(columns); i += 1 {
            if has_column(columns[:i], columns[i]) {
                return wrong(ctx, "the column ${statement.columns[i]} is there twice")
            }
        }
    } else if !statement.lenient {
        for i := 0; i < len(db.tables[t].columns); i += 1 {
            if !db.tables[t].columns[i].dropped {
                columns = append(columns, i)
            }
        }
    }
    given := []Row{}
    if statement.query != nil {
        result := run_select(db, ctx, statement.query)?
        if len(result.columns) != len(columns) {
            return wrong(ctx, "the query has ${len(result.columns)} columns, but the insert has ${len(columns)}")
        }
        given = clone(result.rows)
    }
    for i := 0; i < len(statement.tuples); i += 1 {
        if len(statement.tuples[i].exprs) != len(columns) {
            return wrong(ctx, "a row has ${len(statement.tuples[i].exprs)} values, but the insert has ${len(columns)} columns")
        }
        values := []Value{}
        for j := 0; j < len(columns); j += 1 {
            ctx.depth = 0
            resolve_alone(ctx, statement.tuples[i].exprs[j])?
            values = append(values, eval(db, ctx, statement.tuples[i].exprs[j])?)
        }
        given = append(given, Row{columns: []str{}, values: values})
    }

    target := []i32{}
    if len(statement.conflict) > 0 {
        target = needs_columns(db, ctx, t, statement.conflict)?
        if !is_key(&db.tables[t], target) {
            return wrong(ctx, "on conflict needs the columns of a primary key or unique index")
        }
    }
    resolved := false
    for i := 0; i < len(given); i += 1 {
        step(ctx)?
        values := complete(db, ctx, t, columns, given[i].values)?
        table := &db.tables[t]
        id := table.next_id
        if table.id_column >= 0 {
            if is_null(values[table.id_column]) {
                values[table.id_column] = Value.Integer(id)
            }
            id = whole(values[table.id_column])
        }
        check_values(db, ctx, t, values)?
        table = &db.tables[t]
        clash := find_clash(table, id, values)
        if clash.index < 0 {
            note_references(db, t, values, work)
            return_row(db, ctx, t, insert_stored(db, t, id, values), work)?
            continue
        }
        found := clone(table.indexes[clash.index].columns)
        if clash.index == 0 {
            found = append(found, table.id_column)
        }
        if !statement.has_conflict || len(target) > 0 && !same_columns(found, target) {
            return not_unique(ctx, table, clash.index)
        }
        if len(statement.assignments) == 0 {
            continue
        }
        ctx.depth = 0
        excluded := []Row{Row{columns: []str{}, values: clone(values)}}
        push_source(ctx, Source{name: "excluded", scope: ctx.scope - 1, table: -1, columns: table_columns(&db.tables[t]), rows: excluded, current: 0})
        source := table_source(db, ctx, t, statement.table)
        source.current = clash.place
        push_source(ctx, source)
        if !resolved {
            resolve_assignments(ctx, statement)?
            resolved = true
        }
        if statement.conflict_condition != nil && !is_true(ctx, eval(db, ctx, statement.conflict_condition)?)? {
            continue
        }
        written := assigned(db, ctx, t, clash.place, statement.assignments)?
        replace_row(db, ctx, t, clash.place, written, work)?
    }
}

// complete puts the given values in the order of the table and adds the defaults.
fn complete(db *State, ctx *Context, t i32, columns []i32, given []Value) ![]Value {
    values := []Value{}
    blank := State{}
    table := &db.tables[t]
    for i := 0; i < len(table.columns); i += 1 {
        value := Value.Null
        from := -1
        for c := 0; c < len(columns); c += 1 {
            if columns[c] == i {
                from = c
            }
        }
        if from >= 0 {
            value = fit(ctx, table.columns[i], given[from])?
        } else if table.columns[i].default != nil && !table.columns[i].dropped {
            value = fit(ctx, table.columns[i], eval(&blank, ctx, table.columns[i].default)?)?
        }
        values = append(values, value)
    }
    return values
}

fn resolve_assignments(ctx *Context, statement *Statement) !void {
    for i := 0; i < len(statement.assignments); i += 1 {
        resolve_alone(ctx, statement.assignments[i].value)?
    }
    if statement.conflict_condition != nil {
        resolve_alone(ctx, statement.conflict_condition)?
    }
}

// assigned returns the row with its new values. It does not change the table.
fn assigned(db *State, ctx *Context, t i32, place i32, assignments []Assignment) !Written {
    values := row_values(&db.tables[t], place)
    for i := 0; i < len(assignments); i += 1 {
        column := needs_column(db, ctx, t, assignments[i].column)?
        value := eval(db, ctx, assignments[i].value)?
        fitted := fit(ctx, db.tables[t].columns[column], value)?
        values[column] = fitted
    }
    id := db.tables[t].rows[place].id
    check_values(db, ctx, t, values)?
    if db.tables[t].id_column >= 0 {
        id = whole(values[db.tables[t].id_column])
    }
    return Written{values: values, id: id}
}

fn replace_row(db *State, ctx *Context, t i32, place i32, written Written, work *Work) !void {
    take_out(db, ctx, t, place, written, work)?
    put_back(db, ctx, t, written, work)?
}

fn take_out(db *State, ctx *Context, t i32, place i32, written Written, work *Work) !void {
    old := row_values(&db.tables[t], place)
    note_children(db, ctx, t, old, written.values, work)?
    delete_stored(db, t, place, db.tables[t].rows[place].id != written.id)
}

fn put_back(db *State, ctx *Context, t i32, written Written, work *Work) !void {
    clash := find_clash(&db.tables[t], written.id, written.values)
    if clash.index >= 0 {
        return not_unique(ctx, &db.tables[t], clash.index)
    }
    note_references(db, t, written.values, work)
    return_row(db, ctx, t, insert_stored(db, t, written.id, clone(written.values)), work)?
}

// note_children remembers the references to a key that an update changes.
fn note_children(db *State, ctx *Context, t i32, old []Value, new []Value, work *Work) !void {
    for c := 0; c < len(db.tables); c += 1 {
        for f := 0; f < len(db.tables[c].foreign) && !db.tables[c].dropped; f += 1 {
            if db.tables[c].foreign[f].table != db.tables[t].name {
                continue
            }
            columns := needs_columns(db, ctx, t, db.tables[c].foreign[f].targets)?
            key := pick(old, columns)
            if keys_text(key) != keys_text(pick(new, columns)) {
                work.pending = append(work.pending, Pending{child: c, foreign: f, key: key})
            }
        }
    }
}

// matching_ids runs the condition of an update or delete. It leaves the table as
// the first source.
fn matching_ids(db *State, ctx *Context, statement *Statement) ![]i64 {
    t := needs_table(db, ctx, statement.table)?
    ctx.depth = 0
    push_source(ctx, table_source(db, ctx, t, statement.table))
    prepare(db, ctx, statement.query, 0)?
    out := Collected{base: 0, places: map[str]i32{}, seen: map[str]bool{}, only_ids: true, enough: -1}
    scan(db, ctx, statement.query, &out, 0)?
    return clone(out.ids)
}

// update_rows finds all new values first. Then the old rows go away, and the new
// ones come in, so that rows can exchange unique values.
fn update_rows(db *State, ctx *Context, statement *Statement, work *Work) !void {
    ids := matching_ids(db, ctx, statement)?
    t := find_table(db, statement.table)
    resolve_assignments(ctx, statement)?
    written := []Written{}
    for i := 0; i < len(ids); i += 1 {
        step(ctx)?
        place := find_id(&db.tables[t], ids[i])
        ctx.sources[0].current = place
        written = append(written, assigned(db, ctx, t, place, statement.assignments)?)
    }
    for i := 0; i < len(ids); i += 1 {
        take_out(db, ctx, t, find_id(&db.tables[t], ids[i]), written[i], work)?
    }
    for i := 0; i < len(ids); i += 1 {
        step(ctx)?
        put_back(db, ctx, t, written[i], work)?
    }
}

struct Doomed {
    table i32
    id i64
}

fn delete_rows(db *State, ctx *Context, statement *Statement, work *Work) !void {
    ids := matching_ids(db, ctx, statement)?
    t := find_table(db, statement.table)
    doomed := []Doomed{}
    for i := 0; i < len(ids); i += 1 {
        return_row(db, ctx, t, find_id(&db.tables[t], ids[i]), work)?
        doomed = append(doomed, Doomed{table: t, id: ids[i]})
    }
    // The list grows by the rows that go away with their parent.
    for i := 0; i < len(doomed); i += 1 {
        step(ctx)?
        doomed = delete_one(db, ctx, doomed, i, work)?
    }
}

fn delete_one(db *State, ctx *Context, move doomed []Doomed, at i32, work *Work) ![]Doomed {
    t := doomed[at].table
    place := find_id(&db.tables[t], doomed[at].id)
    if place < 0 {
        return doomed
    }
    old := row_values(&db.tables[t], place)
    delete_stored(db, t, place, true)
    for c := 0; c < len(db.tables); c += 1 {
        for f := 0; f < len(db.tables[c].foreign) && !db.tables[c].dropped; f += 1 {
            if db.tables[c].foreign[f].table != db.tables[t].name {
                continue
            }
            key := pick(old, needs_columns(db, ctx, t, db.tables[c].foreign[f].targets)?)
            on_delete := db.tables[c].foreign[f].on_delete
            if on_delete == "restrict" {
                work.pending = append(work.pending, Pending{child: c, foreign: f, key: key})
                continue
            }
            columns := clone(db.tables[c].foreign[f].columns)
            children := matching(db, ctx, c, columns, key, 2147483647)?
            for i := 0; i < len(children); i += 1 {
                if on_delete == "cascade" {
                    doomed = append(doomed, Doomed{table: c, id: children[i]})
                    continue
                }
                child := find_id(&db.tables[c], children[i])
                values := row_values(&db.tables[c], child)
                for k := 0; k < len(columns); k += 1 {
                    values[columns[k]] = Value.Null
                }
                check_values(db, ctx, c, values)?
                delete_stored(db, c, child, false)
                insert_stored(db, c, children[i], values)
            }
        }
    }
    return doomed
}
