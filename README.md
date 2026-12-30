# Yar

![Yar](assets/yar-banner.jpg)

Yar is a compiled programming language that targets native executables through
LLVM. It has explicit error handling, closed enums with exhaustive matching,
generics, interfaces, services, property tests, structured concurrency with
cancellation, and ownership-checked memory. It has no garbage collector, no
exceptions, no implicit coercions, and no hidden control flow.

Read [The Yar Code](docs/language/the-yar-code.md) before you write a line.

## Quick look

```bash
yar new hello
cd hello
yar test
yar run
```

Tests live next to the code. A test with parameters runs against generated
inputs, and a failure is shrunk to a minimal example:

```
package main

fn page_count(rows i32) i32 {
    return rows / 25
}

fn main() i32 {
    print("pages: ${page_count(100)}\n")
    return 0
}

test "a full page" {
    assert page_count(25) == 1
}

test "every row has a page" (seed i32) {
    rows := seed % 1000
    assert page_count(rows) * 25 >= rows
}
```

```
$ yar test
PASS: a full page
FAIL: every row has a page
    failed on case 1, shrunk to:
      seed = 1
    main.yar:18: assertion failed: page_count(rows) * 25 >= rows
      left:  0
      right: 1

1 passed, 1 failed
```

Functions say what they need, and tests replace it. No mocks, no globals:

```
package main

import "std/fs"

fn greeting() str needs { fs.Files } {
    name := fs.Files.read_file("name.txt") or |err| {
        return "hello, stranger"
    }
    return "hello, ${name}"
}

fn main() i32 {
    provide { fs.Files = fs.disk() } {
        print("${greeting()}\n")
    }
    return 0
}

test "greets by name" {
    provide { fs.Files = fs.memory() } {
        assert greeting() == "hello, stranger"
        fs.Files.write_file("name.txt", "Ada")?
        assert greeting() == "hello, Ada"
    }
}
```

`race` returns the first result, cancels the other tasks, and waits for them to
stop:

```
package main

import "std/time"

error Timeout

fn fetch(name str, delay i64) !str {
    time.sleep(time.milliseconds(delay)?)?
    return name
}

fn limit(delay i64) !str {
    time.sleep(time.milliseconds(delay)?)?
    return error.Timeout
}

fn main() !i32 {
    winner := race !str {
        spawn fetch("primary", 5000)
        spawn fetch("replica", 10)
        spawn limit(1000)
    }?
    print("${winner} won\n")
    return 0
}
```

`@derive(json)` writes the encoder and the decoder:

```
package main

import "std/json"

@derive(json)
struct Todo {
    title str
    done bool
    tags []str
}

fn main() !i32 {
    todo := todo_from_json(json.parse("{\"title\":\"ship\",\"done\":false,\"tags\":[]}")?)?
    todo.done = true
    print(json.encode(todo.to_json())? + "\n")
    return 0
}
```

Enums are closed. `match` is exhaustive:

```
package main

enum Shape {
    Circle { radius i32 }
    Rect {
        w i32
        h i32
    }
}

fn area(s Shape) i32 {
    match s {
    case Shape.Circle(c) {
        return c.radius * c.radius * 3
    }
    case Shape.Rect(r) {
        return r.w * r.h
    }
    }
}

fn main() i32 {
    print("area: ${area(Shape.Rect{w: 4, h: 5})}\n")
    return 0
}
```

Structured concurrency uses `taskgroup` and typed bounded channels:

```
package main

fn square(v i32, out chan[i32]) void {
    chan_send(out, v * v) or |err| {
        return
    }
}

fn main() i32 {
    out := chan_new[i32](2)

    taskgroup []void {
        spawn square(2, out)
        spawn square(3, out)
    }

    a := chan_recv(out) or |err| {
        return 1
    }
    b := chan_recv(out) or |err| {
        return 1
    }
    print(to_str(a + b) + "\n")
    return 0
}
```

```
$ yar run squares.yar
13
```

