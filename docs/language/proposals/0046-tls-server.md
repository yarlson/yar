# Proposal: TLS Server

Status: accepted

Implementation: implemented

## 1. Summary

`use_certificate` makes a `net.Listener` or an `http.Server` speak TLS.

## 2. Motivation

A Yar backend needed a proxy in front of it to serve `https`.

## 3. User-Facing Examples

```yar
server := http.listen(net.Addr{host: "", port: 443}, http.default_limits())?
server.use_certificate(fs.read_file("chain.pem")?, fs.read_file("key.pem")?)?
```

## 4. Semantics

- Connections that are accepted after the call use TLS 1.3.
- A second call replaces the certificate. Open connections keep the old one.
- A certificate and a key that do not belong together are
  `net.InvalidCertificate`, and the listener does not change.
- The handshake is part of the first read or write, so its deadlines apply.

## 5. Implementation

The listener keeps the certificate and the key. `accept` gives each connection a
session, and the session finishes the handshake before it moves data. HTTP code
does not change.

## 6. Alternatives

- Do the handshake in `accept`. One slow client would then stop all others.
- A separate `listen_tls`. Renewal would still need a second function.
- Take file paths. PEM text also works with secrets from the environment.

## 7. Limits

There are no client certificates, HTTP/2, or automatic certificates, and one
listener has one certificate for all names. The program must notice a renewed
file itself.
