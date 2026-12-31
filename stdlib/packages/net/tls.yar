package net

import "std/crypto"
import "std/env"
import "std/fs"
import "std/time"

// TLS 1.3 from RFC 8446 with X25519 key exchange.
//
// The numbers of the protocol: records have type 20 (change cipher spec), 21
// (alert), 22 (handshake), or 23 (data). Handshake messages have type 1 (client
// hello), 2 (server hello), 4 (session ticket), 8 (encrypted extensions), 11
// (certificate), 13 (certificate request), 15 (certificate verify), 20 (finished),
// or 24 (key update).

// Identity is what a server proves itself with.
struct Identity {
    enabled bool
    key crypto.PrivateKey
    // DER certificates.
    chain []str
}

// Session is shared by all copies of a connection. Each channel holds one value,
// and a task takes it out while it uses it.
struct Session {
    start chan[Start]
    reader chan[Reader]
    writer chan[Writer]
}

// Start is the state of a server's handshake, which runs in the first read or
// write. The reader and the writer appear when it is done.
struct Start {
    pending bool
    failed bool
    identity Identity
}

struct Keys {
    cipher crypto.Cipher
    secret str
    key str
    iv str
    sequence i64
}

// Input has the bytes from the socket that are not a complete record yet.
struct Input {
    bytes str
}

struct Reader {
    keys Keys
    input Input
    data str
    // The start of a handshake message.
    message str
    ended bool
}

struct Writer {
    keys Keys
    // Records that the socket did not take yet.
    pending str
    ended bool
}

struct Record {
    kind i32
    data str
}

// Handshake is the state of both sides until the handshake is done.
struct Handshake {
    handle i64
    input Input
    messages str
    transcript str
    secured bool
    read_keys Keys
    write_keys Keys
}

struct Hello {
    random str
    session_id str
    ciphers str
    extensions str
}

fn no_keys() Keys {
    return Keys{cipher: crypto.Cipher.AES128GCM, secret: "", key: "", iv: "", sequence: 0}
}

fn new_handshake(handle i64) Handshake {
    return Handshake{
        handle: handle,
        input: Input{bytes: ""},
        messages: "",
        transcript: "",
        secured: false,
        read_keys: no_keys(),
        write_keys: no_keys(),
    }
}

fn u16(value i32) str {
    return chr(value >>> 8 & 255) + chr(value & 255)
}

fn u24(value i32) str {
    return chr(value >>> 16 & 255) + u16(value & 0xffff)
}

fn number(data str, at i32, size i32) !i32 {
    if at < 0 || at + size > len(data) {
        return error.TLSFailure
    }
    value := 0
    for i := 0; i < size; i += 1 {
        value = value << 8 | data[at + i]
    }
    return value
}

// vector returns the bytes after a length field with size bytes at an offset.
fn vector(data str, at i32, size i32) !str {
    length := number(data, at, size)?
    start := at + size
    if length > len(data) - start {
        return error.TLSFailure
    }
    return data[start:start + length]
}

fn message(kind i32, body str) str {
    return chr(kind) + u24(len(body)) + body
}

fn extension(kind i32, body str) str {
    return u16(kind) + u16(len(body)) + body
}

// find_extension returns the body of an extension. The result is errorable, and
// NotFound means that there is none.
fn find_extension(extensions str, kind i32) !str {
    at := 0
    for at < len(extensions) {
        body := vector(extensions, at + 2, 2)?
        if number(extensions, at, 2)? == kind {
            return body
        }
        at += 4 + len(body)
    }
    return error.NotFound
}

fn has_u16(list str, want i32) bool {
    for i := 0; i + 1 < len(list); i += 2 {
        if list[i] << 8 | list[i + 1] == want {
            return true
        }
    }
    return false
}

fn cipher_number(cipher crypto.Cipher) i32 {
    match cipher {
    case crypto.Cipher.ChaCha20Poly1305 {
        return 0x1303
    }
    case crypto.Cipher.AES128GCM {
        return 0x1301
    }
    }
}