## Design

- Functions that can fail return `!T`. The caller handles it or propagates with
  `?`. There are no exceptions.
- Enums are closed and `match` is exhaustive. The compiler tells you when you
  miss a case.
- Packages are explicit. Imports stay qualified. Exported APIs use `pub`.
- Generics use explicit type arguments. The compiler does not guess.
- Methods use explicit receivers. Value and pointer receivers are distinct.
- Dereferencing `nil`, including through pointer field access, terminates with
  a deterministic runtime error.
- Interfaces are named and implicit. A concrete type satisfies an interface by
  providing every required method with an exact signature match.
- Closures capture by value at creation time. A closure that outlives its scope
  takes the values that it captures.
- Structured concurrency uses `taskgroup` for scoped spawning and `chan[T]`
  for bounded FIFO communication.
- Memory has no garbage collector and no `free`. Every value has one owner, and
  the compiler frees it when the owner ends. Parameters borrow, `move` takes,
  and `clone` copies. The compiler rejects a use after a move or a view of a
  value that changed.
- `YAR_MEMORY_CHECK=1` makes a program stop on a leak or a double free.
- The compiler produces LLVM IR and native executables through `clang`.
  There is no interpreter and no VM.
- The standard library is written in Yar and compiled through the same pipeline
  as user code.

## Types

`bool`, `i32`, `i64`, `str`, `error`, typed pointers (`*T`), structs,
interfaces, enums, fixed arrays (`[N]T`), slices (`[]T`), maps (`map[K]V`),
channels (`chan[T]`), and function types.

Fixed-array, slice, and string indexing is bounds-checked at runtime.
Signed integer addition, subtraction, multiplication, and negation wrap to the
operand width. Invalid division and remainder terminate deterministically.

## Concurrency

- `taskgroup []R { ... }` spawns concurrent calls and yields results in spawn
  order.
- `spawn` accepts named function calls and immediately called inline function
  literals inside a taskgroup body; arbitrary function values cannot be
  spawned. Builtins, methods, and host intrinsics without a dedicated task
  wrapper must be called from an inline literal instead.
- A task owns its arguments and captures, so two tasks never share a slice, map,
  or pointer. Function values, interfaces, and file resources cannot enter a
  task.
- `?` is rejected inside a taskgroup body because propagation could bypass the
  mandatory join; handle errors locally or propagate after the group yields.
- `race T { ... }` yields the first result, cancels the other tasks, and joins
  them. Canceled sleeps, channel and socket operations, and child processes stop.
- `chan[T]` is a bounded typed channel created with `chan_new[T](capacity)`.
- `chan_send`, `chan_recv`, and `chan_close` provide the channel operations.
- Each successful `spawn` starts one native OS thread immediately on Linux,
  macOS, and Windows GNU.
- Runtime output is atomic per call. Taskgroup joins reclaim their internal
  handles, and the last owner of a channel frees it.

## Standard library

| Package   | What it does                                          |
| --------- | ----------------------------------------------------- |
| `cli`     | Command-line arguments and help from a struct         |
| `strings` | Split, join, trim, contains, replace, case conversion |
| `utf8`    | Decoding and rune classification                      |
| `conv`    | Numeric and byte/string conversions                   |
| `sort`    | In-place sorting for slices                           |
| `path`    | Path normalization and joining                        |
| `fs`      | Text file, directory, and streaming file operations   |
| `io`      | Stream interfaces and copy/read helpers               |
| `process` | Argv access and child-process execution               |
| `env`     | Environment variable lookup                           |
| `stdio`   | Stderr output                                         |
| `net`     | TCP networking and stream wrappers                    |
| `http`    | Bounded HTTP/1.1 server, routing, and client          |
| `url`     | Percent-encoding and query/form parsing               |
| `json`    | JSON parsing and encoding                             |
| `sql`     | Embedded SQL database, rows to structs                |
| `crypto`  | Hashes, encryption, signatures, and certificates      |
| `time`    | Clocks, durations, sleep, UTC and RFC 3339            |
| `verify`  | Model checking of small state machines                |
| `testing` | Test assertions and generated inputs                  |

