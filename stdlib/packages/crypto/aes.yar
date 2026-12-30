package crypto

// AES-128-GCM from FIPS 197 and SP 800-38D.
//
// The usual table of the S-box would show key bits through the cache. This code
// works on 64 bytes at the same time instead: plane i holds bit i of each byte.

fn planes_from_bytes(data str) [8]i64 {
    planes := [8]i64{}
    for i := 0; i < len(data); i += 1 {
        value := i32_to_i64(data[i])
        for bit := 0; bit < 8; bit += 1 {
            planes[bit] |= (value >>> i32_to_i64(bit) & 1) << i32_to_i64(i)
        }
    }
    return planes
}

fn planes_to_bytes(planes [8]i64, count i32) str {
    out := sb_new()
    for i := 0; i < count; i += 1 {
        var value i64 = 0
        for bit := 0; bit < 8; bit += 1 {
            value |= (planes[bit] >>> i32_to_i64(i) & 1) << i32_to_i64(bit)
        }
        sb_write(out, chr(i64_to_i32(value)))
    }
    return sb_finish(out)
}

// reduce_planes divides by x^8 + x^4 + x^3 + x + 1.
fn reduce_planes(move t [15]i64) [8]i64 {
    for i := 14; i >= 8; i -= 1 {
        t[i - 8] ^= t[i]
        t[i - 7] ^= t[i]
        t[i - 5] ^= t[i]
        t[i - 4] ^= t[i]
    }
    out := [8]i64{}
    for i := 0; i < 8; i += 1 {
        out[i] = t[i]
    }
    return out
}

fn multiply_planes(a [8]i64, b [8]i64) [8]i64 {
    t := [15]i64{}
    for i := 0; i < 8; i += 1 {
        for j := 0; j < 8; j += 1 {
            t[i + j] ^= a[i] & b[j]
        }
    }
    return reduce_planes(t)
}

fn square_planes(a [8]i64) [8]i64 {
    t := [15]i64{}
    for i := 0; i < 8; i += 1 {
        t[i * 2] = a[i]
    }
    return reduce_planes(t)
}

// substitute computes x^254, which is the inverse, and then the affine map.
fn substitute(x [8]i64) [8]i64 {
    x2 := square_planes(x)
    x3 := multiply_planes(x2, x)
    x12 := square_planes(square_planes(x3))
    x15 := multiply_planes(x12, x3)
    x240 := square_planes(square_planes(square_planes(square_planes(x15))))
    x252 := multiply_planes(x240, x12)
    y := multiply_planes(x252, x2)
    out := [8]i64{}
    for i := 0; i < 8; i += 1 {
        out[i] = y[i] ^ y[(i + 4) % 8] ^ y[(i + 5) % 8] ^ y[(i + 6) % 8] ^ y[(i + 7) % 8]
        if 0x63 >>> i & 1 == 1 {
            out[i] ^= -1
        }
    }
    return out
}

// Byte i of a block is in row i % 4 and column i / 4.
fn shift_rows(move x [8]i64) [8]i64 {
    for i := 0; i < 8; i += 1 {
        v := x[i]
        x[i] = v & 0x1111111111111111 |
            v >>> 4 & 0x0222022202220222 | v << 12 & 0x2000200020002000 |
            v >>> 8 & 0x0044004400440044 | v << 8 & 0x4400440044004400 |
            v >>> 12 & 0x0008000800080008 | v << 4 & (0x0888088808880888 << 4)
    }
    return x
}

fn mix_columns(x [8]i64) [8]i64 {
    next := [8]i64{}
    pair := [8]i64{}
    for i := 0; i < 8; i += 1 {
        next[i] = x[i] >>> 1 & 0x7777777777777777 | (x[i] & 0x1111111111111111) << 3
        pair[i] = x[i] ^ next[i]
    }
    out := [8]i64{}
    for i := 0; i < 8; i += 1 {
        across := pair[i] >>> 2 & 0x3333333333333333 | (pair[i] & 0x3333333333333333) << 2
        out[i] = next[i] ^ across
        if i > 0 {
            out[i] ^= pair[i - 1]
        }
        if i == 1 || i == 3 || i == 4 {
            out[i] ^= pair[7]
        }
    }
    out[0] ^= pair[7]
    return out
}