fn expand_label(secret str, label str, context str, length i32) str {
    name := "tls13 " + label
    return crypto.hkdf_expand(secret, u16(length) + chr(len(name)) + name + chr(len(context)) + context, length)
}

fn new_keys(cipher crypto.Cipher, secret str) Keys {
    return Keys{
        cipher: cipher,
        secret: secret,
        key: expand_label(secret, "key", "", crypto.key_size(cipher)),
        iv: expand_label(secret, "iv", "", 12),
        sequence: 0,
    }
}

fn next_keys(keys Keys) Keys {
    return new_keys(keys.cipher, expand_label(keys.secret, "traffic upd", "", 32))
}

fn nonce(keys Keys) str {
    out := sb_new()
    for i := 0; i < 12; i += 1 {
        byte := keys.iv[i]
        if i >= 4 {
            byte ^= i64_to_i32(keys.sequence >>> i32_to_i64((11 - i) * 8) & 255)
        }
        sb_write(out, chr(byte))
    }
    return sb_finish(out)
}

fn seal_record(keys *Keys, kind i32, data str) !str {
    header := chr(23) + u16(0x0303) + u16(len(data) + 17)
    sealed := crypto.seal(keys.cipher, keys.key, nonce(*keys), header, data + chr(kind)) or |err| {
        return error.TLSFailure
    }
    keys.sequence += 1
    return header + sealed
}

fn open_record(keys *Keys, record str) !Record {
    inner := crypto.open(keys.cipher, keys.key, nonce(*keys), record[:5], record[5:]) or |err| {
        return error.TLSFailure
    }
    keys.sequence += 1
    end := len(inner)
    for end > 0 && inner[end - 1] == 0 {
        end -= 1
    }
    if end == 0 || end - 1 > 16384 {
        return error.TLSFailure
    }
    return Record{kind: inner[end - 1], data: inner[:end - 1]}
}

// take_record removes one complete record from the front of the input. It reads
// more bytes from the socket until there is one. The result is empty when the
// peer closed the connection between two records.
fn take_record(handle i64, input *Input) !str {
    for {
        size := 5
        if len(input.bytes) >= 5 {
            length := number(input.bytes, 3, 2)?
            kind := input.bytes[0]
            if kind < 20 || kind > 23 || input.bytes[1] != 3 || length > 16640 {
                return error.TLSFailure
            }
            size = 5 + length
        }
        if len(input.bytes) >= size && size > 5 {
            record := input.bytes[:size]
            input.bytes = input.bytes[size:]
            return record
        }
        chunk := read(handle, 16645)?
        if len(chunk) == 0 {
            if len(input.bytes) == 0 {
                return ""
            }
            return error.ConnectionReset
        }
        input.bytes += chunk
    }
    return error.TLSFailure
}

fn write_all(handle i64, data str) !void {
    for len(data) > 0 {
        written := write(handle, data)?
        data = data[written:]
    }
}

// send_message sends a handshake message in one or more records.
fn send_message(h *Handshake, data str) !void {
    h.transcript += data
    out := ""
    for len(data) > 0 {
        size := len(data)
        if size > 16384 {
            size = 16384
        }
        if h.secured {
            out += seal_record(&h.write_keys, 22, data[:size])?
        } else {
            out += chr(22) + u16(0x0303) + u16(size) + data[:size]
        }
        data = data[size:]
    }
    write_all(h.handle, out)?
}

