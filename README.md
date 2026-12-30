# Yar

![A brass coin with a pirate skull and the words "The Yar Code"](assets/yar-banner.jpg)

Yar is a small compiled language for servers and command-line tools. It has no
garbage collector and no exceptions. Tests, HTTP, JSON, and an SQL database come
with it.

This is a complete JSON API with a database and a test:

```
package main

import "std/http"
import "std/json"
import "std/net"
import "std/sql"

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

fn main() !i32 {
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

test "a created todo can be found" {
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

`yar build` turns it into one native executable of about 1 MB.

## Install

You need `clang`, which links your programs. On macOS, run
`xcode-select --install`. On Debian or Ubuntu, run `sudo apt install clang`.

Then download Yar. This is for a Mac with Apple silicon:

```bash
mkdir -p ~/.yar
curl -fsSL https://github.com/yarlson/yar/releases/download/v0.1.1/yar_0.1.1_darwin_arm64.tar.gz | tar xz -C ~/.yar
export PATH="$HOME/.yar:$PATH"
```

For another platform, replace `darwin_arm64` with `darwin_amd64`, `linux_amd64`,
or `linux_arm64`. For Windows, or to build from source, see
[Install](docs/cli.md#install).

Make a project:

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

Then open your coding agent in `hello` and say what you want.

## Your agent writes it

No model learned Yar in its training, so Yar teaches it. The docs are inside the
`yar` program, and always fit the version that you installed:

```bash
yar docs                              # a guide, with the mistakes that agents make
yar docs errors ownership std/http    # the reference for these topics
```

> [!NOTE]
> `yar docs` and the files for agents are newer than version 0.1.1. Until the next
> release, [build from source](docs/cli.md#install), or let your agent read
> [`llms.txt`](docs/llms.txt).

`yar new` adds an `AGENTS.md` and a skill that send your agent there first. They
work with Claude Code, Codex, and other agents. For a project that you already
have, see [Agents](docs/cli.md#agents).

The language helps too. The compiler rejects an ignored error, a use after a move,
and a forgotten case, and its messages say what to write instead. `yar check` takes
milliseconds, so an agent can run it after each change.

## What is different

### You cannot ignore an error

A function that can fail returns `!T`. The caller passes the error on with `?` or
handles it with `or`. Anything else does not compile.

```
import "std/fs"

fn size_of(path str) !i32 {
    text := fs.read_file(path)?
    return len(text)
}

fn main() i32 {
    size := size_of("notes.txt") or |err| {
        print("cannot read: ${err}\n")
        return 1
    }
    print("${size} bytes\n")
    return 0
}
```

### Memory is safe without a garbage collector

Every value has one owner and is freed when the owner ends. You write no `free`
and no lifetimes. The compiler rejects a use after a move:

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

### Tests find the input that breaks your code

A test with parameters runs against generated values. This function forgets the
last page:

```
fn page_count(rows i32) i32 {
    return rows / 25
}

test "every row has a page" (seed i32) {
    rows := seed % 1000
    assert page_count(rows) * 25 >= rows
}
```

`yar test` finds that out, and then looks for the smallest input that shows it:

```text
FAIL: every row has a page
    failed on case 1, shrunk to:
      seed = 1
    main.yar:9: assertion failed: page_count(rows) * 25 >= rows
      left:  0
      right: 1
```

### Functions say what they need

A function that reads files says so. A test gives it files in memory, without a
mock library:

```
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
        fs.Files.write_file("name.txt", "Ada")?
        assert greeting() == "hello, Ada"
    }
}
```

The clock works the same way, so a test of a one-hour timeout takes no time.

### Tasks do not leak

`race` returns the first result, cancels the other tasks, and waits until they
stop. No task outlives the block that started it.

```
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
    print("${winner} won\n")   // replica won
    return 0
}
```

## Developer experience

**Nothing to set up.** `yar new` gives you a project with a program and tests.
There is no build file to write and no test library to choose.

**Errors say what to do.** These are real messages:

```text
main.yar:10:5: match on "main.Status" is not exhaustive; missing main.Status.Late
main.yar:10:5: function "wait" needs service "time.Clock"; add it to needs or bind it with provide
main.yar:3:8: standard library package "strings" must be imported as "std/strings"
```

**A short wait.** On an Apple silicon Mac, `yar check` takes about 10 ms for the
program from `yar new`, and about 0.1 s for the API at the top of this page. A
full optimized build of that API takes about 3 s, because it includes the
database and TLS.

**Tests run only when they must.** `yar test` skips a test that passed when no code
that it can reach has changed:

```console
$ yar test
PASS: greets by name (cached)
PASS: keeps every name intact (cached)

2 passed, 0 failed
```

**Your editor knows Yar:**

| Tool | What you get |
| --- | --- |
| `yar lsp` | Errors while you type, hover text, definitions, references, and completion, in any editor with language server support. It is part of `yar`. |
| [JetBrains plugin](https://github.com/yarlson/yar-jetbrains) | Highlighting, completion, navigation, rename, formatting, and run buttons for IntelliJ IDEA. |
| [Tree-sitter grammar](https://github.com/yarlson/tree-sitter-yar) | Highlighting, folding, and indentation for Neovim, and a parser for other tools. |

See [Editors](docs/cli.md#editors) for the setup. The JetBrains plugin is not in
the Marketplace yet, so you build it from source.

## What comes with it

- **A standard library** with HTTP, TLS, JSON, SQL, files, processes, time, and
  command-line parsing. It is written in Yar.
- **One tool**, `yar`, that creates, builds, runs, and tests projects, and manages
  Git dependencies with a lock file.
- **Six platforms:** macOS and Linux on amd64 and arm64, Windows on amd64, and
  WebAssembly.

## Status

Yar is young. Expect changes that break your programs before version 1.0. Know
these limits before you start:

- There are no floating-point numbers yet.
- No expert has audited the TLS and cryptography code. Do not trust it with data
  that matters.
- TLS does not work on Windows.
- WebAssembly has no threads or sockets, and you must build its runtime from
  source.

## Documentation

These pages are written for coding agents first. `yar docs` prints the same text.

- [The guide](docs/llms.txt): what an agent must know before it writes Yar
- [The language](docs/YAR.md)
- [The standard library](docs/stdlib.md)
- [The yar tool](docs/cli.md): install, commands, dependencies, other platforms
- [The Yar Code](docs/language/the-yar-code.md): how to write good Yar
- [Examples](examples/)

## Contributing

The compiler and the runtime are written in Rust, and the standard library in Yar.
Start with the [development workflow](docs/agents/development-workflow.md) and
the [architecture notes](docs/context/summary.md). Before you send a change, run:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./scripts/verify-rust-testdata.sh
./scripts/verify-rust-testdata-run.sh
```

New language features start as a [proposal](docs/language/README.md).

## License

[MIT](LICENSE)
