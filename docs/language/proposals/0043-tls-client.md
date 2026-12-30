# Proposal: TLS Client

Status: accepted

Implementation: implemented

## 1. Summary

`net.Conn.start_tls` encrypts a client connection, and `std/http` uses it for
`https` URLs.

## 2. Motivation

Most services outside a private network accept only `https`.

## 3. User-Facing Examples

```yar
response := http.get("https://example.com/")?

conn := net.connect_stream("example.com", 443)?
secure := conn.start_tls("example.com")?
secure.write("...")?
```

## 4. Semantics

- `start_tls` verifies the certificate chain, the dates, and the server name. No
  option turns this off.
- A bad certificate is `net.UntrustedCertificate`. Another TLS problem is
  `net.TLSFailure`.
- A stream that ends without the end marker of TLS is `net.ConnectionReset`,
  because an attacker can cut a stream short.
- The result is a new `net.Conn`. The old one must not be used after the call.
- The deadlines limit the handshake.
- The roots are the ones that Homebrew or the operating system has. `SSL_CERT_FILE` replaces them.

## 5. Implementation

`net/tls.yar` implements TLS 1.3 over `net.Conn`, and `std/crypto` has the
cryptography. Both are Yar packages. Keys come from X25519, and data uses
ChaCha20-Poly1305 or AES-128-GCM. Deadlines, `close`, and task cancellation work
as before, because the socket does not change.

## 6. Alternatives

- The TLS library of each operating system: three implementations and different
  behavior.
- A library in the runtime. It has had more review, but the runtime should hold
  only what needs the operating system or the scheduler.
- TLS 1.2 as a fallback. It needs much more code, and its old modes are where most
  mistakes are.

## 7. Limits

- Servers that speak only TLS 1.2 do not work.
- No expert has audited the cryptography.
- There are no client certificates or revocation checks.
- Random bytes come from `/dev/urandom`, so TLS does not work on Windows yet.
- Proposal 0046 adds the server side.
