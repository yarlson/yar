package sql

import "std/strings"
import "std/time"

fn as_text(value Value) str {
    match value {
    case Value.Null {
        return ""
    }
    case Value.Integer(found) {
        return to_str(found.value)
    }
    case Value.Boolean(found) {
        return to_str(found.value)
    }
    else {
        return bytes_of(value)
    }
    }
}

fn same_type(ctx *Context, a Value, b Value) !void {
    if type_rank(a) != type_rank(b) {
        return fail(ctx, error.TypeMismatch, "cannot compare ${type_name(a)} with ${type_name(b)}")
    }
}

fn eval(db *State, ctx *Context, e *Expr) !Value {
    kind := e.kind
    if kind == ExprKind.Slot {
        current := ctx.sources[e.source].current
        if current < 0 {
            return Value.Null
        }
        if ctx.sources[e.source].table < 0 {
            return clone(ctx.sources[e.source].rows[current].values[e.index])
        }
        return column_value(&db.tables[ctx.sources[e.source].table], current, e.index)
    }
    if kind == ExprKind.Literal {
        return clone(e.value)
    }
    if kind == ExprKind.Parameter {
        return clone(ctx.params[e.index])
    }
    if kind == ExprKind.Compare {
        return compare(db, ctx, e)
    }
    if kind == ExprKind.And || kind == ExprKind.Or {
        // A null stays unknown unless another part decides.
        unknown := false
        for i := 0; i < len(e.args); i += 1 {
            value := eval(db, ctx, e.args[i])?
            if is_null(value) {
                unknown = true
            } else if is_true(ctx, value)? == (kind == ExprKind.Or) {
                return value
            }
        }
        if unknown {
            return Value.Null
        }
        return Value.Boolean(kind == ExprKind.And)
    }
    if kind == ExprKind.Output {
        return clone(ctx.output[e.index])
    }
    if kind == ExprKind.Aggregate {
        return clone(ctx.aggregates[e.index])
    }
    if kind == ExprKind.Not {
        value := eval(db, ctx, e.args[0])?
        if is_null(value) {
            return Value.Null
        }
        return Value.Boolean(!is_true(ctx, value)?)
    }
    if kind == ExprKind.Arithmetic {
        first := eval(db, ctx, e.args[0])?
        second := eval(db, ctx, e.args[1])?
        return arithmetic(ctx, e.name, first, second)
    }
    if kind == ExprKind.Negate {
        value := eval(db, ctx, e.args[0])?
        return arithmetic(ctx, "-", Value.Integer(0), value)
    }
    if kind == ExprKind.Join {
        first := eval(db, ctx, e.args[0])?
        second := eval(db, ctx, e.args[1])?
        if is_null(first) || is_null(second) {
            return Value.Null
        }
        return Value.Text(as_text(first) + as_text(second))
    }
    if kind == ExprKind.IsNull {
        return Value.Boolean(is_null(eval(db, ctx, e.args[0])?) != e.negated)
    }
    if kind == ExprKind.IsSame {
        first := eval(db, ctx, e.args[0])?
        second := eval(db, ctx, e.args[1])?
        return Value.Boolean((compare_values(first, second) == 0) != e.negated)
    }
    if kind == ExprKind.Between {
        value := eval(db, ctx, e.args[0])?
        low := eval(db, ctx, e.args[1])?
        high := eval(db, ctx, e.args[2])?
        if is_null(value) {
            return Value.Null
        }
        // One bound can decide when the other one is null.
        inside := true
        if !is_null(low) {
            same_type(ctx, value, low)?
            inside = compare_values(value, low) >= 0
        }
        if !is_null(high) {
            same_type(ctx, value, high)?
            inside = inside && compare_values(value, high) <= 0
        }
        if inside && (is_null(low) || is_null(high)) {
            return Value.Null
        }
        return Value.Boolean(inside != e.negated)
    }
    if kind == ExprKind.In {
        return in_list(db, ctx, e)
    }
    if kind == ExprKind.Like {
        value := eval(db, ctx, e.args[0])?
        pattern := eval(db, ctx, e.args[1])?
        if is_null(value) || is_null(pattern) {
            return Value.Null
        }
        if type_rank(value) != 3 || type_rank(pattern) != 3 {
            return fail(ctx, error.TypeMismatch, "like needs text")
        }
        return Value.Boolean(is_like(lower(bytes_of(value)), lower(bytes_of(pattern))) != e.negated)
    }
    if kind == ExprKind.Case {
        return choose_case(db, ctx, e)
    }
    if kind == ExprKind.Cast {
        return cast(ctx, eval(db, ctx, e.args[0])?, e.name)
    }
    if kind == ExprKind.Call {
        return call(db, ctx, e)
    }
    if kind == ExprKind.Query || kind == ExprKind.Exists || kind == ExprKind.InQuery {
        return eval_query(db, ctx, e)
    }
    return wrong(ctx, "no such column: ${e.name}")
}

