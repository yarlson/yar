package sql

import "std/time"

// Source is a table or a list of rows that names can refer to. The sources of a
// query come after the ones of the queries around it.
struct Source {
    name str
    // The number of the query that it belongs to.
    scope i32
    // A table, or -1 for the rows below.
    table i32
    columns []str
    rows []Row
    // The place in the table or the number of the row, or -1 for a missing row.
    current i32
}

struct Materialized {
    name str
    active bool
    columns []str
    rows []Row
}

// Hidden has the sources that a query in a join condition cannot use yet.
struct Hidden {
    start i32
    end i32
}

struct Context {
    hidden Hidden
    params []Value
    message str
    sources []Source
    depth i32
    scope i32
    // The first source that a query used, to see if it depends on an outer row.
    lowest i32
    withs []Materialized
    aggregates []Value
    output []Value
    steps i32
    size i64
}

struct Result {
    columns []str
    rows []Row
    changed i64
}

struct Accumulator {
    count i64
    value Value
    seen map[str]bool
}

struct Group {
    current []i32
    accumulators []Accumulator
}

struct OutputRow {
    values []Value
    keys []Value
}

struct Collected {
    base i32
    grouped bool
    groups []Group
    places map[str]i32
    seen map[str]bool
    rows []OutputRow
    // With only_ids, the scan collects the ids of the first source.
    only_ids bool
    ids []i64
    // The scan can stop after this many rows. -1 means no limit.
    enough i64
}

fn fail(ctx *Context, err error, message str) error {
    ctx.message = message
    return err
}

fn wrong(ctx *Context, message str) error {
    return fail(ctx, error.InvalidSQL, message)
}

// step counts work and stops a canceled task.
fn step(ctx *Context) !void {
    ctx.steps += 1
    if ctx.steps % 1024 == 0 {
        time.system_clock().sleep(time.nanoseconds(0))?
    }
}

fn push_source(ctx *Context, move source Source) void {
    if ctx.depth < len(ctx.sources) {
        ctx.sources[ctx.depth] = source
    } else {
        ctx.sources = append(ctx.sources, source)
    }
    ctx.depth += 1
}

fn is_aggregate(name str, count i32) bool {
    return name == "count" || name == "sum" || name == "avg" || name == "string_agg" || name == "group_concat" ||
        (name == "min" || name == "max") && count == 1
}

// reads tells if an expression has a column of a source from first to before end.
fn reads(e *Expr, first i32, end i32) bool {
    if e.kind == ExprKind.Slot && e.source >= first && e.source < end {
        return true
    }
    for i := 0; i < len(e.args); i += 1 {
        if reads(e.args[i], first, end) {
            return true
        }
    }
    return false
}

fn assign(target *[]*Expr, move value []*Expr) void {
    *target = value
}

// resolve replaces names by the places of their values.
fn resolve(ctx *Context, e *Expr, aggregates *[]*Expr, base i32, in_aggregate bool) !void {
    if e.kind == ExprKind.Column {
        resolve_column(ctx, e)?
    } else if e.kind == ExprKind.Call && (e.star || is_aggregate(e.name, len(e.args))) {
        if e.star && e.name != "count" {
            return wrong(ctx, "only count can have \"*\"")
        }
        if in_aggregate {
            return wrong(ctx, "${e.name} cannot be used here")
        }
        for i := 0; i < len(e.args); i += 1 {
            resolve(ctx, e.args[i], aggregates, base, true)?
        }
        if !e.star && len(e.args) == 0 || len(e.args) > 2 || len(e.args) == 2 && e.name != "string_agg" && e.name != "group_concat" {
            return wrong(ctx, "${e.name} has a wrong number of arguments")
        }
        if reads(e, 0, base) && !reads(e, base, ctx.depth) {
            return wrong(ctx, "${e.name} needs a column of its own query")
        }
        found := clone(*aggregates)
        found = append(found, clone(e))
        e.index = len(found) - 1
        assign(aggregates, found)
        e.kind = ExprKind.Aggregate
        e.args = []*Expr{}
        e.level = ctx.depth - 1
        return
    }
    level := base - 1
    if e.kind == ExprKind.Slot {
        level = e.source
    }
    if e.query != nil {
        level = ctx.depth - 1
    }
    for i := 0; i < len(e.args); i += 1 {
        resolve(ctx, e.args[i], aggregates, base, in_aggregate)?
        if e.args[i].level > level {
            level = e.args[i].level
        }
    }
    if level < base {
        level = base
    }
    e.level = level
}

