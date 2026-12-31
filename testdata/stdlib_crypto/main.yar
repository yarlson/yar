package main

import "std/crypto"

fn hex(data str) str {
    digits := "0123456789abcdef"
    out := sb_new()
    for i := 0; i < len(data); i += 1 {
        high := data[i] >>> 4
        low := data[i] & 15
        sb_write(out, digits[high:high + 1] + digits[low:low + 1])
    }
    return sb_finish(out)
}

fn value(digit i32) i32 {
    if digit >= 'a' {
        return digit - 'a' + 10
    }
    return digit - '0'
}

fn unhex(text str) str {
    out := sb_new()
    for i := 0; i < len(text); i += 2 {
        sb_write(out, chr(value(text[i]) << 4 | value(text[i + 1])))
    }
    return sb_finish(out)
}

fn fill(byte i32, count i32) str {
    out := sb_new()
    for i := 0; i < count; i += 1 {
        sb_write(out, chr(byte))
    }
    return sb_finish(out)
}

fn main() !i32 {
    print("${hex(crypto.sha256("abc"))}\n")
    return 0
}

test "SHA-2 from FIPS 180-4" {
    long := "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
    assert hex(crypto.sha256("")) == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    assert hex(crypto.sha256("abc")) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    assert hex(crypto.sha256(long)) == "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    assert hex(crypto.sha384("abc")) == "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    assert hex(crypto.sha512("abc")) == "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
}

test "HMAC from RFC 4231 and HKDF from RFC 5869" {
    assert hex(crypto.hmac_sha256("Jefe", "what do ya want for nothing?")) == "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    assert hex(crypto.hmac_sha256(fill(0xaa, 131), "Test Using Larger Than Block-Size Key - Hash Key First")) == "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    secret := crypto.hkdf_extract(unhex("000102030405060708090a0b0c"), fill(0x0b, 22))
    assert hex(crypto.hkdf_expand(secret, unhex("f0f1f2f3f4f5f6f7f8f9"), 42)) == "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
}

test "ChaCha20-Poly1305 from RFC 8439" {
    key := unhex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")
    nonce := unhex("070000004041424344454647")
    extra := unhex("50515253c0c1c2c3c4c5c6c7")
    text := "Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it."
    sealed := crypto.seal(crypto.Cipher.ChaCha20Poly1305, key, nonce, extra, text)?
    assert hex(sealed[:16]) == "d31a8d34648e60db7b86afbc53ef7ec2"
    assert hex(sealed[len(text):]) == "1ae10b594f09e26a7e902ecbd0600691"
    assert crypto.open(crypto.Cipher.ChaCha20Poly1305, key, nonce, extra, sealed)? == text
}

test "AES-128-GCM from the GCM specification" {
    key := unhex("feffe9928665731c6d6a8f9467308308")
    nonce := unhex("cafebabefacedbaddecaf888")
    extra := unhex("feedfacedeadbeeffeedfacedeadbeefabaddad2")
    text := unhex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39")
    sealed := crypto.seal(crypto.Cipher.AES128GCM, key, nonce, extra, text)?
    assert hex(sealed[len(text):]) == "5bc94fbc3221a5db94fae95ae7121a47"
    assert crypto.open(crypto.Cipher.AES128GCM, key, nonce, extra, sealed)? == text
}

fn open_error(cipher crypto.Cipher, key str, nonce str, extra str, sealed str) str {
    return crypto.open(cipher, key, nonce, extra, sealed) or |err| {
        return to_str(err)
    }
}

test "a change anywhere in a sealed message is found" {
    ciphers := []crypto.Cipher{crypto.Cipher.ChaCha20Poly1305, crypto.Cipher.AES128GCM}
    for i := 0; i < 2; i += 1 {
        key := fill(7, crypto.key_size(ciphers[i]))
        nonce := fill(1, 12)
        sealed := crypto.seal(ciphers[i], key, nonce, "extra", "message")?
        for at := 0; at < len(sealed); at += 1 {
            changed := sealed[:at] + chr(sealed[at] ^ 1) + sealed[at + 1:]
            assert open_error(ciphers[i], key, nonce, "extra", changed) == "error.InvalidSignature"
        }
        assert open_error(ciphers[i], key, nonce, "Extra", sealed) == "error.InvalidSignature"
        assert open_error(ciphers[i], key, nonce, "extra", sealed[:10]) == "error.InvalidSignature"
        assert open_error(ciphers[i], key + "x", nonce, "extra", sealed) == "error.InvalidKey"
    }
}