// aes_keys returns the round keys, each repeated for four blocks.
fn aes_keys(key str) [11][8]i64 {
    keys := [11][8]i64{}
    current := key
    round_constant := 1
    for round := 0; round < 11; round += 1 {
        keys[round] = planes_from_bytes(current + current + current + current)
        last := current[13:] + current[12:13]
        word := planes_to_bytes(substitute(planes_from_bytes(last)), 4)
        word = chr(word[0] ^ round_constant) + word[1:]
        round_constant = round_constant << 1
        if round_constant > 255 {
            round_constant ^= 0x11b
        }
        next := ""
        for i := 0; i < 4; i += 1 {
            word = xor(word, current[i * 4:i * 4 + 4])
            next += word
        }
        current = next
    }
    return keys
}

fn aes_blocks(keys [11][8]i64, data str) [8]i64 {
    state := planes_from_bytes(data)
    for i := 0; i < 8; i += 1 {
        state[i] ^= keys[0][i]
    }
    for round := 1; round < 11; round += 1 {
        state = shift_rows(substitute(state))
        if round < 10 {
            state = mix_columns(state)
        }
        for i := 0; i < 8; i += 1 {
            state[i] ^= keys[round][i]
        }
    }
    return state
}

// gcm_xor encrypts from counter 2. Counter 1 encrypts the tag.
fn gcm_xor(keys [11][8]i64, nonce str, data str) str {
    out := sb_new()
    counter := 2
    for start := 0; start < len(data); start += 64 {
        end := start + 64
        if end > len(data) {
            end = len(data)
        }
        blocks := ""
        for i := 0; i < 4; i += 1 {
            blocks += nonce + be32(counter)
            counter += 1
        }
        state := aes_blocks(keys, blocks)
        block := planes_from_bytes(data[start:end])
        for i := 0; i < 8; i += 1 {
            state[i] ^= block[i]
        }
        sb_write(out, planes_to_bytes(state, end - start))
    }
    return sb_finish(out)
}

fn read_be64(data str, at i32) i64 {
    var value i64 = 0
    for i := 0; i < 8; i += 1 {
        value <<= 8
        if at + i < len(data) {
            value |= i32_to_i64(data[at + i])
        }
    }
    return value
}

// GhashKey has the hash key times x^i for each i.
struct GhashKey {
    high [128]i64
    low [128]i64
}

fn ghash_key(block str) GhashKey {
    out := GhashKey{}
    high := read_be64(block, 0)
    low := read_be64(block, 8)
    for i := 0; i < 128; i += 1 {
        out.high[i] = high
        out.low[i] = low
        out_bit := low & 1
        low = low >>> 1 | high << 63
        high = high >>> 1 ^ (0 - out_bit) & (0xe1 << 56)
    }
    return out
}

fn ghash(key GhashKey, extra str, sealed str) str {
    high := [1]i64{}
    low := [1]i64{}
    parts := []str{extra, sealed, be64(i32_to_i64(len(extra)) * 8) + be64(i32_to_i64(len(sealed)) * 8)}
    for part := 0; part < 3; part += 1 {
        data := parts[part]
        for start := 0; start < len(data); start += 16 {
            x := high[0] ^ read_be64(data, start)
            y := low[0] ^ read_be64(data, start + 8)
            var sum_high i64 = 0
            var sum_low i64 = 0
            for i := 0; i < 64; i += 1 {
                mask := x >> 63
                x <<= 1
                sum_high ^= key.high[i] & mask
                sum_low ^= key.low[i] & mask
            }
            for i := 64; i < 128; i += 1 {
                mask := y >> 63
                y <<= 1
                sum_high ^= key.high[i] & mask
                sum_low ^= key.low[i] & mask
            }
            high[0] = sum_high
            low[0] = sum_low
        }
    }
    return be64(high[0]) + be64(low[0])
}

fn gcm_tag(keys [11][8]i64, nonce str, extra str, sealed str) str {
    first := planes_to_bytes(aes_blocks(keys, repeat_byte(0, 16) + nonce + be32(1)), 32)
    return xor(ghash(ghash_key(first[:16]), extra, sealed), first[16:])
}