fn compare(db *State, ctx *Context, e *Expr) !Value {
    first := eval(db, ctx, e.args[0])?
    second := eval(db, ctx, e.args[1])?
    if is_null(first) || is_null(second) {
        return Value.Null
    }
    same_type(ctx, first, second)?
    order := compare_values(first, second)
    name := e.name
    if name == "=" {
        return Value.Boolean(order == 0)
    }
    if name == "<>" {
        return Value.Boolean(order != 0)
    }
    if name == "<" {
        return Value.Boolean(order < 0)
    }
    if name == "<=" {
        return Value.Boolean(order <= 0)
    }
    if name == ">" {
        return Value.Boolean(order > 0)
    }
    return Value.Boolean(order >= 0)
}

fn in_list(db *State, ctx *Context, e *Expr) !Value {
    value := eval(db, ctx, e.args[0])?
    if is_null(value) {
        return Value.Null
    }
    unknown := false
    for i := 1; i < len(e.args); i += 1 {
        other := eval(db, ctx, e.args[i])?
        if is_null(other) {
            unknown = true
            continue
        }
        same_type(ctx, value, other)?
        if compare_values(value, other) == 0 {
            return Value.Boolean(!e.negated)
        }
    }
    if unknown {
        return Value.Null
    }
    return Value.Boolean(e.negated)
}

// eval_query keeps the result of a query that does not depend on the outer row.
fn eval_query(db *State, ctx *Context, e *Expr) !Value {
    value := Value.Null
    if e.kind == ExprKind.InQuery {
        value = eval(db, ctx, e.args[0])?
    }
    if e.cache != nil {
        return from_cache(e, e.cache, value)
    }
    lowest := ctx.lowest
    base := ctx.depth
    ctx.lowest = base
    result := run_select(db, ctx, e.query)?
    if ctx.lowest < base {
        e.correlated = true
    }
    if lowest < ctx.lowest {
        ctx.lowest = lowest
    }
    if e.kind != ExprKind.Exists && len(result.columns) != 1 {
        return wrong(ctx, "a query for a value must have one column, not ${len(result.columns)}")
    }
    if e.kind == ExprKind.Query && len(result.rows) > 1 {
        return wrong(ctx, "a query for a value gave more than one row")
    }
    cache := Cache{keys: map[str]bool{}, first: Value.Null, count: len(result.rows)}
    if e.kind != ExprKind.Exists {
        for i := 0; i < len(result.rows); i += 1 {
            found := clone(result.rows[i].values[0])
            if i == 0 {
                cache.first = clone(found)
            }
            if is_null(found) {
                cache.has_null = true
            } else {
                cache.keys[key_text(found)] = true
            }
        }
    }
    out := from_cache(e, &cache, value)
    if !e.correlated {
        e.cache = &cache
    }
    return out
}

fn from_cache(e *Expr, cache *Cache, value Value) Value {
    if e.kind == ExprKind.Exists {
        return Value.Boolean(cache.count > 0)
    }
    if e.kind == ExprKind.Query {
        return clone(cache.first)
    }
    if cache.count == 0 {
        return Value.Boolean(e.negated)
    }
    if is_null(value) {
        return Value.Null
    }
    if has(cache.keys, key_text(value)) {
        return Value.Boolean(!e.negated)
    }
    if cache.has_null {
        return Value.Null
    }
    return Value.Boolean(e.negated)
}

fn choose_case(db *State, ctx *Context, e *Expr) !Value {
    start := 0
    operand := Value.Null
    if e.has_operand {
        operand = eval(db, ctx, e.args[0])?
        start = 1
    }
    end := len(e.args)
    if e.has_else {
        end -= 1
    }
    for at := start; at < end; at += 2 {
        condition := eval(db, ctx, e.args[at])?
        matches := false
        if e.has_operand {
            matches = !is_null(operand) && !is_null(condition) && compare_values(operand, condition) == 0
        } else {
            matches = is_true(ctx, condition)?
        }
        if matches {
            return eval(db, ctx, e.args[at + 1])
        }
    }
    if e.has_else {
        return eval(db, ctx, e.args[end])
    }
    return Value.Null
}

