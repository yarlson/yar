package crypto

// ECDSA with the curves P-256 and P-384 from FIPS 186-5.

pub enum Curve {
    P256
    P384
}

struct Field {
    p Modulus
    b []i64
    n Modulus
    p_bytes str
    n_bytes str
    generator Point
}

// Point has projective coordinates in Montgomery form. Zero has z = 0.
struct Point {
    x []i64
    y []i64
    z []i64
}

fn curve_field(curve Curve) !Field {
    match curve {
    case Curve.P256 {
        return new_field(
            from_hex("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff"),
            from_hex("5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b"),
            from_hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551"),
            from_hex("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"),
            from_hex("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"),
        )
    }
    case Curve.P384 {
        return new_field(
            from_hex("fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff"),
            from_hex("b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef"),
            from_hex("ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973"),
            from_hex("aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7"),
            from_hex("3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f"),
        )
    }
    }
}

fn from_hex(text str) str {
    out := sb_new()
    for i := 0; i < len(text); i += 2 {
        sb_write(out, chr(hex_value(text[i]) << 4 | hex_value(text[i + 1])))
    }
    return sb_finish(out)
}

fn hex_value(digit i32) i32 {
    if digit >= 'a' {
        return digit - 'a' + 10
    }
    return digit - '0'
}

fn new_field(p_bytes str, b str, n_bytes str, x str, y str) !Field {
    p := modulus(p_bytes)?
    n := modulus(n_bytes)?
    generator := new_point(p, x, y)
    b_limbs := element(p, b)
    return Field{p: p, b: b_limbs, n: n, p_bytes: p_bytes, n_bytes: n_bytes, generator: generator}
}

fn element(m Modulus, data str) []i64 {
    return to_montgomery(m, number_from_bytes(data, len(m.limbs)))
}

fn new_point(p Modulus, x str, y str) Point {
    return Point{x: element(p, x), y: element(p, y), z: element(p, chr(1))}
}

// add_points is algorithm 4 of "Complete addition formulas for prime order
// elliptic curves" by Renes, Costello, and Batina. It has no special cases, so it
// also doubles a point and accepts zero.
fn add_points(f Field, a Point, b Point) Point {
    p := clone(f.p)
    t0 := multiply(p, a.x, b.x)
    t1 := multiply(p, a.y, b.y)
    t2 := multiply(p, a.z, b.z)
    t3 := multiply(p, add(p, a.x, a.y), add(p, b.x, b.y))
    t3 = subtract(p, t3, add(p, t0, t1))
    t4 := multiply(p, add(p, a.y, a.z), add(p, b.y, b.z))
    t4 = subtract(p, t4, add(p, t1, t2))
    y3 := multiply(p, add(p, a.x, a.z), add(p, b.x, b.z))
    y3 = subtract(p, y3, add(p, t0, t2))
    z3 := multiply(p, f.b, t2)
    x3 := subtract(p, y3, z3)
    x3 = add(p, x3, add(p, x3, x3))
    z3 = subtract(p, t1, x3)
    x3 = add(p, t1, x3)
    y3 = multiply(p, f.b, y3)
    t2 = add(p, t2, add(p, t2, t2))
    y3 = subtract(p, subtract(p, y3, t2), t0)
    y3 = add(p, y3, add(p, y3, y3))
    t0 = add(p, t0, add(p, t0, t0))
    t0 = subtract(p, t0, t2)
    t1 = multiply(p, t4, y3)
    t2 = multiply(p, t0, y3)
    y3 = add(p, multiply(p, x3, z3), t2)
    x3 = subtract(p, multiply(p, t3, x3), t1)
    z3 = add(p, multiply(p, t4, z3), multiply(p, t3, t0))
    return Point{x: x3, y: y3, z: z3}
}

fn choose_point(bit i64, a Point, b Point) Point {
    return Point{x: choose(bit, a.x, b.x), y: choose(bit, a.y, b.y), z: choose(bit, a.z, b.z)}
}

fn zero_point(f Field) Point {
    size := len(f.p.limbs)
    return Point{x: zeros(size), y: element(f.p, chr(1)), z: zeros(size)}
}

// multiply_point does the same work for each bit of the secret.
fn multiply_point(f Field, secret str, point Point) Point {
    out := zero_point(f)
    for i := 0; i < len(secret) * 8; i += 1 {
        out = add_points(f, out, out)
        bit := i32_to_i64(secret[i / 8] >>> (7 - i % 8) & 1)
        out = choose_point(bit, out, add_points(f, out, point))
    }
    return out
}

// x_modulo_n returns the affine x coordinate modulo n. The point must not be zero.
fn x_modulo_n(f Field, point Point) str {
    inverse := power(f.p, point.z, minus_two(f.p_bytes))
    x := from_montgomery(f.p, multiply(f.p, point.x, inverse))
    return number_to_bytes(reduce_once(f.n, x), len(f.n_bytes))
}

