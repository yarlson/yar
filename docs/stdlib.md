# The standard library

The standard library is part of the compiler, so there is nothing to install. It
is written in Yar, and only the packages that you import go into your program.
Import a package with the prefix `std/`:

```
import "std/strings"

fn main() i32 {
    print(strings.join([]str{"a", "b"}, ", ") + "\n")
    return 0
}
```

`yar docs std/strings` prints one section of this page. Take every name and
signature from here; do not guess one from another language.

In the lists on this page, `!T` means that a call can fail. See
[Errors](YAR.md#errors). Error names belong to the package, such as
`fs.NotFound`, and `error.Closed` is shared by all packages.

| Package | Use it for |
| --- | --- |
| **Text and data** | |
| [`strings`](#strings) | search, split, join, replace, parse numbers |
| [`utf8`](#utf8) | read characters |
| [`conv`](#conv) | convert between integers, bytes, and text |
| [`sort`](#sort) | sort slices |
| [`json`](#json) | read and write JSON |
| [`url`](#url) | encode text for URLs, and read queries |
| **System** | |
| [`cli`](#cli) | command-line arguments with help |
| [`fs`](#fs) | files and directories |
| [`path`](#path) | file paths |
| [`io`](#io) | interfaces for streams |
| [`stdio`](#stdio) | standard error |
| [`env`](#env) | environment variables |
| [`process`](#process) | run other programs |
| [`time`](#time) | clocks, durations, dates |
| **Network and storage** | |
| [`http`](#http) | HTTP server, router, and client |
| [`net`](#net) | TCP and TLS connections |
| [`sql`](#sql) | an SQL database in one file |
| [`crypto`](#crypto) | hashes, encryption, signatures |
| **Tests** | |
| [`testing`](#testing) | assertions and generated values |
| [`verify`](#verify) | check every state of a model |

## strings

```text
strings.contains(s str, substr str) bool
strings.has_prefix(s str, prefix str) bool
strings.has_suffix(s str, suffix str) bool
strings.index(s str, substr str) i32
strings.count(s str, substr str) i32
strings.repeat(s str, n i32) str
strings.replace(s str, old str, new str, n i32) str
strings.trim(s str, cutset str) str
strings.trim_left(s str, cutset str) str
strings.trim_right(s str, cutset str) str
strings.split(s str, sep str) []str
strings.join(parts []str, sep str) str
strings.to_lower(s str) str
strings.to_upper(s str) str
strings.from_byte(b i32) str
strings.parse_i64(s str) !i64
```

- `index` returns `-1` when the text is absent.
- `replace` changes the first `n` places, or all of them when `n` is negative.
- `trim` removes any of the characters in `cutset` from both ends.
- `to_lower` and `to_upper` change only ASCII letters.
- `parse_i64` returns `InvalidInteger` or `IntegerOverflow`.

## utf8

```text
utf8.decode(s str, off i32) !i32
utf8.width(s str, off i32) !i32
utf8.is_letter(r i32) bool
utf8.is_digit(r i32) bool
utf8.is_space(r i32) bool
```

`decode` returns the character at a byte offset, and `width` returns its size in
bytes. Together they read a string:

```
import "std/utf8"

fn main() !i32 {
    text := "héy"
    for at := 0; at < len(text); at += utf8.width(text, at)? {
        print("${utf8.decode(text, at)?} ")
    }
    print("\n")   // 104 233 121
    return 0
}
```

`is_letter` also accepts `_`. The errors are `InvalidUTF8` and `OutOfRange`.

## conv

```text
conv.to_i64(n i32) i64
conv.to_i32(n i64) i32
conv.byte_to_str(b i32) str
conv.itoa(n i32) str
conv.itoa64(n i64) str
```

`to_i32` drops the high bits of a number that does not fit. `byte_to_str` stops the
program when the value is not from 0 to 255. For a number in text, `to_str(n)` or
`"${n}"` is shorter than `itoa`.

## sort

```text
sort.strings(values []str) void
sort.i32s(values []i32) void
sort.i64s(values []i64) void
```

Each function sorts the slice in place, from small to large. Strings are compared
by their bytes. The current algorithm is an insertion sort, so it is slow for
large slices.

## json

`@derive(json)` writes an encoder and a decoder for a struct:

```
import "std/json"

@derive(json)
struct Todo {
    title str
    tags []str
    note *str
}

fn main() !i32 {
    todo := todo_from_json(json.parse("{\"title\":\"ship\",\"tags\":[\"a\"]}")?)?
    todo.title = "shipped"
    print(json.encode(todo.to_json())? + "\n")
    return 0
}
```

- The functions are `value.to_json() json.Value` and
  `todo_from_json(input json.Value) !Todo`. The second name is the struct name in
  snake case. Both are `pub` when the struct is.
- A field is a `bool`, `i32`, `i64`, `str`, `[]T`, `map[str]T`, `*T`, or a struct
  that has the same two functions, derived or your own. Generic structs do not
  work.
- The decoder ignores members that it does not know. A missing member is
  `NotFound`, but a missing or `null` pointer is `nil`.

To work with JSON of any shape, use the value tree:

```text
json.parse(text str) !json.Value
json.encode(value json.Value) !str
json.int(value i64) json.Value
json.number(text str) !json.Value
json.get(value json.Value, name str) !json.Value
json.get_optional(value json.Value, name str) !json.Value
json.is_null(value json.Value) bool
json.as_bool(value json.Value) !bool
json.as_str(value json.Value) !str
json.as_i64(value json.Value) !i64
json.as_i32(value json.Value) !i32
json.as_array(value json.Value) ![]json.Value
json.as_object(value json.Value) ![]json.Member
```

`json.Value` is an enum with the cases `Null`, `Bool { value bool }`,
`Number { text str }`, `String { value str }`, `Array { items []Value }`, and
`Object { members []Member }`. A `json.Member` has the
fields `name str` and `value json.Value`.

```
import "std/json"

fn title_of(text str) !str {
    return json.as_str(json.get(json.parse(text)?, "title")?)
}

fn reply(title str) !str {
    return json.encode(json.Value.Object([]json.Member{
        json.Member{name: "title", value: json.Value.String(title)},
    }))
}
```

- `get` returns `NotFound` for a missing member, and `get_optional` returns `Null`.
- A read of the wrong kind is `TypeMismatch`.
- Numbers keep their text, so no digit is lost. `as_i64` and `as_i32` accept only
  whole numbers that fit, and otherwise return `OutOfRange`.
- `parse` is strict: `InvalidJSON` for wrong text, `DuplicateName` for a repeated
  name, and `TooDeep` for more than 128 levels.
- `encode` checks values that you build and can return `InvalidNumber`,
  `InvalidString`, `DuplicateName`, or `TooDeep`.

## url

```text
url.percent_encode(s str) str
url.percent_decode(s str) !str
url.parse_query(raw str) !url.Query
Query.get(name str) !str
Query.values(name str) []str
Query.params() []url.Param
```

- `percent_encode` keeps letters, digits, `-`, `.`, `_`, and `~`.
- `parse_query` reads `a=1&b=2`, also from the body of a form. `+` is a space
  there, but not in `percent_decode`.
- `get` returns the first value or `NotFound`, `values` returns all values of a
  name, and `params` returns every pair. A `url.Param` has
  the fields `name str` and `value str`.
- A wrong `%` sequence is `InvalidEscape`.

## cli

`@derive(cli)` makes a command-line parser from a struct. The comments become the
help text.

```
import "std/cli"

// Prints a greeting.
@derive(cli)
struct Greet {
    // Who to greet.
    name str
    // How many times.
    count *i32
    loud bool
    others []str
}

fn main() i32 {
    args := cli.args()
    options := greet_from_args(args) or |err| {
        return args.report()
    }
    print("hello ${options.name}\n")
    return 0
}
```

```text
$ greet --help
Prints a greeting.

usage: greet [options] <name> [others...]

arguments:
  <name>          Who to greet.
  [others...]

options:
  --count NUMBER  How many times.
  --loud
  --help          Show this help.
```

| Field type | On the command line |
| --- | --- |
| `str`, `i32`, `i64` | a required argument, in the order of the fields |
| `*str`, `*i32`, `*i64` | `--name VALUE` or `--name=VALUE`; `nil` when absent |
| `bool` | `--name`; `false` when absent |
| `[]str`, `[]i32`, `[]i64` | all arguments that are left; must be the last field |

- The function `greet_from_args(args *cli.Args) !Greet` has the struct name in
  snake case. It is `pub` when the struct is.
- `args.report()` prints the help and returns 0, or prints what is wrong to
  standard error and returns 2.
- `dry_run` becomes `--dry-run`. `--` ends the options. `-5` is a value.

Without the derive, describe the arguments yourself, call `parse`, and read them.
`cli.from` takes the words of a command line, which is useful in tests.

```text
cli.args() *cli.Args
cli.from(move argv []str) *cli.Args
Args.describe(move about str) void
Args.argument(move name str, move kind str, move help str) void
Args.option(move name str, move kind str, move help str) void
Args.flag(move name str, move help str) void
Args.rest(move name str, move kind str, move help str) void
Args.parse() !void
Args.has(name str) bool
Args.count(name str) i32
Args.as_str(name str, index i32) !str
Args.as_i32(name str, index i32) !i32
Args.as_i64(name str, index i32) !i64
Args.usage() str
Args.help() str
Args.report() i32
```

`parse` returns `Help` for `--help` or `-h`, and `Usage` for wrong arguments.

## fs

```text
fs.read_file(path str) !str
fs.write_file(path str, data str) !void
fs.read_dir(path str) ![]fs.DirEntry
fs.stat(path str) !fs.EntryKind
fs.mkdir_all(path str) !void
fs.remove_all(path str) !void
fs.rename(from str, to str) !void
fs.temp_dir(prefix str) !str
```

- A `fs.DirEntry` has the fields `name str` and `is_dir bool`. `fs.EntryKind` is `File`, `Directory`,
  or `Other`.
- `rename` replaces a file that has the new name.
- The errors are `NotFound`, `PermissionDenied`, `AlreadyExists`, `InvalidPath`,
  `InvalidArgument`, `IO`, and `error.Closed`.

**In tests**, use the service `fs.Files` instead of the functions. It has
`read_file`, `write_file`, and `remove_all`. `fs.disk()` is the real disk, and
`fs.memory()` is an empty one in memory. See [Services](YAR.md#services).

**To read or write a file in parts**, open it. `read` returns an empty string at
the end of the file, and `write` returns the number of bytes that it wrote. A
`fs.File` cannot go to another task.

```text
fs.open_read(path str) !fs.File
fs.open_write(path str) !fs.File
File.read(max_bytes i32) !str
File.write(data str) !i32
File.close() !void
```

**To share an open file between tasks**, use `fs.open_shared`, which creates the
file if it does not exist:

```text
fs.open_shared(path str) !fs.SharedFile
SharedFile.read_at(offset i64, max_bytes i32) !str
SharedFile.append(data str) !void
SharedFile.truncate(size i64) !void
SharedFile.sync() !void
SharedFile.try_lock() !bool
SharedFile.unlock() !void
SharedFile.close() !void
```

- When `read_at` returns fewer bytes than you ask for, it reached the end.
- `sync` returns when the data is on the disk. `close` does not do that.
- `try_lock` works between processes too, but only if all of them ask for the lock.

## path

```text
path.clean(p str) str
path.join(parts []str) str
path.dir(p str) str
path.base(p str) str
path.ext(p str) str
```

These functions work on the text of a path and do not look at the disk. They
accept `\` and always return `/`.

## io

Interfaces for anything that you can read from or write to, such as `fs.File` and
`net.Conn`:

| Interface | Methods |
| --- | --- |
| `io.Reader` | `read(max_bytes i32) !str` |
| `io.Writer` | `write(data str) !i32` |
| `io.Closer` | `close() !void` |
| `io.ReadCloser`, `io.WriteCloser`, `io.ReadWriter` | two of them together |

```text
io.copy(dst io.Writer, src io.Reader, chunk_size i32) !i64
io.read_all(src io.Reader, chunk_size i32, max_bytes i32) !str
io.close_quiet(c io.Closer) void
```

`read_all` returns `LimitExceeded` when there are more than `max_bytes`. `copy`
returns `IO` when the writer takes only a part. A size that is not positive is
`InvalidArgument`. Errors from the reader and the
writer reach you unchanged. `close_quiet` ignores the error of `close`.

## stdio

```text
stdio.eprint(msg str) void
```

Writes to standard error. For standard output, use the builtin `print`.

## env

```text
env.lookup(name str) !str
```

Returns `NotFound` when the variable is not set. The other errors are
`InvalidArgument`, `PermissionDenied`, and `IO`.

## process

```
import "std/process"

fn main() !i32 {
    limits := process.limits(5000, 65536, 65536)?
    result := process.run([]str{"git", "--version"}, limits, process.cancellation())?
    print(result.stdout)
    return result.exit_code
}
```

```text
process.args() []str
process.limits(timeout_milliseconds i64, max_stdout_bytes i64, max_stderr_bytes i64) !process.Limits
process.run(argv []str, limits process.Limits, cancellation process.Cancellation) !process.Result
process.run_inherit(argv []str, timeout_milliseconds i64, cancellation process.Cancellation) !i32
process.cancellation() process.Cancellation
process.cancel(value process.Cancellation) void
```

- `run` collects the output. A `process.Result` has the fields
  `exit_code i32`, `stdout str`, and `stderr str`. `run_inherit` lets the program use your input and output, and returns
  the exit code.
- An exit code other than 0 is a result, not an error.
- The time limit is at least 1 millisecond and at most 24 hours. Each output
  limit is at most 64 MiB.
- When a limit is reached, or another task calls `cancel`, the program and its
  children are stopped before the call returns, and the output is lost. A Unix
  program that starts its own session can escape. This is not a sandbox.
- The errors are `NotFound`, `PermissionDenied`, `InvalidArgument`, `Timeout`,
  `LimitExceeded`, `Cancelled`, and `IO`.

## time

Three types keep different things apart: a `time.Timestamp` is a moment in the
world, a `time.Instant` measures inside one process, and a `time.Duration` is a
length of time.

```
import "std/time"

fn main() !i32 {
    start := time.instant()
    time.sleep(time.milliseconds(5)?)?
    elapsed := time.instant_difference(time.instant(), start)?
    print("${time.duration_nanoseconds(elapsed) / 1000000} ms\n")
    print(time.format_rfc3339(time.now()?) + "\n")
    return 0
}
```

```text
time.now() !time.Timestamp
time.instant() time.Instant
time.sleep(duration time.Duration) !void

time.nanoseconds(value i64) time.Duration
time.microseconds(value i64) !time.Duration
time.milliseconds(value i64) !time.Duration
time.seconds(value i64) !time.Duration
time.minutes(value i64) !time.Duration
time.hours(value i64) !time.Duration
time.duration_nanoseconds(value time.Duration) i64

time.timestamp_add(value time.Timestamp, span time.Duration) !time.Timestamp
time.timestamp_subtract(value time.Timestamp, span time.Duration) !time.Timestamp
time.timestamp_difference(left time.Timestamp, right time.Timestamp) !time.Duration
time.timestamp_before(left time.Timestamp, right time.Timestamp) bool
time.timestamp_equal(left time.Timestamp, right time.Timestamp) bool
time.timestamp_unix_nanoseconds(value time.Timestamp) i64
time.timestamp_from_unix_nanoseconds(value i64) time.Timestamp

time.instant_difference(later time.Instant, earlier time.Instant) !time.Duration
time.instant_before(left time.Instant, right time.Instant) bool
time.instant_equal(left time.Instant, right time.Instant) bool

time.utc_date(value time.Timestamp) time.Date
time.from_utc(year i32, month i32, day i32, hour i32, minute i32, second i32, nanosecond i32) !time.Timestamp
time.format_rfc3339(value time.Timestamp) str
time.parse_rfc3339(value str) !time.Timestamp
```

- A timestamp counts nanoseconds, so it reaches from about 1677 to 2262. A result
  outside a range is `Overflow`.
- A `time.Date` has `year`, `month`, `day`, `hour`, `minute`, `second`,
  `nanosecond`, and `weekday`, all `i32`. `weekday` is 0 on Sunday. It is always UTC. There are
  no other time zones.
- `from_utc` and `parse_rfc3339` are strict and do not correct wrong dates. Wrong
  text is `InvalidFormat`, for example a small `t` or `z`, or the offset `-00:00`.
- A sleep in a canceled task returns `Canceled`. A negative sleep is
  `InvalidArgument`.

### Time in tests

`time.Clock` is a [service](YAR.md#services) with `now` and `sleep`.
`time.system_clock()` is the real clock. `time.simulated_clock(start)` is a clock
for tests, in which an hour takes no time:

```
import "std/time"

error TooSlow

fn download() !str needs { time.Clock } {
    time.Clock.sleep(time.hours(2)?)?
    return "data"
}

fn give_up() !str needs { time.Clock } {
    time.Clock.sleep(time.hours(1)?)?
    return error.TooSlow
}

fn fetch() !str needs { time.Clock } {
    return race !str {
        spawn download()
        spawn give_up()
    }
}

test "gives up after an hour" {
    provide { time.Clock = time.simulated_clock(time.timestamp_from_unix_nanoseconds(0)) } {
        fetch() or |err| {
            assert err == error.TooSlow
            return
        }
        assert false
    }
}
```

Simulated time moves only when all tasks wait for a channel, a group, a race, or a
simulated sleep. Then it jumps to the earliest sleep and wakes that task. Tasks
with the same wake time wake in the order in which they were started, so the
result is always the same. Real work, such as a network call, holds the clock
until it is done. All simulated clocks in a process move together.

## http

An HTTP/1.1 server and client, with TLS.

### Server

```
import "std/http"
import "std/net"

fn main() !i32 {
    router := http.router([]http.Route{
        http.route("GET", "/users/{id}", get_user)?,
    })?
    server := http.listen(net.Addr{host: "127.0.0.1", port: 8080}, http.default_limits())?
    for {
        connection := server.accept()?
        connection.serve(fn(request http.Request) !http.Response {
            return router.serve(request)
        }) or |err| {
            print("request failed: ${err}\n")
        }
    }
    return 0
}

fn get_user(request http.Request) !http.Response {
    return http.text(200, "user " + request.path_value("id")? + "\n")
}
```

This server answers one request at a time. To answer several, start tasks that
each call `accept` on the same server. [`examples/todo_api`](../examples/todo_api/)
does this. Each task needs its own router.

```text
http.listen(addr net.Addr, limits http.Limits) !http.Server
http.default_limits() http.Limits
http.limits(max_head_bytes i32, max_body_bytes i32, read_timeout_millis i32, write_timeout_millis i32) !http.Limits
Server.accept() !http.Connection
Server.use_certificate(certificate str, key str) !void
Server.addr() !net.Addr
Server.close() !void
Connection.serve(handler fn(http.Request) !http.Response) !void
Connection.local_addr() !net.Addr
Connection.remote_addr() !net.Addr
Connection.close() !void
```

- `serve` reads one request, writes one response, and closes the connection.
- The default limits are 32 KiB for the head of a message, 1 MiB for the body, 5
  seconds to read, and 5 seconds to write.
- The server rejects malformed and ambiguous requests itself, for example with 414
  for a long URL, 431 for long headers, and 505 for another HTTP version. For a
  URL with a host in it, that host replaces the `Host` header. A handler that
  returns an error gives the client an empty error response, and `serve` returns
  the error to you.

**HTTPS.** Call `use_certificate` before the first `accept`:

```
import "std/fs"
import "std/http"
import "std/net"

fn https_server() !http.Server {
    server := http.listen(net.Addr{host: "", port: 443}, http.default_limits())?
    server.use_certificate(fs.read_file("chain.pem")?, fs.read_file("key.pem")?)?
    return server
}
```

Call it again to renew the certificate while the server runs. A slow handshake
does not block `accept`. A failed one is `net.TLSFailure`.

### Requests and responses

```text
http.Request   method str, target str, headers []http.Header, body str, path_values []url.Param
http.Header    name str, value str
```

All fields are public, so a test can write a request without a network. A slice
that you omit is empty. `path_values` is a slice and not a map; a router fills it,
and `path_value` reads it.

```text
Request.path() str
Request.path_value(name str) !str
Request.query() !url.Query
Request.header(name str) !str
Request.header_values(name str) ![]str
http.text(status i32, body str) !http.Response
http.json(status i32, body str) !http.Response
http.response(status i32, body str) !http.Response
Response.with_header(name str, value str) !http.Response
Response.add_header(name str, value str) !http.Response
Response.status() i32
Response.body() str
Response.header(name str) !str
```

- Names of headers ignore case. A missing header is `HeaderNotFound`.
- `with_header` replaces a header, and `add_header` adds one more. Both take the
  response and return it.
- You cannot set the headers that control the connection, such as
  `Content-Length`.
- A handler is an ordinary function, so a test can call it without a network.

```
package main

import "std/http"

fn hello(request http.Request) !http.Response {
    return http.text(200, "hello, " + request.query()?.get("name")?)
}

fn main() i32 {
    return 0
}

test "says hello" {
    response := hello(http.Request{method: "GET", target: "/hello?name=Ada"})?
    assert response.status() == 200
    assert response.body() == "hello, Ada"
}
```

### Routes

```text
http.route(method str, pattern str, move handler fn(http.Request) !http.Response) !http.Route
http.router(move routes []http.Route) !http.Router
Router.serve(req http.Request) !http.Response
```

- `{id}` matches one part of the path. `{path...}`, at the end, matches the rest.
- The most specific route wins: fixed text, then `{id}`, then `{path...}`.
- `/users` and `/users/` are different. Values are already decoded.
- A `GET` route also answers `HEAD`. An unknown path gets 404, and a known path
  with a wrong method gets 405.
- `router` returns `RouteConflict` for two routes that match the same requests.

### Client

```
import "std/http"

fn main() !i32 {
    page := http.get("https://example.com/")?
    print("${page.status()} ${len(page.body())}\n")

    request := http.client_request("PUT", "http://localhost:8080/todos/1", "{}")?
    request = request.with_header("content-type", "application/json")?
    updated := request.send(http.limits(32768, 1048576, 10000, 2000)?)?
    return updated.status()
}
```

```text
http.get(url str) !http.Response
http.post(url str, content_type str, body str) !http.Response
http.client_request(method str, url str, body str) !http.ClientRequest
ClientRequest.with_header(name str, value str) !http.ClientRequest
ClientRequest.send(limits http.Limits) !http.Response
```

- A status such as 404 is a response, not an error.
- The client does not follow redirects and does not try again.
- `https` needs a valid certificate, or the result is `net.UntrustedCertificate`.
  You cannot turn this off. Yar uses the root certificates of the system. To use
  others, set `SSL_CERT_FILE` to a PEM file.
- The write timeout covers the connection, the handshake, and the request. The
  read timeout covers the complete response. Both end with `net.Timeout`.
- To pass a received response on from a handler, build a new one.

### HTTP APIs

`@derive(http)` writes a server and a client from an interface:

```
import "std/http"
import "std/json"

error NotFound

@derive(json)
struct Todo {
    id i64
    title str
}

@derive(http)
@status(404, error.NotFound)
interface Todos {
    @get("/todos")
    list(done *bool, limit i32) ![]Todo

    @post("/todos")
    create(draft Todo) !Todo

    @get("/todos/{id}")
    find(id i64) !Todo

    @delete("/todos/{id}")
    remove(id i64) !void
}

fn handle(todos Todos, request http.Request) !http.Response {
    return todos_serve(todos, request)
}

fn title_of(id i64) !str {
    api := todos_client(http.client("http://127.0.0.1:8080")?)
    return api.find(id)?.title
}
```

- `todos_serve` calls the method that fits the request. Your type only needs the
  methods of the interface.
- `todos_client` has the same methods and sends requests. It satisfies the
  interface too, so a test can use the service with or without a network.
- A method starts with `@get`, `@post`, `@put`, `@patch`, or `@delete`, and its
  result starts with `!`.
- A parameter with a name from the path comes from the path. Another `str`,
  `bool`, `i32`, or `i64` comes from the query, and a pointer to one is optional.
  One parameter of another type is the JSON body. `@get` and `@delete` have no
  body.
- A result is JSON with status 200. A `void` result is status 204.
- `@status` connects an error with a status, and the client returns the same
  error. Any other error is status 500, and its name stays on the server. A
  request that does not fit gets 400, 404, 405, or 415.

```text
http.client(base str) !http.Client
Client.with_header(name str, value str) !http.Client
Client.with_limits(limits http.Limits) http.Client
```

The package exports a few more names, such as `http.Call`, for the code that the
derive writes. Do not use them directly.

### Errors and limits

The errors are `BadRequest`, `BodyTooLarge`, `ExpectationFailed`,
`HeaderNotFound`, `HeaderTooLarge`, `HTTPVersionNotSupported`, `InvalidArgument`,
`InvalidResponse`, `PathValueNotFound`, `RouteConflict`, `UnexpectedStatus`,
`UnsupportedMediaType`, `UnsupportedMethod`, `UnsupportedScheme`,
`UnsupportedTransferEncoding`, and `URITooLong`. Errors from `net` and from your
handler reach you unchanged.

There is no keep-alive, HTTP/2, compression, WebSocket, or streaming of bodies.

## net

TCP connections, with TLS 1.3.

```text
net.listen_stream(host str, port i32) !net.Listener
net.connect_stream(host str, port i32) !net.Conn
net.connect_stream_within(host str, port i32, timeout_millis i32) !net.Conn
net.resolve(host str, port i32) !net.Addr

Listener.accept() !net.Conn
Listener.use_certificate(certificate str, key str) !void
Listener.addr() !net.Addr
Listener.close() !void

Conn.read(max_bytes i32) !str
Conn.write(data str) !i32
Conn.shutdown_write() !void
Conn.close() !void
Conn.start_tls(server_name str) !net.Conn
Conn.local_addr() !net.Addr
Conn.remote_addr() !net.Addr
Conn.set_read_deadline(millis i32) !void
Conn.set_write_deadline(millis i32) !void
Conn.set_read_deadline_after(millis i32) !void
Conn.set_write_deadline_after(millis i32) !void
```

- A `net.Addr` has the fields `host str` and `port i32`. An empty host listens on every IPv4
  address.
- `read` takes 1 byte to 64 MiB at a time, and returns an empty string only at the
  end of the data. `write` can write
  less than you ask for and returns the count.
- `shutdown_write` tells the other side that you are done, and you can still read.
- `set_read_deadline` limits each read. `set_read_deadline_after` sets one end
  time for all reads from now on. Zero in the first form removes the limit. The
  write versions are the same.
- Tasks can share a connection or a listener. One can read while another writes.
  When a task closes it, a waiting call in another task returns `error.Closed`.

**TLS.** `start_tls` turns a client connection into an encrypted one; use only
the result after that. It needs a valid certificate for `server_name`.
`use_certificate` does the same for a listener. It takes the PEM text of the
certificate chain and of the private key, and the handshake runs in the first
`read` or `write`. TLS does not work on Windows yet.

The errors are `ConnectionRefused`, `ConnectionReset`, `AddrInUse`, `Timeout`,
`NotFound` for an unknown host, `PermissionDenied`, `InvalidArgument`,
`InvalidCertificate`, `UntrustedCertificate`, `TLSFailure`, `IO`, and
`error.Closed`.

## sql

An SQL database in one file. It runs in your program, so there is no server.

```
import "std/sql"

@derive(sql)
struct Todo {
    id i64
    title str
    done bool
    priority *i32
}

fn main() !i32 {
    db := sql.open(":memory:")?
    db.script("create table todos (id integer primary key, title text not null, done boolean not null default false, priority integer)")?
    db.execute("insert into todos (title) values (?)", []sql.Value{sql.text("ship it")})?
    rows := db.query("select * from todos where done = ?", []sql.Value{sql.boolean(false)})?
    for i := 0; i < len(rows); i += 1 {
        todo := todo_from_row(rows[i])?
        print("${todo.id} ${todo.title}\n")
    }
    db.close()?
    return 0
}
```

```text
sql.open(path str) !sql.Database
Database.script(sql str) !void
Database.execute(sql str, params []sql.Value) !i64
Database.query(sql str, params []sql.Value) ![]sql.Row
Database.query_one(sql str, params []sql.Value) !sql.Row
Database.transaction(body fn(sql.Database) !void) !void
Database.message() str
Database.close() !void
```

- `open` creates the file if it does not exist. `:memory:` is a database without a
  file.
- `script` runs any number of statements, and all of them work or none does.
- `execute` returns the number of changed rows. `query_one` returns the first row
  or `NoRows`.
- `message` explains the last error, for example `not unique: todos (title)`.

**Values.** Always pass values as parameters, never inside the SQL text:

```text
sql.text(value str) sql.Value
sql.integer(value i64) sql.Value
sql.boolean(value bool) sql.Value
sql.decimal(value str) sql.Value
```

`sql.Value` is an enum with the cases `Null`, `Integer { value i64 }`,
`Decimal { text str }`, `Text { value str }`, `Boolean { value bool }`, and
`Blob { bytes str }`. For NULL, pass `sql.Value.Null`.

**Rows.** `@derive(sql)` writes `todo_from_row(row sql.Row) !Todo`, which reads the
column with the name of each field. A field is a `str`, `i32`, `i64`, or `bool`,
or a pointer to one, which is `nil` for NULL. To read a row yourself:

```text
Row.columns() []str
Row.get(name str) !sql.Value
Row.is_null(name str) !bool
Row.as_str(name str) !str
Row.as_i64(name str) !i64
Row.as_i32(name str) !i32
Row.as_bool(name str) !bool
```

**Transactions.** The changes stay when the function succeeds. They are undone
when it returns an error or its task is canceled. Use the database that the
function receives:

```
import "std/sql"

fn move_five(db sql.Database) !void {
    return db.transaction(fn(tx sql.Database) !void {
        tx.execute("update accounts set total = total - 5 where id = 1", []sql.Value{})?
        tx.execute("update accounts set total = total + 5 where id = 2", []sql.Value{})?
        return
    })
}
```

Tasks can share a database, and several processes can open the same file.
Statements run one after the other. While a transaction is open, other statements
wait, and return `Busy` after about 5 seconds.

### The SQL that it understands

- **Queries:** `select` with `distinct`, `join`, `left join`, `cross join`,
  `where`, `group by`, `having`, `order by`, `limit`, `offset`, `union`,
  `union all`, `with`, and `with recursive`.
- **Changes:** `insert` with rows or a query, `update`, and `delete`, each with
  `returning`. `on conflict (columns) do nothing` or `do update set`, where
  `excluded` is the new row.
- **Tables:** `create table`, `drop table`, `create index`,
  `create unique index`, `drop index`, and `alter table` with `add column` or
  `drop column`.
- **Column types:** `integer`, `decimal`, `text`, `boolean`, and `blob`.
- **Column rules:** `primary key`, `unique`, `not null`, `default`, `check`, and
  `references` with `on delete restrict`, `cascade`, or `set null`. An `integer`
  primary key without a value gets the next number.
- **Expressions:** `and`, `or`, `not`, comparisons, `is null`,
  `is distinct from`, `in`, `between`, `like`, `exists`, `case`, `cast`, `||`,
  arithmetic, and queries in parentheses.
- **Functions:** `abs`, `coalesce`, `instr`, `length`, `lower`, `max`, `min`,
  `now`, `nullif`, `replace`, `round`, `substr`, `trim`, `typeof`, and `upper`.
- **Aggregates:** `avg`, `count`, `max`, `min`, `string_agg`, and `sum`.

Types are strict. A comparison of two types, or a value of the wrong type for a
column, is `TypeMismatch`. A condition must be a boolean. Decimals are exact, with
at most 18 digits, and a result that does not fit is `OutOfRange`. Names and
`like` ignore the case of ASCII letters.

### Limits

- All rows are in memory, so the database must fit into it. A result has at most
  64 MiB, and more is `LimitExceeded`.
- A change is on the disk when its call returns. A crash loses only a change whose
  call did not return.
- The other errors are `CannotOpen`, `Constraint`, `Corrupt`, `InvalidArgument`,
  `InvalidSQL`, `IO`, `NotFound` for an unknown column, and `error.Closed`.

## crypto

The cryptography behind TLS, written in Yar.

> [!WARNING]
> No expert has audited this package or the TLS that uses it. Do not trust it with
> data that matters.

All values are bytes in a `str`, not hexadecimal text.

```text
crypto.random(count i32) !str
crypto.equal(a str, b str) bool
crypto.sha256(data str) str
crypto.sha384(data str) str
crypto.sha512(data str) str
crypto.hmac_sha256(key str, data str) str
crypto.hkdf_extract(salt str, secret str) str
crypto.hkdf_expand(secret str, info str, length i32) str
crypto.seal(cipher crypto.Cipher, key str, nonce str, extra str, data str) !str
crypto.open(cipher crypto.Cipher, key str, nonce str, extra str, sealed str) !str
crypto.x25519(secret str, point str) !str
crypto.x25519_public(secret str) !str
crypto.sign_ecdsa(curve crypto.Curve, secret str, digest str) !str
crypto.verify_ecdsa(curve crypto.Curve, key str, digest str, signature str) !void
crypto.ecdsa_public(curve crypto.Curve, secret str) !str
crypto.rsa_key(modulus str, exponent str) !crypto.RSAKey
RSAKey.verify_pkcs1(hash crypto.Hash, digest str, signature str) !void
RSAKey.verify_pss(hash crypto.Hash, digest_value str, signature str) !void
crypto.certificates_from_pem(text str) ![]crypto.Certificate
crypto.private_key_from_pem(text str) !crypto.PrivateKey
crypto.verify_server(chain []crypto.Certificate, roots []crypto.Certificate, name str, now i64) !void
```

- `equal` takes the same time for every content. Use it to compare secrets.
- `seal` encrypts and `open` decrypts, with `Cipher.ChaCha20Poly1305` or
  `Cipher.AES128GCM`. Never use a nonce twice with one key.
- The curves are `Curve.P256` and `Curve.P384`.
- A wrong signature or changed data is `InvalidSignature`. A certificate gives
  `InvalidCertificate` when it is malformed and `UntrustedCertificate` when it is
  not valid for the name, the time, or the roots. A wrong key is `InvalidKey`.
- `random` needs `/dev/urandom` and returns `RandomUnavailable` without it, as on
  Windows.

## testing

Most tests need only `test` and `assert`, which are part of
[the language](YAR.md#tests). This package has what remains.

**Generated values.** In a property test, `*testing.Gen` makes values in a range
that you choose. The name labels the value in the report.

```
import "std/testing"

test "a page has at most 25 rows" (gen *testing.Gen) {
    rows := gen.range_i32("rows", 0, 25)
    assert rows / 26 == 0
}
```

```text
Gen.range_i32(name str, low i32, high i32) i32
Gen.range_i64(name str, low i64, high i64) i64
Gen.any_i32(name str) i32
Gen.any_i64(name str) i64
Gen.any_bool(name str) bool
Gen.any_str(name str) str
Gen.any_i32s(name str) []i32
Gen.any_i64s(name str) []i64
Gen.any_strs(name str) []str
```

Both ends of a range are included.

**Assertions** for [test functions](YAR.md#test-functions). They record a failure
and continue. `V` is any type that supports `==` and `to_str`.

```text
testing.equal[V](t *testing.T, got V, want V) void
testing.not_equal[V](t *testing.T, got V, want V) void
testing.is_true(t *testing.T, value bool) void
testing.is_false(t *testing.T, value bool) void
testing.fail(t *testing.T, msg str) void
T.fail(msg str) void
T.log(msg str) void
T.has_failed() bool
T.message_count() i32
T.message(index i32) str
```

A message from `log` is shown only when the test fails.

## verify

A property test tries some inputs. `verify` tries every state that a small model
can reach, so nothing is left out. Use it for a design such as a lock, a queue, or
a protocol.

```
import "std/verify"

struct Light {
    color i32
}

fn steps(light Light) []verify.Step[Light] {
    return []verify.Step[Light]{
        verify.Step[Light]{action: "change", state: Light{color: (light.color + 1) % 3}},
    }
}

test "the light never breaks" {
    model := verify.Model[Light]{
        start: []Light{Light{color: 0}},
        next: steps,
        key: fn(light Light) str {
            return "${light.color}"
        },
    }
    assert verify.always[Light](model, fn(light Light) bool {
        return light.color < 3
    }) == ""
}
```

A `verify.Model[S]` has the `start` states, a function `next` with the possible
steps from a state, and a function `key` that gives equal states the same text.
`max_states` limits the search, and is 100000 when you omit it.

```text
verify.always[S](model verify.Model[S], holds fn(S) bool) str
verify.never_stuck[S](model verify.Model[S], is_end fn(S) bool) str
verify.can_reach[S](model verify.Model[S], goal fn(S) bool) str
verify.eventually[S](model verify.Model[S], goal fn(S) bool) str
```

| Function | It holds when |
| --- | --- |
| `always` | the condition is true in every state |
| `never_stuck` | every state has a next step or is a wanted end |
| `can_reach` | some steps lead to the goal from every state |
| `eventually` | every sequence of steps leads to the goal |

Each function returns an empty string when the property holds. Otherwise it
returns a report with the shortest steps to the problem:

```text
the condition is false after:
  start: 00
  0 waits: 10
  0 enters: 20
```

A search that stops at `max_states` also returns a report, because the answer is
not known. The model is separate from your program: a pass says nothing about code
that does not follow it. [`testdata/verify`](../testdata/verify/main.yar) has a
complete example.