// next_message returns the next handshake message with its header. It does not add
// the message to the transcript.
fn next_message(h *Handshake) !str {
    for {
        if len(h.messages) >= 4 {
            size := 4 + number(h.messages, 1, 3)?
            if size > 131072 {
                return error.TLSFailure
            }
            if len(h.messages) >= size {
                out := h.messages[:size]
                h.messages = h.messages[size:]
                return out
            }
        }
        record := take_record(h.handle, &h.input)?
        if len(record) == 0 {
            return error.ConnectionReset
        }
        kind := record[0]
        data := record[5:]
        if kind == 20 {
            if data != chr(1) {
                return error.TLSFailure
            }
            continue
        }
        if kind == 23 && h.secured {
            opened := open_record(&h.read_keys, record)?
            kind = opened.kind
            data = opened.data
        }
        if kind != 22 || len(data) == 0 {
            return error.TLSFailure
        }
        h.messages += data
    }
    return error.TLSFailure
}

// expect returns the body of the next message, which must have this type.
fn expect(h *Handshake, kind i32) !str {
    next := next_message(h)?
    if next[0] != kind {
        return error.TLSFailure
    }
    h.transcript += next
    return next[4:]
}

fn finished(secret str, transcript str) str {
    return crypto.hmac_sha256(expand_label(secret, "finished", "", 32), crypto.sha256(transcript))
}

fn check_finished(h *Handshake) !void {
    want := finished(h.read_keys.secret, h.transcript)
    // No message can follow, because the keys change here.
    if !crypto.equal(expect(h, 20)?, want) || len(h.messages) > 0 {
        return error.TLSFailure
    }
}

fn zeros(count i32) str {
    out := sb_new()
    for i := 0; i < count; i += 1 {
        sb_write(out, chr(0))
    }
    return sb_finish(out)
}

fn derive(secret str, label str, transcript str) str {
    return expand_label(secret, label, crypto.sha256(transcript), 32)
}

fn handshake_secret(shared str) str {
    early := crypto.hkdf_extract(zeros(32), zeros(32))
    return crypto.hkdf_extract(derive(early, "derived", ""), shared)
}

fn master_secret(handshake str) str {
    return crypto.hkdf_extract(derive(handshake, "derived", ""), zeros(32))
}

// alert_for tells the peer why the handshake ends.
fn alert_for(err error) i32 {
    if err == error.UntrustedCertificate {
        return 48
    }
    return 40
}

fn send_alert(h *Handshake, code i32) !void {
    data := chr(2) + chr(code)
    if h.secured {
        write_all(h.handle, seal_record(&h.write_keys, 21, data)?)?
        return
    }
    write_all(h.handle, chr(21) + u16(0x0303) + u16(2) + data)?
}

// refuse sends the alert and waits up to one second for the server to end. A close
// with unread data resets the connection, and the server then loses the alert.
fn refuse(h *Handshake, code i32) !void {
    send_alert(h, code)?
    shutdown_write(h.handle)?
    set_read_deadline_after(h.handle, 1000)?
    for len(read(h.handle, 16645)?) > 0 {
    }
}

fn random(count i32) !str {
    return crypto.system_random().bytes(count) or |err| {
        return error.IO
    }
}

fn shared_secret(secret str, public str) !str {
    return crypto.x25519(secret, public) or |err| {
        return error.TLSFailure
    }
}

fn public_share(secret str) !str {
    return crypto.x25519_public(secret) or |err| {
        return error.TLSFailure
    }
}

fn new_session(identity Identity) !Session {
    session := Session{
        start: chan_new[Start](1),
        reader: chan_new[Reader](1),
        writer: chan_new[Writer](1),
    }
    chan_send(session.start, Start{pending: true, failed: false, identity: clone(identity)})?
    return session
}

// open_session puts the keys for the data into the session.
fn open_session(session Session, h Handshake, read_keys Keys, write_keys Keys) !void {
    chan_send(session.reader, Reader{keys: clone(read_keys), input: clone(h.input), data: "", message: "", ended: false})?
    chan_send(session.writer, Writer{keys: clone(write_keys), pending: "", ended: false})?
}

