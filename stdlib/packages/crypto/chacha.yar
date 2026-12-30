package crypto

// ChaCha20-Poly1305 from RFC 8439.

fn quarter(move s [16]i32, a i32, b i32, c i32, d i32) [16]i32 {
    s[a] += s[b]
    s[d] = rotate32(s[d] ^ s[a], 16)
    s[c] += s[d]
    s[b] = rotate32(s[b] ^ s[c], 20)
    s[a] += s[b]
    s[d] = rotate32(s[d] ^ s[a], 24)
    s[c] += s[d]
    s[b] = rotate32(s[b] ^ s[c], 25)
    return s
}

fn chacha_state(key str, nonce str) [16]i32 {
    state := [16]i32{}
    state[0] = 0x61707865
    state[1] = 0x3320646e
    state[2] = 0x79622d32
    state[3] = 0x6b206574
    for i := 0; i < 8; i += 1 {
        state[4 + i] = read_le32(key, i * 4)
    }
    for i := 0; i < 3; i += 1 {
        state[13 + i] = read_le32(nonce, i * 4)
    }
    return state
}

fn chacha_block(state [16]i32) [16]i32 {
    s := state
    for i := 0; i < 10; i += 1 {
        s = quarter(s, 0, 4, 8, 12)
        s = quarter(s, 1, 5, 9, 13)
        s = quarter(s, 2, 6, 10, 14)
        s = quarter(s, 3, 7, 11, 15)
        s = quarter(s, 0, 5, 10, 15)
        s = quarter(s, 1, 6, 11, 12)
        s = quarter(s, 2, 7, 8, 13)
        s = quarter(s, 3, 4, 9, 14)
    }
    for i := 0; i < 16; i += 1 {
        s[i] += state[i]
    }
    return s
}

// chacha_xor encrypts from block 1. Block 0 gives the Poly1305 key.
fn chacha_xor(key str, nonce str, data str) str {
    state := chacha_state(key, nonce)
    out := sb_new()
    block := [16]i32{}
    for i := 0; i < len(data); i += 1 {
        if i % 64 == 0 {
            state[12] += 1
            block = chacha_block(state)
        }
        stream := block[i % 64 / 4] >>> (i % 4 * 8) & 255
        sb_write(out, chr(data[i] ^ stream))
    }
    return sb_finish(out)
}

fn poly1305(key str, data str) str {
    var mask i64 = 0x3ffffff
    r := poly_limbs(key, 0, 16, 0)
    r[0] &= 0x3ffffff
    r[1] &= 0x3ffff03
    r[2] &= 0x3ffc0ff
    r[3] &= 0x3f03fff
    r[4] &= 0x00fffff
    h := [5]i64{}
    for start := 0; start < len(data); start += 16 {
        size := len(data) - start
        if size > 16 {
            size = 16
        }
        m := poly_limbs(data, start, size, 1)
        for i := 0; i < 5; i += 1 {
            h[i] += m[i]
        }
        d := [5]i64{}
        for i := 0; i < 5; i += 1 {
            for j := 0; j < 5; j += 1 {
                if i + j < 5 {
                    d[i + j] += h[i] * r[j]
                } else {
                    d[i + j - 5] += h[i] * r[j] * 5
                }
            }
        }
        var carry i64 = 0
        for i := 0; i < 5; i += 1 {
            d[i] += carry
            carry = d[i] >>> 26
            h[i] = d[i] & mask
        }
        h[0] += carry * 5
        h[1] += h[0] >>> 26
        h[0] &= mask
    }
    for round := 0; round < 2; round += 1 {
        for i := 0; i < 4; i += 1 {
            h[i + 1] += h[i] >>> 26
            h[i] &= mask
        }
        h[0] += (h[4] >>> 26) * 5
        h[4] &= mask
    }
    h[1] += h[0] >>> 26
    h[0] &= mask

    // g = h + 5 - 2^130. It is the result when it is not negative.
    g := [5]i64{}
    var carry i64 = 5
    for i := 0; i < 5; i += 1 {
        g[i] = h[i] + carry
        carry = g[i] >>> 26
        g[i] &= mask
    }
    use_g := 0 - carry
    for i := 0; i < 5; i += 1 {
        h[i] = h[i] & (use_g ^ -1) | g[i] & use_g
    }

    words := [4]i64{}
    words[0] = h[0] | h[1] << 26
    words[1] = h[1] >>> 6 | h[2] << 20
    words[2] = h[2] >>> 12 | h[3] << 14
    words[3] = h[3] >>> 18 | h[4] << 8
    out := sb_new()
    carry = 0
    for i := 0; i < 4; i += 1 {
        carry += (words[i] & 0xffffffff) + (i32_to_i64(read_le32(key, 16 + i * 4)) & 0xffffffff)
        sb_write(out, le32(i64_to_i32(carry)))
        carry = carry >>> 32
    }
    return sb_finish(out)
}

// poly_limbs reads up to 16 bytes as limbs of 26 bits, with an end bit after them.
fn poly_limbs(data str, start i32, size i32, end i32) [5]i64 {
    limbs := [5]i64{}
    for i := 0; i <= size; i += 1 {
        value := end
        if i < size {
            value = data[start + i]
        }
        place := i * 8
        limbs[place / 26] |= i32_to_i64(value) << i32_to_i64(place % 26)
    }
    for i := 0; i < 4; i += 1 {
        limbs[i + 1] |= limbs[i] >>> 26
        limbs[i] &= 0x3ffffff
    }
    return limbs
}

fn chacha_tag(key str, nonce str, extra str, sealed str) str {
    block := chacha_block(chacha_state(key, nonce))
    one_time := sb_new()
    for i := 0; i < 8; i += 1 {
        sb_write(one_time, le32(block[i]))
    }
    sizes := le32(len(extra)) + le32(0) + le32(len(sealed)) + le32(0)
    data := extra + repeat_byte(0, (16 - len(extra) % 16) % 16) + sealed + repeat_byte(0, (16 - len(sealed) % 16) % 16) + sizes
    return poly1305(sb_finish(one_time), data)
}