fn resolve_column(ctx *Context, e *Expr) !void {
    found := -1
    column := -1
    for s := ctx.depth - 1; s >= 0; s -= 1 {
        if found >= 0 && ctx.sources[s].scope != ctx.sources[found].scope {
            break
        }
        if e.table != "" && ctx.sources[s].name != e.table || s >= ctx.hidden.start && s < ctx.hidden.end {
            continue
        }
        for c := 0; c < len(ctx.sources[s].columns); c += 1 {
            if ctx.sources[s].columns[c] == e.name && e.name != "" {
                if found >= 0 {
                    return wrong(ctx, "the column ${e.name} is ambiguous; put the table before it")
                }
                found = s
                column = c
            }
        }
    }
    if found < 0 {
        name := e.name
        if e.table != "" {
            name = e.table + "." + name
        }
        return wrong(ctx, "no such column: ${name}")
    }
    e.kind = ExprKind.Slot
    e.source = found
    e.index = column
    if found < ctx.lowest {
        ctx.lowest = found
    }
}

// table_columns returns an empty name for a dropped column.
fn table_columns(table *Table) []str {
    names := []str{}
    for i := 0; i < len(table.columns); i += 1 {
        if table.columns[i].dropped {
            names = append(names, "")
        } else {
            names = append(names, table.columns[i].name)
        }
    }
    return names
}

fn table_source(db *State, ctx *Context, t i32, alias str) Source {
    return Source{name: alias, scope: ctx.scope, table: t, columns: table_columns(&db.tables[t]), current: -1}
}

fn open_source(db *State, ctx *Context, from *From) !Source {
    if from.query != nil {
        result := run_select(db, ctx, from.query)?
        return Source{name: from.alias, scope: ctx.scope, table: -1, columns: clone(result.columns), rows: clone(result.rows), current: -1}
    }
    for i := len(ctx.withs) - 1; i >= 0; i -= 1 {
        if ctx.withs[i].active && ctx.withs[i].name == from.table {
            // The rows can change between two runs, so no result can be kept.
            ctx.lowest = -1
            return Source{name: from.alias, scope: ctx.scope, table: -1, columns: clone(ctx.withs[i].columns), rows: clone(ctx.withs[i].rows), current: -1}
        }
    }
    t := find_table(db, from.table)
    if t < 0 {
        return wrong(ctx, "no such table: ${from.table}")
    }
    return table_source(db, ctx, t, from.alias)
}

// run_select runs a query with its unions, order, and limit.
fn run_select(db *State, ctx *Context, query *Select) !Result {
    saved_scope := ctx.scope
    saved_aggregates := clone(ctx.aggregates)
    saved_output := clone(ctx.output)
    depth := ctx.depth
    first_with := len(ctx.withs)
    ctx.scope += 1
    result := run_scoped(db, ctx, query)?
    for i := first_with; i < len(ctx.withs); i += 1 {
        ctx.withs[i] = Materialized{}
    }
    ctx.scope = saved_scope
    ctx.depth = depth
    ctx.aggregates = saved_aggregates
    ctx.output = saved_output
    return result
}

fn run_scoped(db *State, ctx *Context, query *Select) !Result {
    for i := 0; i < len(query.with); i += 1 {
        run_with(db, ctx, query, i)?
    }
    limit := count_of(db, ctx, query.limit, "limit")?
    offset := count_of(db, ctx, query.offset, "offset")?
    if offset < 0 {
        offset = 0
    }
    enough := limit
    if limit >= 0 {
        enough = limit + offset
    }
    if len(query.unions) > 0 {
        return run_union(db, ctx, query, limit, offset)
    }
    collected := run_core(db, ctx, query, enough)?
    rows := collected.rows
    if len(query.order) > 0 && query.sorted_by < 0 {
        order := sorted(rows, query.order)
        return finish(ctx, query.names, rows, order, limit, offset)
    }
    return finish(ctx, query.names, rows, all_numbers(len(rows)), limit, offset)
}

fn all_numbers(count i32) []i32 {
    out := []i32{}
    for i := 0; i < count; i += 1 {
        out = append(out, i)
    }
    return out
}

fn finish(ctx *Context, names []str, rows []OutputRow, order []i32, limit i64, offset i64) !Result {
    out := []Row{}
    for i := i64_to_i32(offset); i < len(order) && (limit < 0 || i32_to_i64(len(out)) < limit); i += 1 {
        out = append(out, Row{columns: clone(names), values: clone(rows[order[i]].values)})
    }
    return Result{columns: clone(names), rows: out}
}

