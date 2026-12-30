package strings

pub error IntegerOverflow
pub error InvalidInteger

pub fn contains(s str, substr str) bool {
    if len(substr) == 0 {
        return true
    }
    if len(substr) > len(s) {
        return false
    }
    limit := len(s) - len(substr) + 1
    i := 0
    for i < limit {
        if s[i:i + len(substr)] == substr {
            return true
        }
        i = i + 1
    }
    return false
}

pub fn has_prefix(s str, prefix str) bool {
    if len(prefix) > len(s) {
        return false
    }
    return s[0:len(prefix)] == prefix
}

pub fn has_suffix(s str, suffix str) bool {
    if len(suffix) > len(s) {
        return false
    }
    return s[len(s) - len(suffix):len(s)] == suffix
}

pub fn index(s str, substr str) i32 {
    if len(substr) == 0 {
        return 0
    }
    if len(substr) > len(s) {
        return -1
    }
    limit := len(s) - len(substr) + 1
    i := 0
    for i < limit {
        if s[i:i + len(substr)] == substr {
            return i
        }
        i = i + 1
    }
    return -1
}

pub fn count(s str, substr str) i32 {
    if len(substr) == 0 {
        return len(s) + 1
    }
    n := 0
    i := 0
    for i <= len(s) - len(substr) {
        if s[i:i + len(substr)] == substr {
            n = n + 1
            i = i + len(substr)
        } else {
            i = i + 1
        }
    }
    return n
}

pub fn repeat(s str, n i32) str {
    if n <= 0 {
        return ""
    }
    result := sb_new()
    for i := 0; i < n; i += 1 {
        sb_write(result, s)
    }
    return sb_finish(result)
}

pub fn replace(s str, old str, new str, n i32) str {
    if len(old) == 0 {
        return s
    }
    result := ""
    remaining := s
    replaced := 0
    for n < 0 || replaced < n {
        idx := index(remaining, old)
        if idx < 0 {
            break
        }
        result = result + remaining[0:idx] + new
        remaining = remaining[idx + len(old):len(remaining)]
        replaced = replaced + 1
    }
    result = result + remaining
    return result
}

fn contains_byte(cutset str, b i32) bool {
    i := 0
    for i < len(cutset) {
        if cutset[i] == b {
            return true
        }
        i = i + 1
    }
    return false
}

pub fn trim_left(s str, cutset str) str {
    i := 0
    for i < len(s) {
        if !contains_byte(cutset, s[i]) {
            return s[i:len(s)]
        }
        i = i + 1
    }
    return ""
}

pub fn trim_right(s str, cutset str) str {
    i := len(s) - 1
    for i >= 0 {
        if !contains_byte(cutset, s[i]) {
            return s[0:i + 1]
        }
        i = i - 1
    }
    return ""
}

pub fn join(parts []str, sep str) str {
    if len(parts) == 0 {
        return ""
    }
    result := parts[0]
    i := 1
    for i < len(parts) {
        result = result + sep + parts[i]
        i = i + 1
    }
    return result
}

pub fn from_byte(b i32) str {
    return chr(b)
}

// Accumulates a negative value because its range includes the minimum i64.
fn parse_digits(s str, start i32, negative bool) !i64 {
    if start >= len(s) {
        return error.InvalidInteger
    }
    minimum := -9223372036854775807 - 1
    result := i32_to_i64(0)
    for i := start; i < len(s); i += 1 {
        b := s[i]
        if b < 48 || b > 57 {
            return error.InvalidInteger
        }
        digit := i32_to_i64(b - 48)
        if result < (minimum + digit) / 10 {
            return error.IntegerOverflow
        }
        result = result * 10 - digit
    }
    if negative {
        return result
    }
    if result == minimum {
        return error.IntegerOverflow
    }
    return -result
}

pub fn split(s str, sep str) []str {
    result := []str{}
    if len(sep) == 0 {
        i := 0
        for i < len(s) {
            result = append(result, s[i:i + 1])
            i = i + 1
        }
        return result
    }
    remaining := s
    for len(remaining) > 0 {
        idx := index(remaining, sep)
        if idx < 0 {
            break
        }
        result = append(result, remaining[0:idx])
        remaining = remaining[idx + len(sep):len(remaining)]
    }
    result = append(result, remaining)
    return result
}

pub fn trim(s str, cutset str) str {
    return trim_right(trim_left(s, cutset), cutset)
}

pub fn to_lower(s str) str {
    sb := sb_new()
    i := 0
    for i < len(s) {
        b := s[i]
        if b >= 65 && b <= 90 {
            sb_write(sb, chr(b + 32))
        } else {
            sb_write(sb, s[i:i + 1])
        }
        i = i + 1
    }
    return sb_finish(sb)
}

pub fn to_upper(s str) str {
    sb := sb_new()
    i := 0
    for i < len(s) {
        b := s[i]
        if b >= 97 && b <= 122 {
            sb_write(sb, chr(b - 32))
        } else {
            sb_write(sb, s[i:i + 1])
        }
        i = i + 1
    }
    return sb_finish(sb)
}

pub fn parse_i64(s str) !i64 {
    if len(s) == 0 {
        return error.InvalidInteger
    }
    if s[0] == 45 {
        return parse_digits(s, 1, true)
    }
    if s[0] == 43 {
        return parse_digits(s, 1, false)
    }
    return parse_digits(s, 0, false)
}