fn client_handshake(handle i64, server_name str) !Session {
    session := Session{
        start: chan_new[Start](1),
        reader: chan_new[Reader](1),
        writer: chan_new[Writer](1),
    }
    h := new_handshake(handle)
    run_client(&h, session, server_name) or |err| {
        refuse(&h, alert_for(err)) or |ignored| {
            return err
        }
        return err
    }
    none := Identity{enabled: false, key: crypto.PrivateKey.EC{curve: crypto.Curve.P256, secret: ""}, chain: []str{}}
    chan_send(session.start, Start{pending: false, failed: false, identity: none})?
    return session
}

fn run_client(h *Handshake, session Session, server_name str) !void {
    roots := trusted_roots()?
    secret := random(32)?
    session_id := random(32)?
    extensions := ""
    if len(crypto.parse_ip(server_name)) == 0 {
        name := server_name
        if name[len(name) - 1] == '.' {
            name = name[:len(name) - 1]
        }
        extensions = extension(0, u16(len(name) + 3) + chr(0) + u16(len(name)) + name)
    }
    // The signature algorithms from 0x0401 are only for certificates.
    algorithms := u16(0x0403) + u16(0x0503) + u16(0x0804) + u16(0x0805) + u16(0x0806) + u16(0x0401) + u16(0x0501) + u16(0x0601)
    extensions += extension(10, u16(2) + u16(29))
    extensions += extension(13, u16(len(algorithms)) + algorithms)
    extensions += extension(43, chr(2) + u16(0x0304))
    extensions += extension(51, u16(36) + u16(29) + u16(32) + public_share(secret)?)
    hello := u16(0x0303) + random(32)? + chr(32) + session_id + u16(4) + u16(0x1303) + u16(0x1301) + chr(1) + chr(0)
    send_message(h, message(1, hello + u16(len(extensions)) + extensions))?

    answer := expect(h, 2)?
    if len(answer) < 72 || answer[:2] != u16(0x0303) || answer[34:67] != chr(32) + session_id || answer[69] != 0 {
        return error.TLSFailure
    }
    cipher := crypto.Cipher.ChaCha20Poly1305
    chosen := number(answer, 67, 2)?
    if chosen == 0x1301 {
        cipher = crypto.Cipher.AES128GCM
    } else if chosen != 0x1303 {
        return error.TLSFailure
    }
    // A request for another hello has no usable key share, so it fails here too.
    answers := vector(answer, 70, 2)?
    share := find_extension(answers, 51)?
    if find_extension(answers, 43)? != u16(0x0304) || len(share) != 36 || share[:4] != u16(29) + u16(32) || len(h.messages) > 0 {
        return error.TLSFailure
    }
    handshake := handshake_secret(shared_secret(secret, share[4:])?)
    h.read_keys = new_keys(cipher, derive(handshake, "s hs traffic", h.transcript))
    h.write_keys = new_keys(cipher, derive(handshake, "c hs traffic", h.transcript))
    write_all(h.handle, change_cipher())?
    h.secured = true

    expect(h, 8)?
    next := next_message(h)?
    requested := next[0] == 13
    context := ""
    if requested {
        h.transcript += next
        context = vector(next, 4, 1)?
        next = next_message(h)?
    }
    if next[0] != 11 {
        return error.TLSFailure
    }
    h.transcript += next
    chain := read_chain(next[4:])?
    now := time.timestamp_unix_nanoseconds(time.system_clock().now()?) / 1000000000
    crypto.verify_server(chain, roots, server_name, now) or |err| {
        return error.UntrustedCertificate
    }
    signed := h.transcript
    proof := expect(h, 15)?
    check_proof(chain[0].key, number(proof, 0, 2)?, vector(proof, 2, 2)?, proof_content(signed)) or |err| {
        return error.TLSFailure
    }
    check_finished(h)?

    master := master_secret(handshake)
    read_keys := new_keys(cipher, derive(master, "s ap traffic", h.transcript))
    write_keys := new_keys(cipher, derive(master, "c ap traffic", h.transcript))
    if requested {
        send_message(h, message(11, chr(len(context)) + context + u24(0)))?
    }
    send_message(h, message(20, finished(h.write_keys.secret, h.transcript)))?
    open_session(session, *h, read_keys, write_keys)?
}