fn arithmetic(ctx *Context, name str, a Value, b Value) !Value {
    if is_null(a) || is_null(b) {
        return Value.Null
    }
    if type_rank(a) != 2 || type_rank(b) != 2 {
        return fail(ctx, error.TypeMismatch, "\"${name}\" needs numbers, not ${type_name(a)} and ${type_name(b)}")
    }
    return calculate(name, a, b) or |err| {
        return fail(ctx, err, "the result of \"${name}\" is out of range, or a number is divided by zero")
    }
}

fn calculate(name str, a Value, b Value) !Value {
    if is_integer(a) && is_integer(b) {
        x := whole(a)
        y := whole(b)
        if name == "+" {
            sum := x + y
            if (x ^ sum) & (y ^ sum) < 0 {
                return error.OutOfRange
            }
            return Value.Integer(sum)
        }
        if name == "-" {
            difference := x - y
            if (x ^ y) & (x ^ difference) < 0 {
                return error.OutOfRange
            }
            return Value.Integer(difference)
        }
        if name == "*" {
            product := x * y
            if x != 0 && (x == -1 && y == product && y != 0 || x != -1 && product / x != y) {
                return error.OutOfRange
            }
            return Value.Integer(product)
        }
        if y == 0 || y == -1 && x == 0 - x && x != 0 {
            return error.OutOfRange
        }
        if name == "/" {
            return Value.Integer(x / y)
        }
        return Value.Integer(x % y)
    }
    x := number_of(a)?
    y := number_of(b)?
    if name == "+" {
        return Value.Decimal(number_to_text(add_numbers(x, y)?))
    }
    if name == "-" {
        y.digits = 0 - y.digits
        return Value.Decimal(number_to_text(add_numbers(x, y)?))
    }
    if name == "*" {
        return Value.Decimal(number_to_text(multiply_numbers(x, y)?))
    }
    if name == "/" {
        return Value.Decimal(number_to_text(divide_numbers(x, y)?))
    }
    return error.OutOfRange
}

// is_like matches "%" with any text and "_" with one character.
fn is_like(text str, pattern str) bool {
    t := 0
    p := 0
    star := -1
    resume := 0
    for t < len(text) {
        if p < len(pattern) && pattern[p] == '%' {
            star = p
            resume = t
            p += 1
        } else if p < len(pattern) && pattern[p] == '_' {
            t = after_character(text, t)
            p += 1
        } else if p < len(pattern) && pattern[p] == text[t] {
            t += 1
            p += 1
        } else if star >= 0 {
            resume += 1
            t = resume
            p = star + 1
        } else {
            return false
        }
    }
    for p < len(pattern) && pattern[p] == '%' {
        p += 1
    }
    return p == len(pattern)
}

// after_character skips the bytes of one UTF-8 character.
fn after_character(text str, at i32) i32 {
    at += 1
    for at < len(text) && text[at] & 0xc0 == 0x80 {
        at += 1
    }
    return at
}

fn cast(ctx *Context, value Value, name str) !Value {
    if is_null(value) {
        return Value.Null
    }
    if name == "text" || name == "varchar" || name == "string" {
        return Value.Text(as_text(value))
    }
    if name == "blob" || name == "bytea" {
        return Value.Blob(as_text(value))
    }
    if name == "boolean" || name == "bool" {
        text := lower(as_text(value))
        if text == "true" || text == "1" {
            return Value.Boolean(true)
        }
        if text == "false" || text == "0" {
            return Value.Boolean(false)
        }
        return fail(ctx, error.TypeMismatch, "\"${text}\" is not a boolean")
    }
    text := as_text(value)
    if type_rank(value) == 1 {
        text = to_str(whole(value))
    }
    if name == "decimal" || name == "numeric" || name == "real" {
        number := number_from_text(text) or |err| {
            return fail(ctx, error.TypeMismatch, "\"${text}\" is not a decimal")
        }
        return Value.Decimal(number_to_text(number))
    }
    if is_integer(value) {
        return clone(value)
    }
    if type_rank(value) == 2 {
        // The digits after the point are cut off.
        number := number_of(value)?
        return Value.Integer(number.digits / power_of_ten(number.scale))
    }
    number := strings.parse_i64(text) or |err| {
        return fail(ctx, error.TypeMismatch, "\"${text}\" is not an integer")
    }
    return Value.Integer(number)
}