fn count_of(db *State, ctx *Context, e *Expr, what str) !i64 {
    if e == nil {
        return -1
    }
    value := eval(db, ctx, e)?
    if !is_integer(value) || whole(value) < 0 || whole(value) > 2000000000 {
        return wrong(ctx, "${what} must be a number that is not negative")
    }
    return whole(value)
}

fn run_union(db *State, ctx *Context, query *Select, limit i64, offset i64) !Result {
    base := ctx.depth
    first := run_core(db, ctx, query, -1)?
    names := clone(query.names)
    rows := []OutputRow{}
    seen := map[str]bool{}
    distinct := false
    for i := 0; i < len(query.unions); i += 1 {
        distinct = distinct || !query.unions[i].all
    }
    rows = add_rows(rows, &seen, first.rows, distinct)
    for i := 0; i < len(query.unions); i += 1 {
        ctx.depth = base
        ctx.scope += 1
        part := run_core(db, ctx, query.unions[i].query, -1)?
        if len(query.unions[i].query.names) != len(names) {
            return wrong(ctx, "the parts of a union have different numbers of columns")
        }
        rows = add_rows(rows, &seen, part.rows, distinct)
    }
    for i := 0; i < len(query.order); i += 1 {
        index := output_index(query, query.order[i].expr)
        if index < 0 {
            return wrong(ctx, "order by after a union needs a column of the result")
        }
        for r := 0; r < len(rows); r += 1 {
            key := clone(rows[r].values[index])
            rows[r].keys = append(rows[r].keys, key)
        }
    }
    order := sorted(rows, query.order)
    return finish(ctx, names, rows, order, limit, offset)
}

fn add_rows(move rows []OutputRow, seen *map[str]bool, more []OutputRow, distinct bool) []OutputRow {
    for i := 0; i < len(more); i += 1 {
        if distinct {
            key := keys_text(more[i].values)
            if has(*seen, key) {
                continue
            }
            (*seen)[key] = true
        }
        rows = append(rows, OutputRow{values: clone(more[i].values)})
    }
    return rows
}

fn run_with(db *State, ctx *Context, query *Select, i i32) !void {
    name := query.with[i].name
    part := &query.with[i].query
    if !query.recursive || len((*part).unions) == 0 {
        result := run_select(db, ctx, *part)?
        columns := with_columns(ctx, name, query.with[i].columns, result.columns)?
        ctx.withs = append(ctx.withs, Materialized{name: name, active: true, columns: columns, rows: clone(result.rows)})
        return
    }
    // The first part gives the first rows. The other parts then run on the new rows
    // until there are none.
    if len((*part).order) > 0 || (*part).limit != nil {
        return wrong(ctx, "a recursive query cannot have order by or limit inside")
    }
    depth := ctx.depth
    scope := ctx.scope
    ctx.scope += 1
    first := run_core(db, ctx, *part, -1)?
    columns := with_columns(ctx, name, query.with[i].columns, (*part).names)?
    distinct := false
    for u := 0; u < len((*part).unions); u += 1 {
        distinct = distinct || !(*part).unions[u].all
    }
    seen := map[str]bool{}
    all := add_rows([]OutputRow{}, &seen, first.rows, distinct)
    fresh := clone(all)
    at := len(ctx.withs)
    ctx.withs = append(ctx.withs, Materialized{name: name, active: true, columns: clone(columns)})
    for len(fresh) > 0 {
        ctx.withs[at].rows = plain_rows(columns, fresh)
        fresh = []OutputRow{}
        for u := 0; u < len((*part).unions); u += 1 {
            ctx.depth = depth
            ctx.scope += 1
            more := run_core(db, ctx, (*part).unions[u].query, -1)?
            if len((*part).unions[u].query.names) != len(columns) {
                return wrong(ctx, "the parts of a union have different numbers of columns")
            }
            fresh = add_rows(fresh, &seen, more.rows, distinct)
        }
        for r := 0; r < len(fresh); r += 1 {
            step(ctx)?
            charge(ctx, fresh[r].values)?
            all = append(all, clone(fresh[r]))
        }
    }
    ctx.withs[at].rows = plain_rows(columns, all)
    ctx.depth = depth
    ctx.scope = scope
}

fn plain_rows(columns []str, rows []OutputRow) []Row {
    out := []Row{}
    for i := 0; i < len(rows); i += 1 {
        out = append(out, Row{columns: clone(columns), values: clone(rows[i].values)})
    }
    return out
}

fn with_columns(ctx *Context, name str, wanted []str, found []str) ![]str {
    if len(wanted) == 0 {
        return clone(found)
    }
    if len(wanted) != len(found) {
        return wrong(ctx, "${name} has ${len(wanted)} columns, but its query has ${len(found)}")
    }
    return clone(wanted)
}