test "X25519 from RFC 7748" {
    alice := fill(5, 32)
    bob := fill(6, 32)
    assert crypto.x25519(alice, crypto.x25519_public(bob)?)? == crypto.x25519(bob, crypto.x25519_public(alice)?)?
    scalar := unhex("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4")
    point := unhex("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c")
    assert hex(crypto.x25519(scalar, point)?) == "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552"
    zero := crypto.x25519(scalar, fill(0, 32)) or |err| {
        assert err == crypto.InvalidKey
        return
    }
    assert zero == "an error"
}

fn verify(curve crypto.Curve, key str, digest str, signature str) str {
    crypto.verify_ecdsa(curve, key, digest, signature) or |err| {
        return to_str(err)
    }
    return "ok"
}

test "ECDSA from RFC 6979" {
    secret := unhex("c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721")
    digest := crypto.sha256("sample")
    signature := crypto.sign_ecdsa(crypto.Curve.P256, secret, digest)?
    assert hex(signature) == "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"
    key := crypto.ecdsa_public(crypto.Curve.P256, secret)?
    assert verify(crypto.Curve.P256, key, digest, signature) == "ok"
    assert verify(crypto.Curve.P256, key, crypto.sha256("Sample"), signature) == "error.InvalidSignature"
    assert verify(crypto.Curve.P256, key, digest, fill(0, 64)) == "error.InvalidSignature"
    assert verify(crypto.Curve.P256, key[:64] + chr(key[64] ^ 1), digest, signature) == "error.InvalidKey"
    wide := fill(9, 48)
    signed := crypto.sign_ecdsa(crypto.Curve.P384, wide, crypto.sha384("sample"))?
    assert verify(crypto.Curve.P384, crypto.ecdsa_public(crypto.Curve.P384, wide)?, crypto.sha384("sample"), signed) == "ok"
}

fn now() i64 {
    // 2027-01-15.
    return 1800000000
}

fn root() str {
    return "-----BEGIN CERTIFICATE-----\nMIIC2TCCAcGgAwIBAgIUQ1WmCNYcUAyOuUhs0WJvppatJWkwDQYJKoZIhvcNAQEL\nBQAwGzEZMBcGA1UEAwwQWWFyIGZpeHR1cmUgcm9vdDAgFw0yMDAxMDEwMDAwMDBa\nGA8yMTIwMDEwMTAwMDAwMFowGzEZMBcGA1UEAwwQWWFyIGZpeHR1cmUgcm9vdDCC\nASIwDQYJKoZIhvcNAQEBBQADggEPADCCAQoCggEBAMTUscCYPWzzmg+zu6dw0p74\nvgD2DyTTQFJ8mRwE1dD9eS1uXYFePoTlRK5wkKS0B7aeKaUJvqq4r0FRwo5AGL2t\nbssAWjjh1MNKEqUHQ5fOt3k+nEVgDbSFQZJRz3DxxK14wdI3kQ1ds9LMPjPXhZfe\nK/IRXTjZNx6UlzLoE4YCLqDCEaRKXk3EJqCzgxI1t1TINl+pzMlaCkwaLrnQenjT\nk2skWpv1jcgxw7I1nHA7SQLdBLhv3rQ1hal2xGwUriHwJ7609SSD4Y8xeRWyDJxG\n9jAs2Mh+v4bSO2M4VcuXlpjoWBzDElRUyxQYt8MPc4o639Msz96z0R4B+HUt5/8C\nAwEAAaMTMBEwDwYDVR0TAQH/BAUwAwEB/zANBgkqhkiG9w0BAQsFAAOCAQEAd5rH\nXD9rZgU6OEdFqkfSVey/PQHkgbopZhvvob0NtKhUP3Et6fHFt4HTK+0ZsJe1Lj/P\nhFOC50rPjXt5xCqXhsmFsOp+yHM6NQfCwxtup0kTAjXqEMyUXTVABfV2NNGYjnpa\nB9fPhiSyP4cryAmbXvhUC/jW5Pm4ygq91SF37bwmAPsgfVnWTNoI3gUxsMOfDIbe\nqa0BiORjxiqyM1xcMk4+B1rjO8r8esBIwS2OL8U6Jw5EIUKVK+2AA+4cXIukV7+3\nUDPkcTQEvCIurRfckjWmFMMKrdJoOnoWoBJ9dwQ0i66USNMhdL9KrJmu5cQxJf7y\nC37xxDK7b6FoWsXuCA==\n-----END CERTIFICATE-----\n"
}