fn change_cipher() str {
    return chr(20) + u16(0x0303) + u16(1) + chr(1)
}

fn proof_content(transcript str) str {
    out := sb_new()
    for i := 0; i < 64; i += 1 {
        sb_write(out, " ")
    }
    sb_write(out, "TLS 1.3, server CertificateVerify" + chr(0) + crypto.sha256(transcript))
    return sb_finish(out)
}

fn read_chain(body str) ![]crypto.Certificate {
    if number(body, 0, 1)? != 0 {
        return error.TLSFailure
    }
    list := vector(body, 1, 3)?
    chain := []crypto.Certificate{}
    at := 0
    for at < len(list) {
        der := vector(list, at, 3)?
        extensions := vector(list, at + 3 + len(der), 2)?
        at += 5 + len(der) + len(extensions)
        if len(chain) == 16 {
            return error.UntrustedCertificate
        }
        chain = append(chain, crypto.certificate_from_der(der) or |err| {
            return error.UntrustedCertificate
        })
    }
    return chain
}

fn check_proof(key crypto.PublicKey, algorithm i32, signature str, content str) !void {
    match key {
    case crypto.PublicKey.EC(ec) {
        if algorithm == 0x0403 && ec.curve == crypto.Curve.P256 {
            crypto.verify_ecdsa(ec.curve, ec.point, crypto.sha256(content), crypto.ecdsa_from_der(ec.curve, signature)?)?
            return
        }
        if algorithm == 0x0503 && ec.curve == crypto.Curve.P384 {
            crypto.verify_ecdsa(ec.curve, ec.point, crypto.sha384(content), crypto.ecdsa_from_der(ec.curve, signature)?)?
            return
        }
    }
    case crypto.PublicKey.RSA(rsa) {
        hash := crypto.Hash.SHA256
        if algorithm == 0x0805 {
            hash = crypto.Hash.SHA384
        } else if algorithm == 0x0806 {
            hash = crypto.Hash.SHA512
        } else if algorithm != 0x0804 {
            return error.TLSFailure
        }
        rsa.key.verify_pss(hash, crypto.digest(hash, content), signature)?
        return
    }
    case crypto.PublicKey.Unsupported {
        return error.TLSFailure
    }
    }
    return error.TLSFailure
}

// trusted_roots reads the certificates in SSL_CERT_FILE, or otherwise the ones of
// the system.
fn trusted_roots() ![]crypto.Certificate {
    // The file of macOS, /etc/ssl/cert.pem, lacks newer roots, so the ones from
    // Homebrew are first.
    paths := []str{
        "/opt/homebrew/etc/ca-certificates/cert.pem",
        "/usr/local/etc/ca-certificates/cert.pem",
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/ca-bundle.pem",
        "/etc/ssl/cert.pem",
    }
    chosen := env.system_read().lookup("SSL_CERT_FILE") or |err| {
        for i := 0; i < len(paths); i += 1 {
            if can_read(paths[i]) {
                return read_roots(paths[i])
            }
        }
        return error.UntrustedCertificate
    }
    return read_roots(chosen)
}

fn can_read(path str) bool {
    file := fs.system_read().open_read(path) or |err| {
        return false
    }
    file.close() or |err| {
        return false
    }
    return true
}

fn read_roots(path str) ![]crypto.Certificate {
    text := fs.system_read().read_file(path) or |err| {
        return error.IO
    }
    return crypto.certificates_from_pem(text) or |err| {
        return error.IO
    }
}

