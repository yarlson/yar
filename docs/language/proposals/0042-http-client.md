# Proposal: HTTP Client

Status: accepted

Implementation: implemented

## 1. Summary

`std/http` can send a request over HTTP/1.1 and read a bounded response.

## 2. Motivation

A Yar program could serve HTTP but could not call another service. A caller had
to write requests and parse responses over `std/net`.

## 3. User-Facing Examples

```yar
response := http.get("http://localhost:8080/todos/1")?

request := http.client_request("PUT", "http://localhost:8080/todos/1", body)?
request = request.with_header("content-type", "application/json")?
updated := request.send(http.default_limits())?
```

## 4. Semantics

- One connection carries one request. There are no redirects or retries, because
  only the caller knows if a request is safe to repeat.
- `http.Limits` bounds the response and each phase. Connecting has a limit too,
  through `net.connect_stream_within`.
- The client refuses an ambiguous response in the same cases as the server
  refuses a request.
- When a write fails, the client still reads, because a server can refuse a
  request before it reads all of it.

## 5. Implementation

`client.yar` uses the parsers of the server. `yar_net_connect` has a timeout
parameter. The connection attempt runs on its own thread, and the caller stops
waiting for it at the limit.

## 6. Limits

Proposal 0043 adds `https`. There are no connection reuse, compression, cookies, proxies, or streaming bodies.
