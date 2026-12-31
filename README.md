# Yar

![A brass coin with a pirate skull and the words "The Yar Code"](assets/yar-banner.jpg)

Yar is a compiled language for servers and command-line tools. It uses ownership
instead of a garbage collector and returns errors as values. The standard library
includes HTTP, TLS, JSON, and an SQL database.

```
package main

import "std/fs"
import "std/http"
import "std/json"
import "std/net"
import "std/sql"
import "std/time"

error NotFound

@derive(json)
@derive(sql)
struct Todo {
    id i64
    title str
    done bool
}

@derive(http)
@status(404, error.NotFound)
interface Todos {
    @get("/todos/{id}")
    find(id i64) !Todo

    @post("/todos")
    create(title str) !Todo
}

struct Store {
    db sql.Database
}

fn (s *Store) find(id i64) !Todo {
    rows := s.db.query("select * from todos where id = ?", []sql.Value{sql.integer(id)})?
    if len(rows) == 0 {
        return error.NotFound
    }
    return todo_from_row(rows[0])
}

fn (s *Store) create(title str) !Todo {
    return todo_from_row(s.db.query_one(
        "insert into todos (title) values (?) returning *",
        []sql.Value{sql.text(title)},
    )?)
}

fn open_store(path str) !*Store {
    db := sql.open(path)?
    db.script("create table if not exists todos (id integer primary key, title text not null, done boolean not null default false)")?
    return &Store{db: db}
}

fn main() !i32 needs { fs.Write, net.Listen, time.Clock } {
    var todos Todos = open_store("todos.db")?
    server := http.listen(net.Addr{host: "127.0.0.1", port: 8080}, http.default_limits())?
    for {
        connection := server.accept()?
        connection.serve(fn(request http.Request) !http.Response {
            return todos_serve(todos, request)
        }) or |err| {
            print("request failed: ${err}\n")
        }
    }
    return 0
}

test "a created todo can be found" needs { fs.Write, time.Clock } {
    store := open_store(":memory:")?
    todo := store.create("ship it")?
    assert store.find(todo.id)?.title == "ship it"
}
```

```console
$ curl -X POST 'http://127.0.0.1:8080/todos?title=ship+it'
{"id":1,"title":"ship it","done":false}
$ curl http://127.0.0.1:8080/todos/9
{"error":"NotFound"}
```

`yar build` compiles this program to a native executable of about 1 MB.

## Install

Yar requires `clang` for linking. It comes with the Xcode command line tools on macOS
(`xcode-select --install`) and with the `clang` package on Debian and Ubuntu.

```bash
mkdir -p ~/.yar
curl -fsSL https://github.com/yarlson/yar/releases/download/v0.1.8/yar_0.1.8_darwin_arm64.tar.gz | tar xz -C ~/.yar
export PATH="$HOME/.yar:$PATH"
```

