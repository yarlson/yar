package crypto

pub enum Cipher {
    ChaCha20Poly1305
    AES128GCM
}

pub fn key_size(cipher Cipher) i32 {
    match cipher {
    case Cipher.ChaCha20Poly1305 {
        return 32
    }
    case Cipher.AES128GCM {
        return 16
    }
    }
}

// seal encrypts data and protects it and extra. The nonce has 12 bytes. Use a
// nonce only once with a key.
pub fn seal(cipher Cipher, key str, nonce str, extra str, data str) !str {
    if len(key) != key_size(cipher) || len(nonce) != 12 {
        return error.InvalidKey
    }
    match cipher {
    case Cipher.ChaCha20Poly1305 {
        sealed := chacha_xor(key, nonce, data)
        return sealed + chacha_tag(key, nonce, extra, sealed)
    }
    case Cipher.AES128GCM {
        keys := aes_keys(key)
        sealed := gcm_xor(keys, nonce, data)
        return sealed + gcm_tag(keys, nonce, extra, sealed)
    }
    }
}

// open returns the data of seal, or InvalidSignature when something changed.
pub fn open(cipher Cipher, key str, nonce str, extra str, sealed str) !str {
    if len(key) != key_size(cipher) || len(nonce) != 12 {
        return error.InvalidKey
    }
    if len(sealed) < 16 {
        return error.InvalidSignature
    }
    size := len(sealed) - 16
    tag := sealed[size:]
    sealed = sealed[:size]
    match cipher {
    case Cipher.ChaCha20Poly1305 {
        if !equal(chacha_tag(key, nonce, extra, sealed), tag) {
            return error.InvalidSignature
        }
        return chacha_xor(key, nonce, sealed)
    }
    case Cipher.AES128GCM {
        keys := aes_keys(key)
        if !equal(gcm_tag(keys, nonce, extra, sealed), tag) {
            return error.InvalidSignature
        }
        return gcm_xor(keys, nonce, sealed)
    }
    }
}