fn read_identity(certificate str, key str) !Identity {
    certificates := crypto.certificates_from_pem(certificate) or |err| {
        return error.InvalidCertificate
    }
    secret := crypto.private_key_from_pem(key) or |err| {
        return error.InvalidCertificate
    }
    if len(certificates) == 0 {
        return error.InvalidCertificate
    }
    fits := crypto.fits(secret, certificates[0].key) or |err| {
        return error.InvalidCertificate
    }
    if !fits {
        return error.InvalidCertificate
    }
    chain := []str{}
    for i := 0; i < len(certificates); i += 1 {
        chain = append(chain, certificates[i].der)
    }
    return Identity{enabled: true, key: secret, chain: chain}
}

// ready runs a server's handshake if it did not run yet.
fn ready(handle i64, session Session) !void {
    start := chan_recv(session.start)?
    if !start.pending {
        failed := start.failed
        chan_send(session.start, start)?
        if failed {
            return error.TLSFailure
        }
        return
    }
    start.pending = false
    start.failed = true
    h := new_handshake(handle)
    run_server(&h, session, start.identity) or |err| {
        chan_send(session.start, start)?
        send_alert(&h, alert_for(err)) or |ignored| {
            return err
        }
        return err
    }
    start.failed = false
    chan_send(session.start, start)?
}

fn read_hello(body str) !Hello {
    session_id := vector(body, 34, 1)?
    ciphers := vector(body, 35 + len(session_id), 2)?
    at := 37 + len(session_id) + len(ciphers)
    compression := vector(body, at, 1)?
    at += 1 + len(compression)
    extensions := vector(body, at, 2)?
    if at + 2 + len(extensions) != len(body) || len(session_id) > 32 {
        return error.TLSFailure
    }
    versions := find_extension(extensions, 43)?
    if !has_u16(vector(versions, 0, 1)?, 0x0304) {
        return error.TLSFailure
    }
    return Hello{random: body[2:34], session_id: session_id, ciphers: ciphers, extensions: extensions}
}

// x25519_share returns the client's key, or an empty string when the client did
// not send one of this kind.
fn x25519_share(hello Hello) !str {
    shares := vector(find_extension(hello.extensions, 51)?, 0, 2)?
    at := 0
    for at < len(shares) {
        key := vector(shares, at + 2, 2)?
        if number(shares, at, 2)? == 29 {
            if len(key) != 32 {
                return error.TLSFailure
            }
            return key
        }
        at += 4 + len(key)
    }
    return ""
}

fn run_server(h *Handshake, session Session, identity Identity) !void {
    hello := read_hello(expect(h, 1)?)?
    cipher := crypto.Cipher.ChaCha20Poly1305
    if !has_u16(hello.ciphers, 0x1303) {
        if !has_u16(hello.ciphers, 0x1301) {
            return error.TLSFailure
        }
        cipher = crypto.Cipher.AES128GCM
    }
    answer := chr(len(hello.session_id)) + hello.session_id + u16(cipher_number(cipher)) + chr(0)
    share := x25519_share(hello)?
    if len(share) == 0 {
        // The client must send its hello again with a key of the right kind.
        groups := vector(find_extension(hello.extensions, 10)?, 0, 2)?
        if !has_u16(groups, 29) {
            return error.TLSFailure
        }
        h.transcript = message(254, crypto.sha256(h.transcript))
        extensions := extension(43, u16(0x0304)) + extension(51, u16(29))
        send_message(h, message(2, u16(0x0303) + crypto.sha256("HelloRetryRequest") + answer + u16(len(extensions)) + extensions))?
        hello = read_hello(expect(h, 1)?)?
        share = x25519_share(hello)?
        if len(share) == 0 || !has_u16(hello.ciphers, cipher_number(cipher)) {
            return error.TLSFailure
        }
    }
    if len(h.messages) > 0 {
        return error.TLSFailure
    }
    schemes := vector(find_extension(hello.extensions, 13)?, 0, 2)?
    secret := random(32)?
    extensions := extension(43, u16(0x0304)) + extension(51, u16(29) + u16(32) + public_share(secret)?)
    send_message(h, message(2, u16(0x0303) + random(32)? + answer + u16(len(extensions)) + extensions))?
    write_all(h.handle, change_cipher())?
    handshake := handshake_secret(shared_secret(secret, share)?)
    h.read_keys = new_keys(cipher, derive(handshake, "c hs traffic", h.transcript))
    h.write_keys = new_keys(cipher, derive(handshake, "s hs traffic", h.transcript))
    h.secured = true

    list := ""
    for i := 0; i < len(identity.chain); i += 1 {
        list += u24(len(identity.chain[i])) + identity.chain[i] + u16(0)
    }
    send_message(h, message(8, u16(0)))?
    send_message(h, message(11, chr(0) + u24(len(list)) + list))?
    send_message(h, message(15, prove(identity.key, schemes, proof_content(h.transcript))?))?
    send_message(h, message(20, finished(h.write_keys.secret, h.transcript)))?
    master := master_secret(handshake)
    read_keys := new_keys(cipher, derive(master, "c ap traffic", h.transcript))
    write_keys := new_keys(cipher, derive(master, "s ap traffic", h.transcript))
    check_finished(h)?
    open_session(session, *h, read_keys, write_keys)?
}