fn on_curve(f Field, point Point) bool {
    p := clone(f.p)
    three := add(p, point.z, add(p, point.z, point.z))
    right := multiply(p, point.x, subtract(p, multiply(p, point.x, point.x), three))
    right = add(p, right, f.b)
    return is_zero(subtract(p, right, multiply(p, point.y, point.y)))
}

// verify_ecdsa checks a signature of a digest. The key is an uncompressed point,
// and the signature has r and s with the size of the curve.
pub fn verify_ecdsa(curve Curve, key str, digest str, signature str) !void {
    f := curve_field(curve)?
    size := len(f.p_bytes)
    if len(key) != 2 * size + 1 || key[0] != 4 {
        return error.InvalidKey
    }
    x := key[1:size + 1]
    y := key[size + 1:]
    if compare(x, f.p_bytes) >= 0 || compare(y, f.p_bytes) >= 0 {
        return error.InvalidKey
    }
    point := new_point(f.p, x, y)
    if !on_curve(f, point) {
        return error.InvalidKey
    }
    if len(signature) != 2 * size || !below(signature[:size], f.n_bytes) || !below(signature[size:], f.n_bytes) {
        return error.InvalidSignature
    }
    inverse := power(f.n, element(f.n, signature[size:]), minus_two(f.n_bytes))
    e := element(f.n, digest_number(f, digest))
    r := element(f.n, signature[:size])
    u1 := number_to_bytes(from_montgomery(f.n, multiply(f.n, e, inverse)), size)
    u2 := number_to_bytes(from_montgomery(f.n, multiply(f.n, r, inverse)), size)

    // Everything here is public, so this loop can skip zero bits.
    both := add_points(f, f.generator, point)
    sum := zero_point(f)
    for i := 0; i < size * 8; i += 1 {
        sum = add_points(f, sum, sum)
        first := u1[i / 8] >>> (7 - i % 8) & 1
        second := u2[i / 8] >>> (7 - i % 8) & 1
        if first == 1 && second == 1 {
            sum = add_points(f, sum, both)
        } else if first == 1 {
            sum = add_points(f, sum, f.generator)
        } else if second == 1 {
            sum = add_points(f, sum, point)
        }
    }
    if is_zero(sum.z) || x_modulo_n(f, sum) != signature[:size] {
        return error.InvalidSignature
    }
}

fn compare(a str, b str) i32 {
    for i := 0; i < len(a); i += 1 {
        if a[i] != b[i] {
            return a[i] - b[i]
        }
    }
    return 0
}

// digest_number takes the highest bits of the digest, modulo n.
fn digest_number(f Field, digest str) str {
    size := len(f.n_bytes)
    if len(digest) > size {
        digest = digest[:size]
    }
    return number_to_bytes(reduce_once(f.n, number_from_bytes(digest, len(f.n.limbs))), size)
}

// ecdsa_public returns the public key of a secret with the size of the curve.
pub fn ecdsa_public(curve Curve, secret str) !str {
    f := curve_field(curve)?
    size := len(f.n_bytes)
    if len(secret) != size || !below(secret, f.n_bytes) {
        return error.InvalidKey
    }
    point := multiply_point(f, secret, f.generator)
    inverse := power(f.p, point.z, minus_two(f.p_bytes))
    x := from_montgomery(f.p, multiply(f.p, point.x, inverse))
    y := from_montgomery(f.p, multiply(f.p, point.y, inverse))
    return chr(4) + number_to_bytes(x, size) + number_to_bytes(y, size)
}

// sign_ecdsa signs a digest. The nonce comes from the secret and the digest as in
// RFC 6979 with HMAC-SHA-256, so a weak random source cannot leak the secret.
pub fn sign_ecdsa(curve Curve, secret str, digest str) !str {
    f := curve_field(curve)?
    size := len(f.n_bytes)
    if len(secret) != size || !below(secret, f.n_bytes) {
        return error.InvalidKey
    }
    e := digest_number(f, digest)
    v := repeat_byte(1, 32)
    k := repeat_byte(0, 32)
    k = hmac_sha256(k, v + chr(0) + secret + e)
    v = hmac_sha256(k, v)
    k = hmac_sha256(k, v + chr(1) + secret + e)
    v = hmac_sha256(k, v)
    for {
        nonce := ""
        for len(nonce) < size {
            v = hmac_sha256(k, v)
            nonce += v
        }
        nonce = nonce[:size]
        if below(nonce, f.n_bytes) {
            r := x_modulo_n(f, multiply_point(f, nonce, f.generator))
            inverse := power(f.n, element(f.n, nonce), minus_two(f.n_bytes))
            product := multiply(f.n, element(f.n, r), element(f.n, secret))
            s := multiply(f.n, inverse, add(f.n, product, element(f.n, e)))
            s_bytes := number_to_bytes(from_montgomery(f.n, s), size)
            if below(r, f.n_bytes) && below(s_bytes, f.n_bytes) {
                return r + s_bytes
            }
        }
        k = hmac_sha256(k, v + chr(0))
        v = hmac_sha256(k, v)
    }
    return error.InvalidKey
}