`std/http` keeps server control flow explicit: applications create a bounded
server, accept a connection, and serve one request with ordinary Yar errors.
Framing is incremental and strict, bodies and chunk metadata are bounded,
fixed deadlines stop slow clients, and response headers cannot inject or
override connection framing.

See [`examples/http_server`](examples/http_server/) for a minimal sequential
service. Applications choose and bound their own concurrency policy;
[`examples/todo_api`](examples/todo_api/) is a JSON API with routing, a worker
pool, and a store task that owns shared state behind a channel.

Routes name handlers directly and receive decoded path parameters:

```
fn get_todo(req http.Request) !http.Response {
    body := json.Value.Object([]json.Member{
        json.Member{name: "id", value: json.Value.String(req.path_value("id")?)},
    })
    return http.json(200, json.encode(body)?)
}

router := http.router([]http.Route{
    http.route("GET", "/todos/{id}", get_todo)?,
})?
```

```
package main

import "std/http"
import "std/net"

fn main() !i32 {
    server := http.listen(
        net.Addr{host: "127.0.0.1", port: 8080},
        http.default_limits(),
    )?
    for true {
        connection := server.accept()?
        connection.serve(fn(req http.Request) !http.Response {
            return http.text(200, "hello from Yar\n")
        }) or |err| {
            print("http connection failed: " + to_str(err) + "\n")
        }
    }
    return 0
}
```

Source programs launch bounded child processes explicitly. `process.run`
takes validated timeout and stdout/stderr byte limits plus a share-safe
cancellation signal; `process.run_inherit` takes a timeout and the same
cancellation signal. Timeouts, cancellation, and capture-limit breaches
terminate and reap ordinary descendants before returning. These source-level
arguments are independent of the CLI timeout environment variables below.

## Install

Requirements: Rust 2024 toolchain and `clang`.

```bash
cargo build --release -p yar-cli
./target/release/yar check main.yar
```

The Rust 2024 CLI is the shipped `yar` command:

```bash
./target/release/yar check main.yar
./target/release/yar emit-ir main.yar
./target/release/yar build main.yar
./target/release/yar run main.yar -- first-argument --flag
./target/release/yar test .
./target/release/yar new hello
./target/release/yar init
./target/release/yar add local_lib --path=../local-lib
./target/release/yar add http https://github.com/user/http.git --tag=v1.0.0
./target/release/yar fetch
```

The CLI supports `new`, `check`, `emit-ir`, `build`, host `run`, host `test`, `init`,
and dependency manifest, lock, fetch, and update commands. It links the Rust
runtime static library for native build/run/test paths. `YAR_RUNTIME_BUNDLE`
may select a directory containing `yar-runtime.toml` and its static archive;
the CLI validates the bundle's target triple, runtime ABI, compiler
compatibility, archive path, and ordered system libraries before invoking
`clang`. Release installations discover `runtimes/<target-triple>/` next to the
`yar` executable, while source-tree host builds use the same checked-in bundle
manifest with a Cargo-built archive. Cross builds require a matching explicit
or installed bundle. `YAR_RUNTIME_ARCHIVE` is rejected with migration guidance.

A bundle is one target directory:

```text
yar-runtime.toml
libyar_runtime.a
```

The v1 manifest declares `format`, `target`, `runtime_abi`,
`compiler_compatibility`, `archive`, and `[link].system_libraries`. Library
names are data, not raw clang arguments; the CLI preserves their declared order.

If an LLVM library of version 18 or newer is installed, Yar loads it and makes
the machine code in its own process, and `clang` only links. On macOS this is the
`llvm` package of Homebrew. On Linux the `clang` package installs it. Without the
library, and on Windows, `clang` does all the work with the same result.

`CC` selects another C compiler, which then does all the work:

```bash
CC=clang-17 ./bin/yar build main.yar
```

