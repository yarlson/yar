package sql

// Number is digits / 10^scale. Its size stays below 10^18 and its scale at most 18,
// so that two scales can be compared without an overflow.
struct Number {
    digits i64
    scale i32
}

fn power_of_ten(exponent i32) i64 {
    var out i64 = 1
    for i := 0; i < exponent; i += 1 {
        out *= 10
    }
    return out
}

fn in_range(digits i64) bool {
    return digits > -1000000000000000000 && digits < 1000000000000000000
}

fn number_from_text(text str) !Number {
    start := 0
    negative := false
    if len(text) > 0 && (text[0] == '-' || text[0] == '+') {
        negative = text[0] == '-'
        start = 1
    }
    var digits i64 = 0
    scale := 0
    count := 0
    point := false
    for at := start; at < len(text); at += 1 {
        c := text[at]
        if c == '.' && !point {
            point = true
            continue
        }
        if c < '0' || c > '9' {
            return error.InvalidArgument
        }
        count += 1
        digits = digits * 10 + i32_to_i64(c - '0')
        if point {
            scale += 1
        }
        if !in_range(digits) || scale > 18 {
            return error.OutOfRange
        }
    }
    if count == 0 {
        return error.InvalidArgument
    }
    if negative {
        digits = 0 - digits
    }
    return Number{digits: digits, scale: scale}
}

fn number_to_text(number Number) str {
    digits := number.digits
    sign := ""
    if digits < 0 {
        sign = "-"
        digits = 0 - digits
    }
    text := to_str(digits)
    for len(text) <= number.scale {
        text = "0" + text
    }
    if number.scale == 0 {
        return sign + text
    }
    point := len(text) - number.scale
    return sign + text[:point] + "." + text[point:]
}

fn trimmed(number Number) Number {
    for number.scale > 0 && number.digits % 10 == 0 {
        number.digits = number.digits / 10
        number.scale -= 1
    }
    return number
}

fn multiply_digits(a i64, b i64) !i64 {
    if a == 0 || b == 0 {
        return 0
    }
    product := a * b
    if !in_range(product) || product / b != a {
        return error.OutOfRange
    }
    return product
}

fn with_scale(number Number, scale i32) !Number {
    return Number{digits: multiply_digits(number.digits, power_of_ten(scale - number.scale))?, scale: scale}
}

fn add_numbers(a Number, b Number) !Number {
    scale := a.scale
    if b.scale > scale {
        scale = b.scale
    }
    digits := with_scale(a, scale)?.digits + with_scale(b, scale)?.digits
    if !in_range(digits) {
        return error.OutOfRange
    }
    return Number{digits: digits, scale: scale}
}

fn multiply_numbers(a Number, b Number) !Number {
    if a.scale + b.scale > 18 {
        a = trimmed(a)
        b = trimmed(b)
    }
    if a.scale + b.scale > 18 {
        return error.OutOfRange
    }
    return Number{digits: multiply_digits(a.digits, b.digits)?, scale: a.scale + b.scale}
}

// divide_numbers gives up to 17 digits and rounds the last one.
fn divide_numbers(a Number, b Number) !Number {
    b = trimmed(b)
    divisor := b.digits
    if divisor == 0 || divisor > 900000000000000000 || divisor < -900000000000000000 {
        return error.OutOfRange
    }
    digits := a.digits / divisor
    rest := a.digits % divisor
    scale := a.scale - b.scale
    for scale < 0 || rest != 0 && scale < 18 && digits < 10000000000000000 && digits > -10000000000000000 {
        rest *= 10
        digits = multiply_digits(digits, 10)? + rest / divisor
        rest = rest % divisor
        scale += 1
    }
    if size_of(rest) >= size_of(divisor) - size_of(rest) {
        if (rest < 0) == (divisor < 0) {
            digits += 1
        } else {
            digits -= 1
        }
    }
    return trimmed(Number{digits: digits, scale: scale})
}

fn size_of(value i64) i64 {
    if value < 0 {
        return 0 - value
    }
    return value
}

// round_number keeps this number of digits after the point.
fn round_number(number Number, scale i32) Number {
    if number.scale <= scale {
        return number
    }
    unit := power_of_ten(number.scale - scale)
    rest := number.digits % unit
    digits := number.digits / unit
    if size_of(rest) >= unit - size_of(rest) {
        if rest < 0 {
            digits -= 1
        } else {
            digits += 1
        }
    }
    return Number{digits: digits, scale: scale}
}