fn call(db *State, ctx *Context, e *Expr) !Value {
    name := e.name
    count := len(e.args)
    if name == "coalesce" || name == "ifnull" {
        for i := 0; i < count; i += 1 {
            value := eval(db, ctx, e.args[i])?
            if !is_null(value) {
                return value
            }
        }
        return Value.Null
    }
    args := []Value{}
    for i := 0; i < count; i += 1 {
        args = append(args, eval(db, ctx, e.args[i])?)
    }
    if name == "now" && count == 0 {
        return Value.Text(time.format_rfc3339(db.clock.now()?))
    }
    if name == "typeof" && count == 1 {
        return Value.Text(type_name(args[0]))
    }
    if name == "nullif" && count == 2 {
        if compare_values(args[0], args[1]) == 0 {
            return Value.Null
        }
        return clone(args[0])
    }
    known := (name == "length" || name == "lower" || name == "upper" || name == "abs") && count == 1 ||
        (name == "trim" || name == "round") && (count == 1 || count == 2) || name == "instr" && count == 2 ||
        (name == "substr" || name == "substring") && (count == 2 || count == 3) || name == "replace" && count == 3 ||
        (name == "min" || name == "max") && count > 1
    if !known {
        return wrong(ctx, "no such function: ${name} with ${count} arguments")
    }
    for i := 0; i < count; i += 1 {
        if is_null(args[i]) {
            return Value.Null
        }
    }
    if name == "min" || name == "max" {
        best := 0
        for i := 1; i < count; i += 1 {
            same_type(ctx, args[0], args[i])?
            order := compare_values(args[i], args[best])
            if name == "min" && order < 0 || name == "max" && order > 0 {
                best = i
            }
        }
        return clone(args[best])
    }
    if name == "abs" {
        if type_rank(args[0]) == 2 && compare_values(args[0], Value.Integer(0)) < 0 {
            return arithmetic(ctx, "-", Value.Integer(0), args[0])
        }
        return arithmetic(ctx, "+", Value.Integer(0), args[0])
    }
    if name == "round" {
        scale := 0
        if count == 2 {
            if !is_integer(args[1]) || whole(args[1]) < 0 || whole(args[1]) > 18 {
                return wrong(ctx, "round needs 0 to 18 digits")
            }
            scale = i64_to_i32(whole(args[1]))
        }
        if type_rank(args[0]) != 2 {
            return fail(ctx, error.TypeMismatch, "round needs a number, not ${type_name(args[0])}")
        }
        if is_integer(args[0]) {
            return clone(args[0])
        }
        return Value.Decimal(number_to_text(round_number(number_of(args[0])?, scale)))
    }
    if name == "length" && type_rank(args[0]) == 4 {
        return Value.Integer(i32_to_i64(len(bytes_of(args[0]))))
    }
    if type_rank(args[0]) != 3 {
        return fail(ctx, error.TypeMismatch, "${name} needs text, not ${type_name(args[0])}")
    }
    return text_call(ctx, name, args)
}

// text_call counts characters and not bytes.
fn text_call(ctx *Context, name str, args []Value) !Value {
    text := bytes_of(args[0])
    if name == "length" {
        return Value.Integer(i32_to_i64(characters(text)))
    }
    if name == "lower" {
        return Value.Text(lower(text))
    }
    if name == "upper" {
        return Value.Text(upper(text))
    }
    if name == "trim" {
        set := " "
        if len(args) == 2 {
            set = as_text(args[1])
        }
        return Value.Text(strings.trim(text, set))
    }
    if name == "replace" {
        return Value.Text(strings.replace(text, as_text(args[1]), as_text(args[2]), -1))
    }
    if name == "instr" {
        at := strings.index(text, as_text(args[1]))
        if at < 0 {
            return Value.Integer(0)
        }
        return Value.Integer(i32_to_i64(characters(text[:at]) + 1))
    }
    if !is_integer(args[1]) || len(args) == 3 && !is_integer(args[2]) {
        return fail(ctx, error.TypeMismatch, "${name} needs integers after the text")
    }
    start := whole(args[1])
    size := i32_to_i64(characters(text))
    if start < 0 {
        start += size + 1
    }
    end := size + 1
    if len(args) == 3 {
        if whole(args[2]) < 0 {
            return wrong(ctx, "the length for ${name} is negative")
        }
        if whole(args[2]) < end - start {
            end = start + whole(args[2])
        }
    }
    if start < 1 {
        start = 1
    }
    if start >= end {
        return Value.Text("")
    }
    return Value.Text(text[byte_offset(text, start - 1):byte_offset(text, end - 1)])
}

fn characters(text str) i32 {
    count := 0
    for at := 0; at < len(text); at = after_character(text, at) {
        count += 1
    }
    return count
}

fn byte_offset(text str, count i64) i32 {
    at := 0
    for i := 0; i32_to_i64(i) < count && at < len(text); i += 1 {
        at = after_character(text, at)
    }
    return at
}
