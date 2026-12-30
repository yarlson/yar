package sql

pub error Busy
pub error CannotOpen
pub error Constraint
pub error Corrupt
pub error IO
pub error InvalidArgument
pub error InvalidSQL
pub error LimitExceeded
pub error NoRows
pub error NotFound
pub error OutOfRange
pub error TypeMismatch

pub enum Value {
    Null
    Integer { value i64 }
    // An exact number as text, because Yar has no floating-point type.
    Decimal { text str }
    Text { value str }
    Boolean { value bool }
    Blob { bytes str }
}

pub struct Row {
    columns []str
    values []Value
}

pub fn text(value str) Value {
    return Value.Text(value)
}

pub fn integer(value i64) Value {
    return Value.Integer(value)
}

pub fn boolean(value bool) Value {
    return Value.Boolean(value)
}

// decimal takes text such as "-12.50".
pub fn decimal(value str) Value {
    return Value.Decimal(value)
}

pub fn (row Row) columns() []str {
    return clone(row.columns)
}

pub fn (row Row) get(name str) !Value {
    for i := 0; i < len(row.columns); i += 1 {
        if row.columns[i] == name {
            return clone(row.values[i])
        }
    }
    return error.NotFound
}

pub fn (row Row) is_null(name str) !bool {
    return is_null(row.get(name)?)
}

pub fn (row Row) as_str(name str) !str {
    match row.get(name)? {
    case Value.Text(found) {
        return found.value
    }
    else {
        return error.TypeMismatch
    }
    }
}

pub fn (row Row) as_i64(name str) !i64 {
    match row.get(name)? {
    case Value.Integer(found) {
        return found.value
    }
    else {
        return error.TypeMismatch
    }
    }
}

pub fn (row Row) as_i32(name str) !i32 {
    value := row.as_i64(name)?
    if value < -2147483648 || value > 2147483647 {
        return error.OutOfRange
    }
    return i64_to_i32(value)
}

pub fn (row Row) as_bool(name str) !bool {
    match row.get(name)? {
    case Value.Boolean(found) {
        return found.value
    }
    else {
        return error.TypeMismatch
    }
    }
}