fn compare_numbers(a Number, b Number) i32 {
    first := a.digits / power_of_ten(a.scale)
    second := b.digits / power_of_ten(b.scale)
    if first == second {
        first = a.digits % power_of_ten(a.scale) * power_of_ten(18 - a.scale)
        second = b.digits % power_of_ten(b.scale) * power_of_ten(18 - b.scale)
    }
    return order_of(first, second)
}

fn order_of(a i64, b i64) i32 {
    if a < b {
        return -1
    }
    if a > b {
        return 1
    }
    return 0
}

// type_rank orders values of different types.
fn type_rank(value Value) i32 {
    match value {
    case Value.Null {
        return 0
    }
    case Value.Boolean(_) {
        return 1
    }
    case Value.Integer(_) {
        return 2
    }
    case Value.Decimal(_) {
        return 2
    }
    case Value.Text(_) {
        return 3
    }
    case Value.Blob(_) {
        return 4
    }
    }
}

fn type_name(value Value) str {
    match value {
    case Value.Null {
        return "null"
    }
    case Value.Boolean(_) {
        return "boolean"
    }
    case Value.Integer(_) {
        return "integer"
    }
    case Value.Decimal(_) {
        return "decimal"
    }
    case Value.Text(_) {
        return "text"
    }
    case Value.Blob(_) {
        return "blob"
    }
    }
}

fn is_null(value Value) bool {
    return type_rank(value) == 0
}

fn is_integer(value Value) bool {
    match value {
    case Value.Integer(_) {
        return true
    }
    else {
        return false
    }
    }
}

// whole returns the integer of a value that is one, and otherwise 0.
fn whole(value Value) i64 {
    match value {
    case Value.Integer(found) {
        return found.value
    }
    case Value.Boolean(found) {
        if found.value {
            return 1
        }
        return 0
    }
    else {
        return 0
    }
    }
}

fn bytes_of(value Value) str {
    match value {
    case Value.Text(found) {
        return found.value
    }
    case Value.Blob(found) {
        return found.bytes
    }
    case Value.Decimal(found) {
        return found.text
    }
    else {
        return ""
    }
    }
}

fn number_of(value Value) !Number {
    if is_integer(value) {
        digits := whole(value)
        if !in_range(digits) {
            return error.OutOfRange
        }
        return Number{digits: digits, scale: 0}
    }
    return number_from_text(bytes_of(value))
}

fn compare_bytes(a str, b str) i32 {
    size := len(a)
    if len(b) < size {
        size = len(b)
    }
    for i := 0; i < size; i += 1 {
        if a[i] != b[i] {
            return a[i] - b[i]
        }
    }
    return len(a) - len(b)
}

// compare_values orders any two values. Integers and decimals compare as numbers.
fn compare_values(a Value, b Value) i32 {
    rank := type_rank(a)
    other := type_rank(b)
    if rank != other {
        return rank - other
    }
    if rank == 0 {
        return 0
    }
    if rank > 2 {
        return compare_bytes(bytes_of(a), bytes_of(b))
    }
    if rank == 1 || is_integer(a) && is_integer(b) {
        return order_of(whole(a), whole(b))
    }
    first := number_of(a) or |err| {
        // Only an integer above 10^18 has no decimal form.
        return order_of(whole(a), 0)
    }
    second := number_of(b) or |err| {
        return order_of(0, whole(b))
    }
    return compare_numbers(first, second)
}

// key_text gives equal values the same text.
fn key_text(value Value) str {
    match value {
    case Value.Null {
        return "n"
    }
    case Value.Boolean(found) {
        if found.value {
            return "t"
        }
        return "f"
    }
    case Value.Integer(found) {
        return "i${found.value};"
    }
    case Value.Decimal(found) {
        number := number_from_text(found.text) or |err| {
            return "d${found.text};"
        }
        return "i${number_to_text(trimmed(number))};"
    }
    case Value.Text(found) {
        return "s${len(found.value)}:${found.value}"
    }
    case Value.Blob(found) {
        return "b${len(found.bytes)}:" + found.bytes
    }
    }
}

fn keys_text(values []Value) str {
    out := sb_new()
    for i := 0; i < len(values); i += 1 {
        sb_write(out, key_text(values[i]))
    }
    return sb_finish(out)
}