// output_index finds the result column that an "order by" or "group by" names by
// its number or alias.
fn output_index(query *Select, e *Expr) i32 {
    if e.kind == ExprKind.Output {
        return e.index
    }
    if e.kind == ExprKind.Literal && is_integer(e.value) {
        number := whole(e.value)
        if number >= 1 && number <= i32_to_i64(len(query.names)) {
            return i64_to_i32(number) - 1
        }
        return -1
    }
    if (e.kind == ExprKind.Column || e.kind == ExprKind.Slot) && e.table == "" {
        for i := 0; i < len(query.names); i += 1 {
            if query.names[i] == e.name {
                return i
            }
        }
    }
    return -1
}

fn prepare(db *State, ctx *Context, query *Select, base i32) !void {
    query.resolved = true
    for i := 0; i < len(query.projections); i += 1 {
        if query.projections[i].star {
            table := query.projections[i].table
            matched := false
            for s := base; s < ctx.depth; s += 1 {
                if table != "" && ctx.sources[s].name != table {
                    continue
                }
                matched = true
                for c := 0; c < len(ctx.sources[s].columns); c += 1 {
                    if ctx.sources[s].columns[c] == "" {
                        continue
                    }
                    e := new_expr(ExprKind.Slot)
                    e.source = s
                    e.index = c
                    query.names = append(query.names, ctx.sources[s].columns[c])
                    query.outputs = append(query.outputs, e)
                }
            }
            if !matched {
                return wrong(ctx, "\"*\" needs a table")
            }
        } else {
            query.names = append(query.names, query.projections[i].alias)
            query.outputs = append(query.outputs, clone(query.projections[i].expr))
        }
    }
    for i := 0; i < len(query.group); i += 1 {
        index := -1
        if query.group[i].kind == ExprKind.Literal {
            index = output_index(query, query.group[i])
        } else if query.group[i].kind == ExprKind.Column && query.group[i].table == "" && !in_sources(ctx, base, query.group[i].name) {
            index = output_index(query, query.group[i])
        }
        if index >= 0 {
            same := clone(query.outputs[index])
            query.group[i] = same
        }
        resolve(ctx, query.group[i], &query.aggregates, base, true)?
    }
    for i := 0; i < len(query.outputs); i += 1 {
        resolve(ctx, query.outputs[i], &query.aggregates, base, false)?
    }
    if query.condition != nil {
        resolve(ctx, query.condition, &query.aggregates, base, true)?
    }
    for i := 0; i < len(query.from); i += 1 {
        if query.from[i].on != nil {
            // A join condition cannot use the tables that come later.
            depth := ctx.depth
            ctx.depth = base + i + 1
            resolve(ctx, query.from[i].on, &query.aggregates, base, true)?
            ctx.depth = depth
        }
    }
    if query.having != nil {
        resolve(ctx, query.having, &query.aggregates, base, false)?
    }
    if len(query.unions) == 0 {
        for i := 0; i < len(query.order); i += 1 {
            index := output_index(query, query.order[i].expr)
            if index >= 0 {
                query.order[i].expr.kind = ExprKind.Output
                query.order[i].expr.index = index
            } else {
                resolve(ctx, query.order[i].expr, &query.aggregates, base, false)?
                if query.distinct {
                    return wrong(ctx, "order by after distinct needs a column of the result")
                }
            }
        }
    }
    choose_order(db, ctx, query, base)
}

fn in_sources(ctx *Context, base i32, name str) bool {
    for s := base; s < ctx.depth; s += 1 {
        for c := 0; c < len(ctx.sources[s].columns); c += 1 {
            if ctx.sources[s].columns[c] == name {
                return true
            }
        }
    }
    return false
}

// choose_order sees if an index gives the rows in the wanted order. Then there is
// no need to sort, and a limit can stop the scan early.
fn choose_order(db *State, ctx *Context, query *Select, base i32) void {
    if len(query.from) != 1 || len(query.order) != 1 || len(query.group) > 0 || len(query.aggregates) > 0 ||
        query.distinct || len(query.unions) > 0 || ctx.sources[base].table < 0 {
        return
    }
    e := query.order[0].expr
    if e.kind == ExprKind.Output {
        e = query.outputs[e.index]
    }
    if e.kind != ExprKind.Slot || e.source != base {
        return
    }
    table := &db.tables[ctx.sources[base].table]
    equal := equal_columns([]i32{}, query.condition, base)
    best := -1
    fixed := 0
    selective := 0
    for i := 0; i < len(table.indexes); i += 1 {
        index := &table.indexes[i]
        if index.dropped {
            continue
        }
        count := 0
        for count < len(index.columns) && has_column(equal, index.columns[count]) {
            count += 1
        }
        if count > selective {
            selective = count
        }
        // Rows with the same values are in the order of their ids.
        ordered := count == len(index.columns) && e.index == table.id_column || count < len(index.columns) && e.index == index.columns[count]
        if ordered && (best < 0 || count > fixed) {
            best = i
            fixed = count
        }
    }
    if best >= 0 && fixed == selective && (fixed > 0 || query.limit != nil) {
        query.sorted_by = best
    }
}