// prove returns a signature algorithm that the client accepts and the signature.
fn prove(key crypto.PrivateKey, schemes str, content str) !str {
    scheme := 0x0804
    digest := crypto.sha256(content)
    match key {
    case crypto.PrivateKey.EC(ec) {
        scheme = 0x0403
        if ec.curve == crypto.Curve.P384 {
            scheme = 0x0503
            digest = crypto.sha384(content)
        }
    }
    case crypto.PrivateKey.RSA {
    }
    }
    if !has_u16(schemes, scheme) {
        return error.TLSFailure
    }
    signature := sign(key, digest) or |err| {
        return error.TLSFailure
    }
    return u16(scheme) + u16(len(signature)) + signature
}

fn sign(key crypto.PrivateKey, digest str) !str {
    match key {
    case crypto.PrivateKey.EC(ec) {
        return crypto.ecdsa_to_der(crypto.sign_ecdsa(ec.curve, ec.secret, digest)?)
    }
    case crypto.PrivateKey.RSA(rsa) {
        return rsa.key.sign_pss(digest, random(32)?)
    }
    }
}

fn read_secure(handle i64, session Session, max_bytes i32) !str {
    if max_bytes < 1 {
        return error.InvalidArgument
    }
    ready(handle, session)?
    reader := chan_recv(session.reader)?
    fill(handle, session, &reader) or |err| {
        chan_send(session.reader, reader)?
        return err
    }
    size := len(reader.data)
    if size > max_bytes {
        size = max_bytes
    }
    out := reader.data[:size]
    reader.data = reader.data[size:]
    chan_send(session.reader, reader)?
    return out
}

// fill reads records until there is data or the peer ends the data.
fn fill(handle i64, session Session, reader *Reader) !void {
    for len(reader.data) == 0 && !reader.ended {
        record := take_record(handle, &reader.input)?
        // Without the end marker, an attacker may have cut the data short.
        if len(record) == 0 {
            return error.ConnectionReset
        }
        if record[0] != 23 {
            return error.TLSFailure
        }
        opened := open_record(&reader.keys, record)?
        if opened.kind == 23 {
            reader.data = opened.data
        } else if opened.kind == 21 {
            if len(opened.data) != 2 || opened.data[1] != 0 {
                return error.TLSFailure
            }
            reader.ended = true
        } else if opened.kind == 22 {
            reader.message += opened.data
            read_later_messages(handle, session, reader)?
        } else {
            return error.TLSFailure
        }
    }
}

