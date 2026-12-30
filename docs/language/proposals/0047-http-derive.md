# Proposal: HTTP Derive

Status: accepted

Implementation: implemented

## 1. Summary

`@derive(http)` before an interface generates a server and a client for an HTTP
API.

## 2. Motivation

A handler repeats the same work for each endpoint: read the path, the query, and
the body, call a function, and turn the result or the error into a response. The
client repeats it in the other direction, and the two can disagree.

## 3. User-Facing Examples

```yar
@derive(http)
@status(404, error.NotFound)
interface Todos {
    @get("/todos/{id}")
    find(id i64) !Todo
}

response := todos_serve(store, request)?
todo := todos_client(client).find(7)?
```

## 4. Semantics

- A parameter comes from the path, the query, or the JSON body. Its name and type
  decide which one.
- An error with a `@status` crosses the network. Any other error is status 500,
  and the client does not learn its name.
- The generated client satisfies the interface, so code does not need to know if
  the service is local.

## 5. Implementation

`derive_http.rs` generates Yar source. The code that does not depend on the
interface is in `stdlib/packages/http/api.yar`.

## 6. Alternatives

- Generate from an OpenAPI file. The types would then exist twice.
- Attributes on functions. An interface also gives the client its type.

## 7. Limits

A method cannot read a header or send a stream. Use `std/http` directly for
these. The client can add a header to every request with `with_header`.