fn authority() str {
    return "-----BEGIN CERTIFICATE-----\nMIICQzCCASugAwIBAgIUORD4Mch/tiOUv6ysXAkEO1cgLNUwDQYJKoZIhvcNAQEM\nBQAwGzEZMBcGA1UEAwwQWWFyIGZpeHR1cmUgcm9vdDAgFw0yMDAxMDEwMDAwMDBa\nGA8yMTIwMDEwMTAwMDAwMFowIDEeMBwGA1UEAwwVWWFyIGZpeHR1cmUgYXV0aG9y\naXR5MHYwEAYHKoZIzj0CAQYFK4EEACIDYgAEXuYeGOiVURDA+spFu6pnit+x7yth\nFAnJS/M38UcuwFoI0dxCNxUBoOdNXHqBatgA5lznoGaF5HBIkLlWxprFwisiDoZi\nN4flYUC6SVjLmmEf/PO8b77PKQGM3XNWYqfRoyYwJDASBgNVHRMBAf8ECDAGAQH/\nAgEAMA4GA1UdDwEB/wQEAwICBDANBgkqhkiG9w0BAQwFAAOCAQEAxJFcCqoKRCoo\nSJ1veDSTO/tNtMd7zOCcfZyhuZny4dL6B3N5oUDtfuvDrBh6Kg6Mb//8cpDrCD5u\nHcxN6P3u2E5uvENrFIzuk1jvHo4wXi6eaJn3giYVRLVHHq6OEn2qw2ZM1OAeQkVA\nEevZNOGDYOtOGQjSkhwjJcZ3DJzibHuEEnUotu42nDIq0C0DiRLGYZJ/Htizmb64\npJCPLzyzUml2jXn6C4nORQGzTzLzfMStfRVpnnmWiq0MnWAjTyhhWf+alksQbhS8\n1sxKadHtIHEKOqv2z21akMuHWLMATG8Oth9PeRbcrwBQr65AQq2TLQSBcr9rH+/e\n2ziRfIfHbw==\n-----END CERTIFICATE-----\n"
}

fn leaf() str {
    return "-----BEGIN CERTIFICATE-----\nMIIB0TCCAVagAwIBAgIULrAqVotfly/MbnBc39tBBdFC85QwCgYIKoZIzj0EAwIw\nIDEeMBwGA1UEAwwVWWFyIGZpeHR1cmUgYXV0aG9yaXR5MCAXDTIwMDEwMTAwMDAw\nMFoYDzIxMjAwMTAxMDAwMDAwWjAPMQ0wCwYDVQQDDARsZWFmMFkwEwYHKoZIzj0C\nAQYIKoZIzj0DAQcDQgAEbIVafiyHr1WIOE4CTmd8crc1cU0xdCXlB0TQluz6oGsF\nlsU7UoGqXqIbgwV3osu/q/4w38z1acCCfoymcw3UlqN9MHswDAYDVR0TAQH/BAIw\nADBGBgNVHREEPzA9gg93d3cuZXhhbXBsZS5jb22CEioudGVzdC5leGFtcGxlLmNv\nbYcEfwAAAYcQAAAAAAAAAAAAAAAAAAAAATAOBgNVHQ8BAf8EBAMCB4AwEwYDVR0l\nBAwwCgYIKwYBBQUHAwEwCgYIKoZIzj0EAwIDaQAwZgIxALpbouoz5/CrhatLNlma\nXuhaxJSfjMzIzGRtya3ou0CqwuUpWlM1InuldlvOv10bUQIxAM7hlHE5tvvQX1Yo\nOwY167hvYNfKqKN8vU79QR+cdWyRjkY5x59WZZrTYMONEkkhGg==\n-----END CERTIFICATE-----\n"
}

