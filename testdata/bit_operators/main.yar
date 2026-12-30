package main

fn main() i32 {
    mask := (1 << 4) - 1
    print("${0x5A & mask} ${-1 >>> 28} ${-16 >> 2}\n")
    return 0
}

test "precedence follows multiplication and addition" {
    assert 1 | 2 & 3 == 3
    assert 1 << 3 + 1 == 9
    assert 6 ^ 3 | 8 == 13
    assert 2 * 3 & 4 == 4
}

test "shifts of negative numbers" {
    x := -8
    assert x >> 1 == -4
    assert x >>> 1 == 2147483644
    var y i64 = -8
    assert y >> 1 == -4
    assert y >>> 1 == 9223372036854775804
    assert x << 29 == 0
    y = 3
    assert y << 30 == 3221225472
}

test "hexadecimal literals" {
    assert 0xff == 255 && 0x0 == 0
    assert 2000000000 * 2 == 4000000000 && 4000000000 > 1
    assert 0x7fffffffffffffff == 9223372036854775807
    assert [0x2]i32{4, 5}[1] == 5
}

test "compound assignment" {
    x := 12
    x &= 10
    x |= 1
    x ^= 3
    x <<= 4
    x >>= 1
    assert x == 80
    x = -1
    x >>>= 24
    assert x == 255
}

// Each result is built from single bits with ordinary arithmetic.
fn by_bits(a i64, b i64, kind i32) i64 {
    var out i64 = 0
    var weight i64 = 1
    for i := 0; i < 64; i += 1 {
        left := bit(a, i)
        right := bit(b, i)
        sum := left + right
        if kind == 0 && sum == 2 || kind == 1 && sum > 0 || kind == 2 && sum == 1 {
            out += weight
        }
        weight += weight
    }
    return out
}

fn bit(value i64, index i32) i64 {
    if index == 63 {
        if value < 0 {
            return 1
        }
        return 0
    }
    if value < 0 {
        value = value + 9223372036854775807 + 1
    }
    for i := 0; i < index; i += 1 {
        value = value / 2
    }
    return value % 2
}

test "bits match arithmetic" (a i64, b i64) {
    assert a & b == by_bits(a, b, 0)
    assert a | b == by_bits(a, b, 1)
    assert a ^ b == by_bits(a, b, 2)
    count := a & 63
    var rebuilt i64 = 0
    for i := 0; i < 64; i += 1 {
        if i32_to_i64(i) >= count {
            place := i32_to_i64(i) - count
            rebuilt |= (b >>> i32_to_i64(i) & 1) << place
        }
    }
    assert b >>> count == rebuilt
}

test "i32 wraps to 32 bits" (a i32, b i32) {
    wide := i32_to_i64(a) ^ i32_to_i64(b)
    assert i32_to_i64(a ^ b) == wide
    count := b & 31
    assert i32_to_i64(a >>> count) & 4294967295 == (i32_to_i64(a) & 4294967295) >>> i32_to_i64(count)
}
