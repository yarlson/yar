package crypto

import "std/fs"

pub error InvalidKey
pub error InvalidSignature
pub error RandomUnavailable

// Random returns bytes that nobody can guess. `main` and tests that list it get the
// real one. Windows has none, and the result there is RandomUnavailable.
pub interface Random {
    bytes(count i32) !str
}

struct SystemRandom {}

pub fn system_random() Random {
    return SystemRandom{}
}

fn (r SystemRandom) bytes(count i32) !str {
    file := fs.system_read().open_read("/dev/urandom") or |err| {
        return error.RandomUnavailable
    }
    out := ""
    for len(out) < count {
        chunk := file.read(count - len(out)) or |err| {
            close_file(file)
            return error.RandomUnavailable
        }
        if len(chunk) == 0 {
            close_file(file)
            return error.RandomUnavailable
        }
        out += chunk
    }
    close_file(file)
    return out
}

fn close_file(file fs.File) void {
    file.close() or |err| {
        return
    }
}

// equal compares all bytes, so that the time does not show where secrets differ.
pub fn equal(a str, b str) bool {
    if len(a) != len(b) {
        return false
    }
    difference := 0
    for i := 0; i < len(a); i += 1 {
        difference |= a[i] ^ b[i]
    }
    return difference == 0
}

fn be32(value i32) str {
    return chr(value >>> 24) + chr(value >>> 16 & 255) + chr(value >>> 8 & 255) + chr(value & 255)
}

fn be64(value i64) str {
    return be32(i64_to_i32(value >>> 32)) + be32(i64_to_i32(value))
}

fn le32(value i32) str {
    return chr(value & 255) + chr(value >>> 8 & 255) + chr(value >>> 16 & 255) + chr(value >>> 24)
}

fn read_le32(data str, at i32) i32 {
    return data[at] | data[at + 1] << 8 | data[at + 2] << 16 | data[at + 3] << 24
}

fn repeat_byte(value i32, count i32) str {
    out := sb_new()
    for i := 0; i < count; i += 1 {
        sb_write(out, chr(value))
    }
    return sb_finish(out)
}

fn xor_byte(data str, value i32) str {
    out := sb_new()
    for i := 0; i < len(data); i += 1 {
        sb_write(out, chr(data[i] ^ value))
    }
    return sb_finish(out)
}

pub fn hmac_sha256(key str, data str) str {
    if len(key) > 64 {
        key = sha256(key)
    }
    block := key + repeat_byte(0, 64 - len(key))
    return sha256(xor_byte(block, 0x5c) + sha256(xor_byte(block, 0x36) + data))
}

// hkdf_extract and hkdf_expand are from RFC 5869, with SHA-256.
pub fn hkdf_extract(salt str, secret str) str {
    return hmac_sha256(salt, secret)
}

// The length can be at most 255 * 32.
pub fn hkdf_expand(secret str, info str, length i32) str {
    out := ""
    previous := ""
    for i := 1; len(out) < length; i += 1 {
        previous = hmac_sha256(secret, previous + info + chr(i))
        out += previous
    }
    return out[:length]
}