Releases are also available for `darwin_amd64`, `linux_amd64`, and `linux_arm64`. See
[Install](docs/cli.md#install) for Windows and for building from source.

```console
$ yar new hello
$ cd hello
$ yar run
hello, world
$ yar test
PASS: greets by name
PASS: keeps every name intact

2 passed, 0 failed
```

## Language

### Errors

A function that can fail returns `!T`. Callers propagate the error with `?` or handle it
with `or`, and ignoring it is a compile error.

```
import "std/fs"

fn size_of(path str) !i32 {
    text := fs.Read.read_file(path)?
    return len(text)
}

fn main() i32 needs { fs.Read } {
    size := size_of("notes.txt") or |err| {
        print("cannot read: ${err}\n")
        return 1
    }
    print("${size} bytes\n")
    return 0
}
```

### Ownership

Each value has a single owner and is freed when that owner goes out of scope. Function
parameters borrow by default, and `move` transfers ownership. There are no lifetime
annotations.

```
struct Team {
    members []str
}

fn new_team(move members []str) Team {
    return Team{members: members}
}

fn main() i32 {
    names := []str{"Ada", "Grace"}
    team := new_team(names)
    print("${len(team.members)} of ${len(names)}\n")   // error: "names" was moved
    return 0
}
```

```text
main.yar:14:42: "names" was moved on line 13; use clone to keep it
```

### Property tests

A test with parameters runs against 200 generated inputs. When one fails, Yar shrinks it
to a minimal case before reporting it. Here, `page_count` drops the last partial page:

```
fn page_count(rows i32) i32 {
    return rows / 25
}

test "every row has a page" (seed i32) {
    rows := seed % 1000
    assert page_count(rows) * 25 >= rows
}
```

```text
FAIL: every row has a page
    failed on case 1, shrunk to:
      seed = 1
    main.yar:9: assertion failed: page_count(rows) * 25 >= rows
      left:  0
      right: 1
```

### Services

Code reaches files, the network, the clock, other programs, and the environment only
through services, and a public function lists the ones it uses in `needs`. The signature is
therefore a contract that the compiler checks: `greeting` below can read files, but it
cannot change them or open a connection, and neither can anything that it calls. Private
functions don't need the list, because the compiler works it out.

`main` receives the real services that it lists, so its signature shows everything the
program can reach, including through its dependencies. Tests replace a service with
`provide`, for example with an in-memory file system or a simulated clock.

```
import "std/fs"

fn load(path str) str {                    // the compiler works out fs.Read
    text := fs.Read.read_file(path) or |err| {
        return "stranger"
    }
    return text
}

pub fn greeting() str needs { fs.Read } {
    return "hello, ${load("name.txt")}"
}

fn main() i32 needs { fs.Read } {          // main gets the real files
    print("${greeting()}\n")
    return 0
}

test "greets by name" {
    files := fs.memory()
    provide { fs.Read = files, fs.Write = files } {
        fs.Write.write_file("name.txt", "Ada")?
        assert greeting() == "hello, Ada"
    }
}
```

### Concurrency

Every task has an owner and cannot outlive it. A `taskgroup` collects the result of every
task, while a `race` returns the first one and cancels the remaining tasks. Elsewhere,
`t := spawn poll()` starts a background task that is canceled when `t` goes out of scope.

```
import "std/time"

error Timeout

fn fetch(name str, delay i64) !str {
    time.Clock.sleep(time.milliseconds(delay)?)?
    return name
}

fn limit(delay i64) !str {
    time.Clock.sleep(time.milliseconds(delay)?)?
    return error.Timeout
}

fn main() !i32 needs { time.Clock } {
    winner := race !str {
        spawn fetch("primary", 5000)
        spawn fetch("replica", 10)
        spawn limit(1000)
    }?
    print("${winner} won\n")   // replica won
    return 0
}
```

## Coding agents

Language models have no training data for Yar, so the documentation ships inside the
compiler. `yar docs` prints the reference for the installed version:

```bash
yar docs                              # a guide, with the mistakes that agents make
yar docs errors ownership std/http    # the reference for these topics
```

`yar new` also generates an `AGENTS.md` and a skill for Claude Code and Codex that direct
the agent to `yar docs`. See [Agents](docs/cli.md#agents) for adding them to an existing
project.

## Tooling

`yar check` reports errors without building and takes about 10 ms on a new project.
`yar test` caches passing tests and reruns only those affected by a change:

```console
$ yar test
PASS: greets by name (cached)
PASS: keeps every name intact (cached)

2 passed, 0 failed
```

Editor support:

| Tool | Features |
| --- | --- |
| `yar lsp` | Diagnostics, hover, go to definition, references, and completion for any LSP client. Included with Yar. |
| [JetBrains plugin](https://github.com/yarlson/yar-jetbrains) | Highlighting, completion, navigation, rename, formatting, and run configurations for IntelliJ IDEA. Must be built from source. |
| [Tree-sitter grammar](https://github.com/yarlson/tree-sitter-yar) | Highlighting, folding, and indentation for Neovim. |

See [Editors](docs/cli.md#editors) for setup.

## Status

Yar is pre-1.0, and releases may contain breaking changes. It targets macOS and Linux on
amd64 and arm64, Windows on amd64, and WebAssembly.

Known limitations:

- There are no floating-point types.
- The TLS and cryptography code has not been audited. Do not use it to protect sensitive
  data.
- TLS is not supported on Windows.
- WebAssembly has no threads or sockets, and its runtime must be built from source.

## Documentation

- [Language reference](docs/YAR.md)
- [Standard library](docs/stdlib.md)
- [Command-line tool](docs/cli.md)
- [Style guide](docs/language/the-yar-code.md)
- [Guide for coding agents](docs/llms.txt)
- [Examples](examples/)

## Contributing

The compiler and runtime are written in Rust, and the standard library is written in Yar.
See the [development workflow](docs/agents/development-workflow.md) and the
[architecture notes](docs/context/summary.md). Language changes start as a
[proposal](docs/language/README.md).

Run the full checks before submitting a change:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./scripts/verify-rust-testdata.sh
./scripts/verify-rust-testdata-run.sh
```

## License

[MIT](LICENSE)
