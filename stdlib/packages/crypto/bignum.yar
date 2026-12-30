package crypto

// Modulus has an odd modulus and its constants for Montgomery multiplication.
// Numbers are slices of limbs with 26 bits, lowest first, and always below the
// modulus. The time of the arithmetic depends only on the sizes.
struct Modulus {
    limbs []i64
    // The inverse of -limbs[0] modulo 2^26.
    inverse i64
    // R^2 modulo the modulus, where R is 2^(26 * len(limbs)).
    square []i64
}

fn number_from_bytes(data str, size i32) []i64 {
    limbs := zeros(size)
    for i := 0; i < len(data); i += 1 {
        place := (len(data) - 1 - i) * 8
        value := i32_to_i64(data[i])
        if place / 26 < size {
            limbs[place / 26] |= value << i32_to_i64(place % 26) & 0x3ffffff
        }
        if place % 26 > 18 && place / 26 + 1 < size {
            limbs[place / 26 + 1] |= value >>> i32_to_i64(26 - place % 26)
        }
    }
    return limbs
}

fn number_to_bytes(number []i64, count i32) str {
    out := sb_new()
    for i := count - 1; i >= 0; i -= 1 {
        place := i * 8
        var value i64 = 0
        if place / 26 < len(number) {
            value = number[place / 26] >>> i32_to_i64(place % 26)
        }
        if place % 26 > 18 && place / 26 + 1 < len(number) {
            value |= number[place / 26 + 1] << i32_to_i64(26 - place % 26)
        }
        sb_write(out, chr(i64_to_i32(value & 255)))
    }
    return sb_finish(out)
}

fn zeros(size i32) []i64 {
    out := []i64{}
    for i := 0; i < size; i += 1 {
        out = append(out, 0)
    }
    return out
}

fn trim_zeros(data str) str {
    for len(data) > 0 && data[0] == 0 {
        data = data[1:]
    }
    return data
}

fn modulus(data str) !Modulus {
    data = trim_zeros(data)
    // One spare bit keeps a sum of two numbers inside the limbs.
    size := (len(data) * 8 + 1 + 25) / 26
    if len(data) == 0 || size > 158 || data[len(data) - 1] % 2 == 0 {
        return error.InvalidKey
    }
    limbs := number_from_bytes(data, size)
    var inverse i64 = 1
    for i := 0; i < 5; i += 1 {
        inverse = inverse * (2 - limbs[0] * inverse) & 0x3ffffff
    }
    m := Modulus{limbs: limbs, inverse: (0 - inverse) & 0x3ffffff, square: zeros(size)}
    square := reduce_once(m, number_from_bytes(chr(1), size))
    for i := 0; i < 2 * 26 * size; i += 1 {
        square = add(m, square, square)
    }
    m.square = square
    return m
}

// reduce_once subtracts the modulus from a number below twice the modulus.
fn reduce_once(m Modulus, a []i64) []i64 {
    reduced := []i64{}
    var borrow i64 = 0
    for i := 0; i < len(a); i += 1 {
        value := a[i] - m.limbs[i] + borrow
        borrow = value >> 26
        reduced = append(reduced, value & 0x3ffffff)
    }
    // borrow is -1 when the number is already below the modulus.
    for i := 0; i < len(a); i += 1 {
        reduced[i] ^= borrow & (reduced[i] ^ a[i])
    }
    return reduced
}

fn add(m Modulus, a []i64, b []i64) []i64 {
    sum := []i64{}
    var carry i64 = 0
    for i := 0; i < len(a); i += 1 {
        value := a[i] + b[i] + carry
        carry = value >>> 26
        sum = append(sum, value & 0x3ffffff)
    }
    return reduce_once(m, sum)
}

fn subtract(m Modulus, a []i64, b []i64) []i64 {
    difference := []i64{}
    var borrow i64 = 0
    for i := 0; i < len(a); i += 1 {
        value := a[i] - b[i] + borrow
        borrow = value >> 26
        difference = append(difference, value & 0x3ffffff)
    }
    mask := borrow
    var carry i64 = 0
    for i := 0; i < len(a); i += 1 {
        value := difference[i] + (m.limbs[i] & mask) + carry
        carry = value >>> 26
        difference[i] = value & 0x3ffffff
    }
    return difference
}

// multiply returns a * b / R.
fn multiply(m Modulus, a []i64, b []i64) []i64 {
    size := len(m.limbs)
    t := [318]i64{}
    for i := 0; i < size; i += 1 {
        limb := a[i]
        for j := 0; j < size; j += 1 {
            t[i + j] += limb * b[j]
        }
        factor := (t[i] & 0x3ffffff) * m.inverse & 0x3ffffff
        for j := 0; j < size; j += 1 {
            t[i + j] += factor * m.limbs[j]
        }
        t[i + 1] += t[i] >>> 26
    }
    out := []i64{}
    var carry i64 = 0
    for i := size; i < 2 * size; i += 1 {
        value := t[i] + carry
        carry = value >>> 26
        out = append(out, value & 0x3ffffff)
    }
    return reduce_once(m, out)
}

fn to_montgomery(m Modulus, a []i64) []i64 {
    return multiply(m, a, m.square)
}

fn from_montgomery(m Modulus, a []i64) []i64 {
    return multiply(m, a, number_from_bytes(chr(1), len(a)))
}

// power raises a Montgomery number to an exponent in big-endian bytes. It does the
// same work for each bit.
fn power(m Modulus, a []i64, exponent str) []i64 {
    out := to_montgomery(m, number_from_bytes(chr(1), len(a)))
    for i := 0; i < len(exponent) * 8; i += 1 {
        out = multiply(m, out, out)
        bit := i32_to_i64(exponent[i / 8] >>> (7 - i % 8) & 1)
        out = choose(bit, out, multiply(m, out, a))
    }
    return out
}

// choose returns b when bit is 1 and a when it is 0, without a branch.
fn choose(bit i64, a []i64, b []i64) []i64 {
    out := []i64{}
    for i := 0; i < len(a); i += 1 {
        out = append(out, a[i] ^ (0 - bit) & (a[i] ^ b[i]))
    }
    return out
}

fn is_zero(a []i64) bool {
    var all i64 = 0
    for i := 0; i < len(a); i += 1 {
        all |= a[i]
    }
    return all == 0
}

// below tells if big-endian bytes are a number from 1 to limit - 1. It is for
// public values only.
fn below(data str, limit str) bool {
    data = trim_zeros(data)
    limit = trim_zeros(limit)
    if len(data) != len(limit) {
        return len(data) > 0 && len(data) < len(limit)
    }
    for i := 0; i < len(data); i += 1 {
        if data[i] != limit[i] {
            return data[i] < limit[i]
        }
    }
    return false
}

// minus_two is for odd public numbers above 2.
fn minus_two(data str) str {
    last := data[len(data) - 1]
    if last >= 2 {
        return data[:len(data) - 1] + chr(last - 2)
    }
    at := len(data) - 2
    for data[at] == 0 {
        at -= 1
    }
    return data[:at] + chr(data[at] - 1) + repeat_byte(255, len(data) - at - 2) + chr(last + 254)
}