External build, test, and Git subprocesses have configurable operation
deadlines. The defaults are 30 seconds for native builds, 30 seconds for test
binaries, and 300 seconds for one dependency command:

```bash
YAR_BUILD_TIMEOUT_SECS=60 yar build main.yar
YAR_TEST_TIMEOUT_SECS=60 yar test .
YAR_GIT_TIMEOUT_SECS=600 yar lock
```

Values must be positive integer seconds. A `yar run` program itself has no
deadline; only its build phase uses `YAR_BUILD_TIMEOUT_SECS`. Timed subprocesses
are contained as a Unix process group or Windows Job Object so a timeout also
terminates ordinary descendants. A Unix descendant that deliberately creates a
new session is outside that containment boundary.

Those variables configure subprocesses owned by the Rust CLI only. They do not
configure or override `std/process` calls made by the compiled program.

<details>
<summary>Installing clang</summary>

| Platform      | Command                                                                      |
| ------------- | ---------------------------------------------------------------------------- |
| macOS         | Included with Xcode Command Line Tools                                       |
| Debian/Ubuntu | `apt install clang`                                                          |
| Fedora        | `dnf install clang`                                                          |
| Windows       | `winget install LLVM.LLVM` or [releases.llvm.org](https://releases.llvm.org) |

</details>

## Commands

```text
yar <command> [arguments]
yar --manifest-path <path/to/yar.toml> <command> [arguments]
yar --help
yar --version
```

| Command   | What it does                                      |
| --------- | ------------------------------------------------- |
| `new`     | Create a project with a program and tests         |
| `check`   | Parse and type-check without generating LLVM IR or a binary |
| `emit-ir` | Print LLVM IR to stdout                           |
| `build`   | Compile to a native executable                    |
| `run`     | Compile and execute a temporary native executable |
| `test`    | Run test blocks and `_test.yar` test functions    |
| `init`    | Create a `yar.toml` manifest                      |
| `add`     | Add a dependency to `yar.toml`                    |
| `remove`  | Remove a dependency from `yar.toml`               |
| `fetch`   | Download dependencies from `yar.lock` to cache    |
| `lock`    | Regenerate `yar.lock` from `yar.toml`             |
| `update`  | Re-resolve dependencies and update `yar.lock`     |

Use `yar <command> --help` for command-specific usage. The form
`yar run [path] -- <arguments...>` forwards every argument after the required
`--` delimiter unchanged. The executed program remains responsible for its own
lifetime, and its numeric exit status becomes the `yar run` exit status.

## Testing

`test "name" { ... }` blocks work in every file of the entry package and are not
part of builds. `assert` reports the source and both values of a comparison. A
block with parameters is a property test with generated inputs.

Test functions are the second form. Test files end in `_test.yar`. `yar test` includes them only from the selected
entry package; imported packages and dependencies are compiled without their
test files. Every entry test-file function whose name starts with `test_` must
take exactly one `*testing.T` parameter, return non-errorable `void`, and have
no receiver or type parameters. Malformed declarations are diagnostics.

```
package main

import "std/testing"

fn add(a i32, b i32) i32 {
    return a + b
}

fn test_add(t *testing.T) void {
    testing.equal[i32](t, add(2, 3), 5)
    testing.equal[i32](t, add(-1, 1), 0)
}
```

```
$ yar test .
PASS: test_add

1 passed, 0 failed
```

The next run skips every test that passed and whose code did not change. `yar test --fresh` runs them all.

## Editor support

`yar lsp` is a language server. It gives an editor errors, hover text, go to definition, references, symbols, and
completion. See [Editor Support](docs/YAR.md#editor-support).

## Dependencies

Yar uses git-based dependency management with no central registry.

The optional `--manifest-path` prefix appears at most once before the command,
must name `yar.toml`, and explicitly selects a project without fallback. Relative
manifest paths are resolved from the invocation directory. For `check`,
`emit-ir`, `build`, `run`, and `test`, Yar otherwise selects the nearest
ancestor manifest from the named entry file or directory; a manifestless entry
uses its own directory as the project root. An explicitly selected root must
contain the entry.

Dependency commands discover from the invocation directory. `add`, `remove`,
`fetch`, `lock`, and `update` use the nearest ancestor manifest. If none exists,
`add` creates one in the invocation directory while the other commands fail.
`init` does not search ancestors: it creates a project in the invocation
directory. Explicit `init` and `add` may create an absent `yar.toml` in an
existing selected directory; every other explicitly selected command requires
the manifest to exist. A created manifest derives its package name from the
selected directory when that name is valid and otherwise uses `myproject`.
Invalid nearest candidates fail rather than falling back to a parent project.

The selected manifest's directory owns its sibling `yar.lock`, recovery state,
root package tree, and manifest-relative local dependency paths. Relative
manifest, source, and output arguments still use the invocation directory, and
`run` or `test` programs keep that working directory.

```bash
yar init                                        # create yar.toml
yar add http https://github.com/user/http.git --tag=v1.0.0
yar build .
```

Dependencies are declared as aliases in `yar.toml`:

```toml
[package]
name = "myapp"

[dependencies]
http = { git = "https://github.com/user/yar-http.git", tag = "v0.3.1" }
local_lib = { path = "../my-local-lib" }
```

The alias becomes the first import-path segment: `import "http"`. The `std`
segment is reserved for compiler-owned packages such as `std/net`; dependency
aliases cannot use it. `std/...` imports resolve only to the embedded standard
library. Other imports resolve within the importing source's origin, checking
same-origin packages before aliases declared directly by that origin.

Compiler package identity is `PackageId = (source origin, source-relative
subpath)`, not the import text. Equal logical paths from different origins
therefore remain distinct, and lowered symbols include origin-safe identity.
Distinct imports in one package cannot use the same final path segment as their
source qualifier.

`yar.lock` is an explicit `version = 1` graph. It pins exact commit SHAs and
content hashes and records each package's full alias/git/ref child edges.
Commit it to version control. Before compilation reads dependency caches, and
before `yar fetch` uses the cache or network, Yar requires the manifest roots
and lock graph to match exactly. Duplicate aliases or edges, missing nodes,
cycles, source/ref conflicts, and unreachable entries are rejected. Old or
unversioned lock files must be regenerated with `yar lock`; review that diff
because lock/update resolution can select a new commit for a moved tag or
branch. `yar fetch` retrieves an existing lock by its commit SHAs and does not
re-resolve those mutable refs. Valid cache entries are verified offline; a
missing SHA that the remote cannot provide fails without falling back to its
recorded ref. Run `yar lock` or `yar update` to make that version change
explicit.

Dependency metadata changes are published recoverably. `yar add` and
`yar remove` resolve the complete target graph before changing either file,
then commit the new `yar.toml` together with the new `yar.lock` or its deletion.
`yar lock` and `yar update` preserve the manifest bytes. Pre-commit failures and
prepared interrupted transactions restore the prior pair, and success output
appears only after commit and journal cleanup. Existing metadata-file
permissions are preserved. Verified dependency caches may be warmed during
resolution and are not rolled back with project metadata. Explicit selection
recovers only its fixed manifest directory and never falls back. Automatic
discovery also recognizes transaction state when the live manifest is absent;
it recovers that candidate and restarts its ancestor search before reading
metadata. Do not run another Yar CLI command against the same selected project
while dependency metadata publication or recovery is in progress, even from a
different invocation directory.

The compiler hash-verifies a selected cache tree before reading its manifest or
source, then verifies the manifest against the recorded child edges. A missing,
modified, or edge-divergent selected entry fails closed instead of falling back
to a same-named standard-library package. Unused dependency caches remain lazy.

Lock reachability does not grant import visibility: each importing origin must
declare the external aliases it uses. Existing source that imported a merely
reachable transitive alias must add a direct declaration to its own manifest.
Lock v1 still requires each alias to identify one source/ref tuple across the
complete graph, so owner-local reuse of the same alias for different targets
requires a future lock v2. There is no root override for conflicting
source/ref selections.

Local path dependencies remain live and unhashed and may be declared only in
the root manifest. Relative values are resolved from the manifest directory,
not the invocation directory. Their manifests may contribute git dependencies,
but may not declare another path dependency. A selected path alias must exist
and does not fall through to a same-named standard-library package. `yar update
<git-alias>` merges the replacement graph, preserves unrelated nodes needed by
other roots, refreshes compatible shared nodes, and prunes orphans; targeted
path updates require `yar lock`.

## Cross-compilation

Set `YAR_OS` and `YAR_ARCH` to build for a different platform:

```bash
YAR_OS=linux YAR_ARCH=amd64 yar build main.yar
YAR_OS=windows YAR_ARCH=amd64 yar build main.yar -o main.exe
YAR_OS=wasi YAR_ARCH=wasm yar build main.yar -o main.wasm
```

Supported targets:

| `YAR_OS`  | `YAR_ARCH` |
| --------- | ---------- |
| `darwin`  | `amd64`    |
| `darwin`  | `arm64`    |
| `linux`   | `amd64`    |
| `linux`   | `arm64`    |
| `windows` | `amd64`    |
| `wasi`    | `wasm`     |

Cross-compilation requires a `clang` that can target the requested platform
(appropriate sysroot and system libraries) and a matching runtime bundle. For
example, `YAR_RUNTIME_BUNDLE=/opt/yar-runtime` selects one validated bundle.
`yar run` and `yar test` only support the host platform.
The Windows target and release compiler use `x86_64-pc-windows-gnu`. Host ABIs
outside the exact supported little-endian Darwin and GNU triples are rejected
rather than treated as bundle-compatible.

The WebAssembly target needs `wasm-ld` on `PATH`. Releases do not contain its
runtime bundle yet. Build it from a source checkout, then select it:

```bash
rustup target add wasm32-wasip1
./scripts/build-release-runtime.sh wasm32-wasip1
export YAR_RUNTIME_BUNDLE=$PWD/dist/runtime/wasm32-wasip1
```

A WebAssembly program has no threads, sockets, child processes, or file locks, so
`std/sql` opens only `:memory:` there. Its tasks run
one after the other, and a program that must switch between started tasks stops
with a runtime failure.

## Documentation

- [The Yar Code](docs/language/the-yar-code.md) -- how to write Yar programs
- [Language reference](docs/YAR.md) -- what the compiler implements today
- [Language design docs](docs/language/README.md) -- proposal registry, decisions,
  roadmap, and process
- [Context docs](docs/context/) -- architecture, runtime, and compiler internals

## Development

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./scripts/verify-rust-testdata.sh
./scripts/verify-rust-testdata-run.sh
```

CI runs those gates on pull requests and pushes to `main`, with Linux and macOS
coverage for the native `clang` build boundary, the Rust workspace, and Rust
CLI native builds plus successful fixture execution for every checked-in
`testdata/**/main.yar` fixture that is expected to exit successfully. Targeted
Windows jobs exercise subprocess Job Object lifecycle plus native GNU
taskgroup, channel, and memory-check behavior. Release packaging is
validated with a GoReleaser snapshot dry run; each artifact carries exactly one
target-keyed runtime bundle.

Version tags matching `v*` publish GitHub Release assets through GoReleaser.
Manual release workflow runs are snapshot-only and do not publish.

```text
crates/
  yar-cli/        Rust 2024 CLI entry point
  yar-compiler/   Rust 2024 compiler crate
  yar-process-control/ Shared subprocess deadlines and containment
  yar-runtime/    Rust 2024 runtime crate
stdlib/           Embedded standard library (Yar source)
testdata/         Representative sample programs
docs/             Language and design documentation
```

## License

[MIT](LICENSE)