fn read_later_messages(handle i64, session Session, reader *Reader) !void {
    for len(reader.message) >= 4 {
        size := 4 + number(reader.message, 1, 3)?
        if size > 65536 {
            return error.TLSFailure
        }
        if len(reader.message) < size {
            return
        }
        kind := reader.message[0]
        body := reader.message[4:size]
        reader.message = reader.message[size:]
        if kind == 24 {
            if len(reader.message) > 0 || body != chr(0) && body != chr(1) {
                return error.TLSFailure
            }
            reader.keys = next_keys(reader.keys)
            if body == chr(1) {
                update_writer(handle, session)?
            }
        } else if kind != 4 {
            return error.TLSFailure
        }
    }
}

// update_writer changes the keys for writing, because the peer asked for it.
fn update_writer(handle i64, session Session) !void {
    writer := chan_recv(session.writer)?
    if writer.ended {
        chan_send(session.writer, writer)?
        return
    }
    send_update(handle, &writer) or |err| {
        chan_send(session.writer, writer)?
        return err
    }
    chan_send(session.writer, writer)?
}

fn send_update(handle i64, writer *Writer) !void {
    writer.pending += seal_record(&writer.keys, 22, message(24, chr(0)))?
    writer.keys = next_keys(writer.keys)
    flush(handle, writer)?
}

// flush keeps what the socket did not take, so a later call can go on.
fn flush(handle i64, writer *Writer) !void {
    for len(writer.pending) > 0 {
        written := write(handle, writer.pending)?
        writer.pending = writer.pending[written:]
    }
}

fn write_secure(handle i64, session Session, data str) !i32 {
    if len(data) == 0 {
        return 0
    }
    ready(handle, session)?
    writer := chan_recv(session.writer)?
    size := len(data)
    if size > 65536 {
        size = 65536
    }
    send_data(handle, &writer, data[:size]) or |err| {
        chan_send(session.writer, writer)?
        return err
    }
    chan_send(session.writer, writer)?
    return size
}

fn send_data(handle i64, writer *Writer, data str) !void {
    if writer.ended {
        return error.InvalidArgument
    }
    flush(handle, writer)?
    out := sb_new()
    for start := 0; start < len(data); start += 16384 {
        end := start + 16384
        if end > len(data) {
            end = len(data)
        }
        sealed := seal_record(&writer.keys, 23, data[start:end]) or |err| {
            sb_discard(out)
            return err
        }
        sb_write(out, sealed)
        // A key is good for about 2^24 records.
        if writer.keys.sequence >= 16000000 {
            update := seal_record(&writer.keys, 22, message(24, chr(0))) or |err| {
                sb_discard(out)
                return err
            }
            sb_write(out, update)
            writer.keys = next_keys(writer.keys)
        }
    }
    writer.pending = sb_finish(out)
    flush(handle, writer)?
}

// end_secure sends the end marker.
fn end_secure(handle i64, session Session) !void {
    ready(handle, session)?
    writer := chan_recv(session.writer)?
    send_end(handle, &writer) or |err| {
        chan_send(session.writer, writer)?
        return err
    }
    chan_send(session.writer, writer)?
}

fn send_end(handle i64, writer *Writer) !void {
    if !writer.ended {
        writer.pending += seal_record(&writer.keys, 21, chr(1) + chr(0))?
        writer.ended = true
    }
    flush(handle, writer)?
}

// say_goodbye sends the end marker if that is possible in a short time. Another
// task can still have the writer because the peer does not read.
fn say_goodbye(handle i64, session Session) void {
    race !bool {
        spawn try_end(handle, session)
        spawn give_up()
    } or |err| {
        return
    }
}

fn try_end(handle i64, session Session) !bool {
    start := chan_recv(session.start)?
    open := !start.pending && !start.failed
    chan_send(session.start, start)?
    if open {
        end_secure(handle, session)?
    }
    return true
}

fn give_up() !bool {
    time.system_clock().sleep(time.milliseconds(200)?)?
    return false
}