// equal_columns returns the columns that must be equal to a known value.
fn equal_columns(move found []i32, condition *Expr, source i32) []i32 {
    if condition == nil {
        return found
    }
    if condition.kind == ExprKind.And {
        for i := 0; i < len(condition.args); i += 1 {
            found = equal_columns(found, condition.args[i], source)
        }
        return found
    }
    if condition.kind == ExprKind.Compare && condition.name == "=" {
        for side := 0; side < 2; side += 1 {
            if is_bound(condition, side, source) {
                found = append(found, condition.args[side].index)
            }
        }
    }
    return found
}

// is_bound tells if one side of a comparison is a column of the source and the
// other side is known before the scan. An expression without a source has the
// level of the first one.
fn is_bound(condition *Expr, side i32, source i32) bool {
    column := condition.args[side]
    other := condition.args[1 - side]
    return column.kind == ExprKind.Slot && column.source == source && (other.level < source || is_constant(other))
}

// run_core runs a query without its unions, order, and limit.
fn run_core(db *State, ctx *Context, query *Select, enough i64) !Collected {
    base := ctx.depth
    opened := []Source{}
    for i := 0; i < len(query.from); i += 1 {
        opened = append(opened, open_source(db, ctx, &query.from[i])?)
    }
    for i := 0; i < len(opened); i += 1 {
        for j := 0; j < i; j += 1 {
            if opened[i].name == opened[j].name && opened[i].name != "" {
                return wrong(ctx, "two tables have the name ${opened[i].name}; give one another name with \"as\"")
            }
        }
        push_source(ctx, clone(opened[i]))
    }
    if !query.resolved {
        prepare(db, ctx, query, base)?
    }
    out := Collected{
        base: base,
        grouped: len(query.group) > 0 || len(query.aggregates) > 0,
        places: map[str]i32{},
        seen: map[str]bool{},
        enough: -1,
    }
    if query.having != nil && !out.grouped {
        return wrong(ctx, "having needs group by")
    }
    if !out.grouped && (len(query.order) == 0 || query.sorted_by >= 0) {
        out.enough = enough
    }
    if out.enough != 0 {
        scan(db, ctx, query, &out, 0)?
    }
    if out.grouped {
        finish_groups(db, ctx, query, &out)?
    }
    return out
}

fn is_enough(out *Collected) bool {
    return out.enough >= 0 && i32_to_i64(len(out.rows)) >= out.enough
}

// scan joins the source at a level with the rows of the sources before it.
fn scan(db *State, ctx *Context, query *Select, out *Collected, level i32) !void {
    if level == len(query.from) {
        collect(db, ctx, query, out)?
        return
    }
    source := out.base + level
    is_left := query.from[level].is_left
    matched := false
    if ctx.sources[source].table < 0 {
        for i := 0; i < len(ctx.sources[source].rows) && !is_enough(out); i += 1 {
            ctx.sources[source].current = i
            matched = visit(db, ctx, query, out, level)? || matched
        }
    } else {
        matched = scan_table(db, ctx, query, out, level)?
    }
    if is_left && !matched && !is_enough(out) {
        ctx.sources[source].current = -1
        if holds(db, ctx, query.condition, source, out.base)? {
            scan(db, ctx, query, out, level + 1)?
        }
    }
}

// visit goes on with the current row of a level if its conditions hold.
fn visit(db *State, ctx *Context, query *Select, out *Collected, level i32) !bool {
    step(ctx)?
    source := out.base + level
    if query.from[level].on != nil {
        hidden := ctx.hidden
        ctx.hidden = Hidden{start: source + 1, end: out.base + len(query.from)}
        value := eval(db, ctx, query.from[level].on)?
        ctx.hidden = hidden
        if !is_true(ctx, value)? {
            return false
        }
    }
    if holds(db, ctx, query.condition, source, out.base)? {
        scan(db, ctx, query, out, level + 1)?
    }
    return true
}