fn check(chain str, name str, time i64) !str {
    roots := crypto.certificates_from_pem(root())?
    crypto.verify_server(crypto.certificates_from_pem(chain)?, roots, name, time) or |err| {
        return to_str(err)
    }
    return "ok"
}

test "a chain leads from the server to a root" {
    chain := leaf() + authority()
    names := []str{"www.example.com", "WWW.example.com.", "a.test.example.com", "127.0.0.1", "::1", "0:0:0:0:0:0:0:1"}
    for i := 0; i < len(names); i += 1 {
        assert check(chain, names[i], now())? == "ok"
    }
    wrong := []str{"example.com", "test.example.com", "a.b.test.example.com", "127.0.0.2", "::2", "", "www.example.com.evil.com"}
    for i := 0; i < len(wrong); i += 1 {
        assert check(chain, wrong[i], now())? == "error.UntrustedCertificate"
    }
}

test "a broken chain is refused" {
    refused := "error.UntrustedCertificate"
    assert check(leaf(), "www.example.com", now())? == refused
    assert check("", "www.example.com", now())? == refused
    assert check(leaf() + authority(), "www.example.com", 1500000000)? == refused
    assert check(leaf() + authority(), "www.example.com", 9000000000)? == refused
    assert check(leaf() + leaf() + authority(), "www.example.com", now())? == "ok"
    forged := "-----BEGIN CERTIFICATE-----\nMIIBfzCCAQWgAwIBAgIUMAv3aTm+Ph8PNfu7c3xutk++qfgwCgYIKoZIzj0EAwIw\nIDEeMBwGA1UEAwwVWWFyIGZpeHR1cmUgYXV0aG9yaXR5MCAXDTIwMDEwMTAwMDAw\nMFoYDzIxMjAwMTAxMDAwMDAwWjAPMQ0wCwYDVQQDDARsZWFmMFkwEwYHKoZIzj0C\nAQYIKoZIzj0DAQcDQgAEsFYzbnWVRtqdas9PXkqkULgmRKGg3+aZ7Yze4rg6wQbG\n+k7XeJXgw/IN/wW7LhZWvGdIJah5N902M0glrXWmPKMsMCowDAYDVR0TAQH/BAIw\nADAaBgNVHREEEzARgg93d3cuZXhhbXBsZS5jb20wCgYIKoZIzj0EAwIDaAAwZQIx\nAJdQcJUXyJefss9vR+k748lyt2BMcveVFWH7i+mBvTX/ajS4eT1pXenMjk+aMTnk\nLwIwQqVoq0xH68dRM3dydyG1k4f2/jvpSs46oogt6OSY1L1d9wgag2mY2CaIuXVd\nG8xI\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nMIIBlDCCARqgAwIBAgIUBqHqNcAmqD8fGIwMRg08hTO2vbMwCgYIKoZIzj0EAwIw\nIDEeMBwGA1UEAwwVWWFyIGZpeHR1cmUgYXV0aG9yaXR5MCAXDTIwMDEwMTAwMDAw\nMFoYDzIxMjAwMTAxMDAwMDAwWjAgMR4wHAYDVQQDDBVZYXIgZml4dHVyZSBhdXRo\nb3JpdHkwdjAQBgcqhkjOPQIBBgUrgQQAIgNiAAQTITcf7b+aRQRSb56JzwS1DcPe\nwHXWkHZQvJjqkjO+2vv3LcaKUljztg+ciNyY0LvupntSoCzBeSeZXksbpXIpzLvm\nMOPG6ac2M5XKQoPHa0NJJ1XomSJL9DAbMDeFAh+jEzARMA8GA1UdEwEB/wQFMAMB\nAf8wCgYIKoZIzj0EAwIDaAAwZQIwPFicQcBMB/5SQJ7yhIDIJyYEr9GMam+mHG7c\nwb5rz8xuzJJWL7BPjCkbSDrd9YZuAjEApBNJsUtbPJ0JY9qfwQFdg0MZnrKdQN8R\nTmGYU2cecexLl3Pv7pTDLFlJUGBSFv9c\n-----END CERTIFICATE-----\n"
    assert check(forged, "www.example.com", now())? == refused
}

