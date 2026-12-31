package crypto

// RSA signatures from RFC 8017.

pub enum Hash {
    SHA256
    SHA384
    SHA512
}

pub struct RSAKey {
    modulus str
    exponent str
}

pub fn digest(hash Hash, data str) str {
    match hash {
    case Hash.SHA256 {
        return sha256(data)
    }
    case Hash.SHA384 {
        return sha384(data)
    }
    case Hash.SHA512 {
        return sha512(data)
    }
    }
}

// rsa_key makes a public or private key from big-endian numbers. The modulus has
// 2048 to 4096 bits.
pub fn rsa_key(modulus str, exponent str) !RSAKey {
    modulus = trim_zeros(modulus)
    exponent = trim_zeros(exponent)
    if len(modulus) < 256 || len(modulus) > 512 || modulus[len(modulus) - 1] % 2 == 0 ||
        len(exponent) == 0 || len(exponent) > len(modulus) || exponent[len(exponent) - 1] % 2 == 0 || exponent == chr(1) {
        return error.InvalidKey
    }
    return RSAKey{modulus: modulus, exponent: exponent}
}

pub fn (key RSAKey) size() i32 {
    return len(key.modulus)
}

fn (key RSAKey) apply(number str) !str {
    if len(number) != len(key.modulus) || !below(number, key.modulus) {
        return error.InvalidSignature
    }
    m := modulus(key.modulus)?
    return number_to_bytes(from_montgomery(m, power(m, element(m, number), key.exponent)), len(key.modulus))
}

// verify_pkcs1 checks an RSASSA-PKCS1-v1_5 signature, which certificates use.
pub fn (key RSAKey) verify_pkcs1(hash Hash, digest str, signature str) !void {
    prefix := pkcs1_prefix(hash) + digest
    filler := len(key.modulus) - len(prefix) - 3
    want := chr(0) + chr(1) + repeat_byte(255, filler) + chr(0) + prefix
    if key.apply(signature)? != want {
        return error.InvalidSignature
    }
}

fn pkcs1_prefix(hash Hash) str {
    match hash {
    case Hash.SHA256 {
        return from_hex("3031300d060960864801650304020105000420")
    }
    case Hash.SHA384 {
        return from_hex("3041300d060960864801650304020205000430")
    }
    case Hash.SHA512 {
        return from_hex("3051300d060960864801650304020305000440")
    }
    }
}

// mask is MGF1.
fn mask(hash Hash, seed str, length i32) str {
    out := ""
    for i := 0; len(out) < length; i += 1 {
        out += digest(hash, seed + be32(i))
    }
    return out[:length]
}

fn xor(a str, b str) str {
    out := sb_new()
    for i := 0; i < len(a); i += 1 {
        sb_write(out, chr(a[i] ^ b[i]))
    }
    return sb_finish(out)
}

// unused_bits is the number of high bits of the first byte that must be zero. The
// encoded message has one bit less than the modulus.
fn (key RSAKey) unused_bits() i32 {
    bits := 0
    for value := key.modulus[0]; value > 0; value = value >>> 1 {
        bits += 1
    }
    return 9 - bits
}

// verify_pss checks an RSASSA-PSS signature with a salt as long as the digest.
pub fn (key RSAKey) verify_pss(hash Hash, digest_value str, signature str) !void {
    message := key.apply(signature)?
    unused := key.unused_bits()
    if unused == 8 {
        if message[0] != 0 {
            return error.InvalidSignature
        }
        message = message[1:]
        unused = 0
    }
    size := len(digest_value)
    split := len(message) - size - 1
    if message[len(message) - 1] != 0xbc || message[0] >>> (8 - unused) != 0 {
        return error.InvalidSignature
    }
    h := message[split:split + size]
    block := xor(message[:split], mask(hash, h, split))
    block = chr(block[0] & (255 >>> unused)) + block[1:]
    salt := block[split - size:]
    if block[:split - size] != repeat_byte(0, split - size - 1) + chr(1) {
        return error.InvalidSignature
    }
    if digest(hash, repeat_byte(0, 8) + digest_value + salt) != h {
        return error.InvalidSignature
    }
}

// sign_pss signs a SHA-256 digest. The key must have the private exponent, and the
// salt is 32 bytes from Random.
pub fn (key RSAKey) sign_pss(digest_value str, salt str) !str {
    if len(salt) != 32 {
        return error.InvalidKey
    }
    unused := key.unused_bits()
    size := len(key.modulus)
    lead := ""
    if unused == 8 {
        lead = chr(0)
        size -= 1
        unused = 0
    }
    split := size - 33
    h := sha256(repeat_byte(0, 8) + digest_value + salt)
    block := repeat_byte(0, split - 33) + chr(1) + salt
    block = xor(block, mask(Hash.SHA256, h, split))
    block = chr(block[0] & (255 >>> unused)) + block[1:]
    return key.apply(lead + block + h + chr(0xbc))
}