// holds checks the parts of a condition that a source completes.
fn holds(db *State, ctx *Context, condition *Expr, source i32, base i32) !bool {
    if condition == nil {
        return true
    }
    if condition.kind != ExprKind.And {
        return condition.level != source || is_true(ctx, eval(db, ctx, condition)?)?
    }
    for i := 0; i < len(condition.args); i += 1 {
        if condition.args[i].level == source && !is_true(ctx, eval(db, ctx, condition.args[i])?)? {
            return false
        }
    }
    return true
}

fn is_true(ctx *Context, value Value) !bool {
    match value {
    case Value.Boolean(found) {
        return found.value
    }
    case Value.Null {
        return false
    }
    else {
        return fail(ctx, error.TypeMismatch, "a condition must be a boolean, not ${type_name(value)}")
    }
    }
}

// Bound limits a column of a table to values that are known before the scan.
struct Bound {
    column i32
    operator str
    value Value
}

fn add_bounds(db *State, ctx *Context, move bounds []Bound, condition *Expr, source i32) ![]Bound {
    if condition == nil {
        return bounds
    }
    if condition.kind == ExprKind.And {
        for i := 0; i < len(condition.args); i += 1 {
            bounds = add_bounds(db, ctx, bounds, condition.args[i], source)?
        }
        return bounds
    }
    if condition.kind != ExprKind.Compare || condition.name == "<>" {
        return bounds
    }
    for side := 0; side < 2; side += 1 {
        if !is_bound(condition, side, source) {
            continue
        }
        operator := condition.name
        if side == 1 {
            if operator[:1] == "<" {
                operator = ">" + operator[1:]
            } else if operator[:1] == ">" {
                operator = "<" + operator[1:]
            }
        }
        value := eval(db, ctx, condition.args[1 - side])?
        bounds = append(bounds, Bound{column: condition.args[side].index, operator: operator, value: value})
    }
    return bounds
}

fn is_constant(e *Expr) bool {
    if e.kind == ExprKind.Slot || e.query != nil || e.kind == ExprKind.Aggregate {
        return false
    }
    for i := 0; i < len(e.args); i += 1 {
        if !is_constant(e.args[i]) {
            return false
        }
    }
    return true
}

fn bound_for(bounds []Bound, column i32, start str) i32 {
    for i := 0; i < len(bounds); i += 1 {
        if bounds[i].column == column && bounds[i].operator[:1] == start {
            return i
        }
    }
    return -1
}

fn fits_kind(table *Table, column i32, value Value) bool {
    kind := table.columns[column].kind
    rank := type_rank(value)
    if kind == ColumnKind.Integer || kind == ColumnKind.Decimal {
        return rank == 2
    }
    if kind == ColumnKind.Text {
        return rank == 3
    }
    if kind == ColumnKind.Blob {
        return rank == 4
    }
    return rank == 1
}

// scan_table chooses the index that leaves the fewest rows. All conditions are
// checked again for each row, so an index can only save work.
fn scan_table(db *State, ctx *Context, query *Select, out *Collected, level i32) !bool {
    source := out.base + level
    t := ctx.sources[source].table
    all := []Bound{}
    all = add_bounds(db, ctx, all, query.from[level].on, source)?
    if !query.from[level].is_left {
        all = add_bounds(db, ctx, all, query.condition, source)?
    }
    bounds := []Bound{}
    for i := 0; i < len(all); i += 1 {
        if fits_kind(&db.tables[t], all[i].column, all[i].value) {
            bounds = append(bounds, clone(all[i]))
        }
    }
    id_column := db.tables[t].id_column
    exact := bound_for(bounds, id_column, "=")
    if exact >= 0 && is_integer(bounds[exact].value) {
        place := find_id(&db.tables[t], whole(bounds[exact].value))
        if place < 0 {
            return false
        }
        ctx.sources[source].current = place
        return visit(db, ctx, query, out, level)
    }

    which := 0
    key := []Value{}
    if query.sorted_by > 0 {
        which = query.sorted_by
    }
    for i := 1; i < len(db.tables[t].indexes); i += 1 {
        if db.tables[t].indexes[i].dropped || query.sorted_by >= 0 && i != which {
            continue
        }
        found := []Value{}
        for c := 0; c < len(db.tables[t].indexes[i].columns); c += 1 {
            bound := bound_for(bounds, db.tables[t].indexes[i].columns[c], "=")
            if bound < 0 {
                break
            }
            found = append(found, clone(bounds[bound].value))
        }
        if len(found) > len(key) {
            key = found
            which = i
        }
    }
    // The next column of the index, or the id, can have a range.
    column := id_column
    if len(key) == 0 && which == 0 && query.sorted_by < 0 {
        for i := 1; i < len(db.tables[t].indexes); i += 1 {
            first := db.tables[t].indexes[i].columns[0]
            if !db.tables[t].indexes[i].dropped && (bound_for(bounds, first, "<") >= 0 || bound_for(bounds, first, ">") >= 0) {
                which = i
                break
            }
        }
    }
    if which > 0 {
        column = -1
        if len(key) < len(db.tables[t].indexes[which].columns) {
            column = db.tables[t].indexes[which].columns[len(key)]
        }
    }
    low := bound_for(bounds, column, ">")
    high := bound_for(bounds, column, "<")
    start := edge(&db.tables[t], which, key, bounds, low, false)
    end := edge(&db.tables[t], which, key, bounds, high, true)
    backward := query.sorted_by >= 0 && query.order[0].descending
    return walk(db, ctx, query, out, level, which, start, end, backward)
}

