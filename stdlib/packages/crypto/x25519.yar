package crypto

// X25519 from RFC 7748. A field element has 16 limbs of 16 bits modulo 2^255 - 19.

fn fe_carry(move f [16]i64) [16]i64 {
    for i := 0; i < 16; i += 1 {
        carry := f[i] >> 16
        f[i] -= carry << 16
        if i < 15 {
            f[i + 1] += carry
        } else {
            f[0] += 38 * carry
        }
    }
    return f
}

fn fe_add(a [16]i64, b [16]i64) [16]i64 {
    out := a
    for i := 0; i < 16; i += 1 {
        out[i] += b[i]
    }
    return out
}

fn fe_subtract(a [16]i64, b [16]i64) [16]i64 {
    out := a
    for i := 0; i < 16; i += 1 {
        out[i] -= b[i]
    }
    return out
}

fn fe_multiply(a [16]i64, b [16]i64) [16]i64 {
    t := [31]i64{}
    for i := 0; i < 16; i += 1 {
        for j := 0; j < 16; j += 1 {
            t[i + j] += a[i] * b[j]
        }
    }
    out := [16]i64{}
    for i := 0; i < 15; i += 1 {
        out[i] = t[i] + 38 * t[i + 16]
    }
    out[15] = t[15]
    return fe_carry(fe_carry(out))
}

// fe_invert computes a^(p - 2).
fn fe_invert(a [16]i64) [16]i64 {
    out := a
    for i := 253; i >= 0; i -= 1 {
        out = fe_multiply(out, out)
        if i != 2 && i != 4 {
            out = fe_multiply(out, a)
        }
    }
    return out
}

// fe_choose returns b when bit is 1 and a when it is 0, without a branch.
fn fe_choose(bit i64, a [16]i64, b [16]i64) [16]i64 {
    out := a
    for i := 0; i < 16; i += 1 {
        out[i] ^= (0 - bit) & (a[i] ^ b[i])
    }
    return out
}

fn fe_bytes(a [16]i64) str {
    t := fe_carry(fe_carry(fe_carry(a)))
    for round := 0; round < 2; round += 1 {
        m := [16]i64{}
        m[0] = t[0] - 0xffed
        for i := 1; i < 15; i += 1 {
            m[i] = t[i] - 0xffff - (m[i - 1] >> 16 & 1)
            m[i - 1] &= 0xffff
        }
        m[15] = t[15] - 0x7fff - (m[14] >> 16 & 1)
        negative := m[15] >> 16 & 1
        m[14] &= 0xffff
        t = fe_choose(1 - negative, t, m)
    }
    out := sb_new()
    for i := 0; i < 16; i += 1 {
        sb_write(out, chr(i64_to_i32(t[i] & 255)) + chr(i64_to_i32(t[i] >> 8 & 255)))
    }
    return sb_finish(out)
}

// x25519 multiplies a point by a secret. Both have 32 bytes. A point that gives
// zero is InvalidKey.
pub fn x25519(secret str, point str) !str {
    if len(secret) != 32 || len(point) != 32 {
        return error.InvalidKey
    }
    x := [16]i64{}
    for i := 0; i < 16; i += 1 {
        x[i] = i32_to_i64(point[i * 2] | point[i * 2 + 1] << 8)
    }
    x[15] &= 0x7fff
    a := [16]i64{1}
    b := x
    c := [16]i64{}
    d := [16]i64{1}
    a24 := [16]i64{0xdb41, 1}
    for i := 254; i >= 0; i -= 1 {
        byte := secret[i / 8]
        if i / 8 == 0 {
            byte &= 248
        }
        if i / 8 == 31 {
            byte = byte & 127 | 64
        }
        bit := i32_to_i64(byte >>> (i % 8) & 1)
        a1 := fe_choose(bit, a, b)
        b1 := fe_choose(bit, b, a)
        c1 := fe_choose(bit, c, d)
        d1 := fe_choose(bit, d, c)
        sum := fe_add(a1, c1)
        difference := fe_subtract(a1, c1)
        cross := fe_multiply(fe_add(b1, d1), difference)
        other := fe_multiply(fe_subtract(b1, d1), sum)
        sum = fe_multiply(sum, sum)
        difference = fe_multiply(difference, difference)
        gap := fe_subtract(sum, difference)
        a1 = fe_multiply(sum, difference)
        c1 = fe_multiply(gap, fe_add(fe_multiply(gap, a24), sum))
        b1 = fe_add(cross, other)
        b1 = fe_multiply(b1, b1)
        d1 = fe_subtract(cross, other)
        d1 = fe_multiply(fe_multiply(d1, d1), x)
        a = fe_choose(bit, a1, b1)
        b = fe_choose(bit, b1, a1)
        c = fe_choose(bit, c1, d1)
        d = fe_choose(bit, d1, c1)
    }
    out := fe_bytes(fe_multiply(a, fe_invert(c)))
    if equal(out, repeat_byte(0, 32)) {
        return error.InvalidKey
    }
    return out
}

pub fn x25519_public(secret str) !str {
    return x25519(secret, chr(9) + repeat_byte(0, 31))
}