test "RSA signs and checks" {
    secret := crypto.private_key_from_pem("-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDE1LHAmD1s85oP\ns7uncNKe+L4A9g8k00BSfJkcBNXQ/Xktbl2BXj6E5USucJCktAe2nimlCb6quK9B\nUcKOQBi9rW7LAFo44dTDShKlB0OXzrd5PpxFYA20hUGSUc9w8cSteMHSN5ENXbPS\nzD4z14WX3ivyEV042TcelJcy6BOGAi6gwhGkSl5NxCags4MSNbdUyDZfqczJWgpM\nGi650Hp405NrJFqb9Y3IMcOyNZxwO0kC3QS4b960NYWpdsRsFK4h8Ce+tPUkg+GP\nMXkVsgycRvYwLNjIfr+G0jtjOFXLl5aY6FgcwxJUVMsUGLfDD3OKOt/TLM/es9Ee\nAfh1Lef/AgMBAAECggEAVosMctmdXHvJd/D3Z/pP6U0GQebupqrp47rcGTk5CBCD\nCMo3e8vD4mvqJGbi+kAcChwFxIaB2o+koyw/RouBNVj9120avlrxUUKO6xfEDQn7\nmuhADrLao85Zk+u7sXXkG7/2PKdo9D8Ic32RNfsjxrANk3w2CGpddWkxB9WJzAgA\nUy1cpX3P1ovGkMYbEVNdY3odHxtCIXj7SiiK/mg7bJo6jaXD/XO8BpNJ1kPIky7I\nCx8M3w9MGBWCs5KOGcRS0rRf+Z0k/6YUcbkI7eUwxVadJDF7YnTmusLHgRxpR9oL\nNq7AQxRrdz+AxaK4X/eTw1871h9zV0K6jOTaI1U3jQKBgQD2i5TezHClf+LXQqXM\nY7ZjFtrDf7qUrFmMsEZEKdc7Sm+ghkX8IaqJDnNuVEci66DV/Jff6RVl0VqmGbWs\ne5UQuqHXwrC7lfLtYnzIob4iLAWgSq7obu8Tw55G6EHmUkFIGdh44XNWnbGEJ9dI\nymSH7DyyNdpJVDc9PrnH7Z8r4wKBgQDMYQyzvVKpqr4R+k9ncwcbgCHDDUaLHY5h\nf4ZG1UtXhm9dDkZNkb6+N/GisZeUpVn2RlP/glJ/UuDRk8SCBrI0YTtbSiEDRbvO\nM4ZJRgZ8jPumFgwEa2ptV2GCpjPMhzl8apER0uCNfOi94BoqZvNxmU1WklEdATjc\nNb9XyouGNQKBgQC+AOZzKiVqNnvQn4l9Uh8+kF96KRbW+1hsJ3GPmJtKE1yh3rlS\nzXNK+vsUvRixndwu7eLx6gTWmhh9R/UN/5Pq95pA2McxWieEsNEwIg6Q8VJIrSXM\n9amEls6FIPugkCXFdj2xMzabOx6Slc3BSFFfuz0vrncS6jdEGPI+VS/FNwKBgElH\netBvT1Y6PBAiGZpT6fZ4SKKw/dwfas+Wc8St8WeecguBdL+XRDbbxC27U0geyVS9\n/pwcVAwG4UkDnG+qivaw7iFbQN71f9L9MmbPTsAVpJz2RrTG9s/hhrrbcLMiwP/V\nDdLAM3dHlAOQeJE/fIX8m3gw2hh2ObbrJoIJw2EJAoGAS/YGAHYNztfNw3Qi9Ijg\nJ3uiunsCPzKMhQUmPHuxtvpQkKXzA8elYNuv+dqSv989q68hbvP49w4/X+ynWA2L\npULH5wHAYAE0UKAh2lzX4qvOBtd9VQyNmRPpDloVBMA/W5lAVIZtPS6MZmhAgxzz\ny9PDPbrejLLSvbNGmsY6vJ0=\n-----END PRIVATE KEY-----\n")?
    certificates := crypto.certificates_from_pem(root() + leaf())?
    assert crypto.fits(secret, certificates[0].key)?
    assert !crypto.fits(secret, certificates[1].key)?
}

test "random bytes differ" needs { crypto.Random } {
    first := crypto.Random.bytes(32)?
    assert len(first) == 32
    assert first != crypto.Random.bytes(32)?
}