// edge returns the position of the first row, or the one after the last row.
fn edge(table *Table, which i32, key []Value, bounds []Bound, bound i32, is_end bool) Cursor {
    if bound < 0 {
        return seek(table, which, key, false, 0, is_end)
    }
    value := bounds[bound].value
    // ">" starts after equal rows, and "<=" ends after them.
    after := (bounds[bound].operator == ">") != is_end && len(bounds[bound].operator) == 1 ||
        is_end && bounds[bound].operator == "<="
    if which > 0 {
        return seek(table, which, append(clone(key), clone(value)), false, 0, after)
    }
    if !is_integer(value) {
        return seek(table, which, key, false, 0, is_end)
    }
    return seek(table, which, key, true, whole(value), after)
}

fn walk(
    db *State,
    ctx *Context,
    query *Select,
    out *Collected,
    level i32,
    which i32,
    start Cursor,
    end Cursor,
    backward bool,
) !bool {
    source := out.base + level
    t := ctx.sources[source].table
    matched := false
    cursor := start
    if backward {
        cursor = previous_cursor(&db.tables[t], which, end)
    }
    for !is_enough(out) {
        if backward {
            if cursor.block < start.block || cursor.block == start.block && cursor.at < start.at {
                break
            }
        } else if cursor.block > end.block || cursor.block == end.block && cursor.at >= end.at {
            break
        }
        place := place_at(&db.tables[t], which, cursor)
        if place < 0 {
            break
        }
        ctx.sources[source].current = place
        matched = visit(db, ctx, query, out, level)? || matched
        if backward {
            cursor = previous_cursor(&db.tables[t], which, cursor)
        } else {
            cursor = next_cursor(&db.tables[t], which, cursor)
        }
    }
    return matched
}

// charge limits the size of a result.
fn charge(ctx *Context, values []Value) !void {
    for i := 0; i < len(values); i += 1 {
        ctx.size += i32_to_i64(16 + len(bytes_of(values[i])))
    }
    if ctx.size > 67108864 {
        return fail(ctx, error.LimitExceeded, "the result is larger than 64 MiB")
    }
}

// collect takes the current rows of all sources into the result.
fn collect(db *State, ctx *Context, query *Select, out *Collected) !void {
    if len(query.from) == 0 && query.condition != nil && !is_true(ctx, eval(db, ctx, query.condition)?)? {
        return
    }
    if out.only_ids {
        source := out.base
        out.ids = append(out.ids, db.tables[ctx.sources[source].table].rows[ctx.sources[source].current].id)
        return
    }
    if out.grouped {
        keys := []Value{}
        for i := 0; i < len(query.group); i += 1 {
            keys = append(keys, eval(db, ctx, query.group[i])?)
        }
        name := keys_text(keys)
        if !has(out.places, name) {
            charge(ctx, keys)?
            out.places[name] = len(out.groups)
            out.groups = append(out.groups, new_group(ctx, query, out.base))
        }
        place := out.places[name]?
        for i := 0; i < len(query.aggregates); i += 1 {
            accumulate(db, ctx, query.aggregates[i], &out.groups[place].accumulators[i])?
        }
        return
    }
    emit(db, ctx, query, out)?
}

fn new_group(ctx *Context, query *Select, base i32) Group {
    group := Group{}
    for s := base; s < ctx.depth; s += 1 {
        group.current = append(group.current, ctx.sources[s].current)
    }
    for i := 0; i < len(query.aggregates); i += 1 {
        group.accumulators = append(group.accumulators, Accumulator{count: 0, value: Value.Null, seen: map[str]bool{}})
    }
    return group
}

fn emit(db *State, ctx *Context, query *Select, out *Collected) !void {
    values := []Value{}
    for i := 0; i < len(query.outputs); i += 1 {
        values = append(values, eval(db, ctx, query.outputs[i])?)
    }
    if query.distinct {
        key := keys_text(values)
        if has(out.seen, key) {
            return
        }
        out.seen[key] = true
    }
    charge(ctx, values)?
    keys := []Value{}
    if len(query.unions) == 0 && query.sorted_by < 0 {
        ctx.output = clone(values)
        for i := 0; i < len(query.order); i += 1 {
            keys = append(keys, eval(db, ctx, query.order[i].expr)?)
        }
    }
    out.rows = append(out.rows, OutputRow{values: values, keys: keys})
}

fn finish_groups(db *State, ctx *Context, query *Select, out *Collected) !void {
    if len(out.groups) == 0 && len(query.group) == 0 {
        for s := out.base; s < ctx.depth; s += 1 {
            ctx.sources[s].current = -1
        }
        out.groups = append(out.groups, new_group(ctx, query, out.base))
    }
    for g := 0; g < len(out.groups); g += 1 {
        for s := out.base; s < ctx.depth; s += 1 {
            ctx.sources[s].current = out.groups[g].current[s - out.base]
        }
        values := []Value{}
        for i := 0; i < len(query.aggregates); i += 1 {
            values = append(values, total(ctx, query.aggregates[i], &out.groups[g].accumulators[i])?)
        }
        ctx.aggregates = values
        if query.having == nil || is_true(ctx, eval(db, ctx, query.having)?)? {
            emit(db, ctx, query, out)?
        }
    }
}

fn accumulate(db *State, ctx *Context, e *Expr, into *Accumulator) !void {
    if e.star {
        into.count += 1
        return
    }
    value := eval(db, ctx, e.args[0])?
    if is_null(value) {
        return
    }
    if e.distinct {
        key := key_text(value)
        if has(into.seen, key) {
            return
        }
        into.seen[key] = true
    }
    into.count += 1
    if e.name == "count" {
        return
    }
    if into.count == 1 {
        if (e.name == "sum" || e.name == "avg") && type_rank(value) != 2 {
            return fail(ctx, error.TypeMismatch, "${e.name} needs numbers, not ${type_name(value)}")
        }
        into.value = value
        return
    }
    if e.name == "min" || e.name == "max" {
        order := compare_values(value, into.value)
        if e.name == "min" && order < 0 || e.name == "max" && order > 0 {
            into.value = value
        }
    } else if e.name == "sum" || e.name == "avg" {
        next := arithmetic(ctx, "+", into.value, value)?
        into.value = next
    } else {
        separator := ","
        if len(e.args) == 2 {
            separator = as_text(eval(db, ctx, e.args[1])?)
        }
        joined := as_text(into.value) + separator + as_text(value)
        into.value = Value.Text(joined)
    }
}

fn total(ctx *Context, e *Expr, from *Accumulator) !Value {
    if e.name == "count" {
        return Value.Integer(from.count)
    }
    if from.count == 0 {
        return Value.Null
    }
    if e.name == "avg" {
        sum := number_of(from.value)?
        average := divide_numbers(sum, Number{digits: from.count, scale: 0}) or |err| {
            return fail(ctx, err, "an average is out of range")
        }
        return Value.Decimal(number_to_text(average))
    }
    if e.name == "string_agg" || e.name == "group_concat" {
        return Value.Text(as_text(from.value))
    }
    return clone(from.value)
}

// sorted returns the numbers of the rows in order. Equal rows keep their order.
fn sorted(rows []OutputRow, order []OrderTerm) []i32 {
    from := all_numbers(len(rows))
    to := all_numbers(len(rows))
    for width := 1; width < len(rows); width *= 2 {
        for start := 0; start < len(rows); start += 2 * width {
            middle := smaller(start + width, len(rows))
            end := smaller(start + 2 * width, len(rows))
            left := start
            right := middle
            for i := start; i < end; i += 1 {
                if left < middle && (right >= end || compare_rows(rows, order, from[left], from[right]) <= 0) {
                    to[i] = from[left]
                    left += 1
                } else {
                    to[i] = from[right]
                    right += 1
                }
            }
        }
        for i := 0; i < len(rows); i += 1 {
            from[i] = to[i]
        }
    }
    return from
}

fn smaller(a i32, b i32) i32 {
    if a < b {
        return a
    }
    return b
}

fn compare_rows(rows []OutputRow, order []OrderTerm, a i32, b i32) i32 {
    for i := 0; i < len(order); i += 1 {
        found := compare_values(rows[a].keys[i], rows[b].keys[i])
        if found != 0 {
            if order[i].descending {
                return 0 - found
            }
            return found
        }
    }
    return 0
}
