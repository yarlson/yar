# Yar

![A brass coin with a pirate skull and the words "The Yar Code"](assets/yar-banner.jpg)

Yar is a small compiled language for writing servers and command-line tools. It
manages memory through ownership instead of a garbage collector, treats errors as
ordinary values, and comes with HTTP, JSON, an SQL database, and a test runner, so
most programs don't need any dependencies.

Here's a complete JSON API, with its database and a test:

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

`yar build` compiles all of that into a single native executable of about 1 MB.

## Install

Yar uses `clang` to link programs, so install that first if you don't have it:
`xcode-select --install` on macOS, or `sudo apt install clang` on Debian and Ubuntu.

Then download Yar itself. On a Mac with Apple silicon:

```bash
mkdir -p ~/.yar
curl -fsSL https://github.com/yarlson/yar/releases/download/v0.1.2/yar_0.1.2_darwin_arm64.tar.gz | tar xz -C ~/.yar
export PATH="$HOME/.yar:$PATH"
```

On other machines, replace `darwin_arm64` with `darwin_amd64`, `linux_amd64`, or
`linux_arm64`. The [install guide](docs/cli.md#install) covers Windows and building
from source.

Now you can create a project:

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

From there, open the project in your coding agent and tell it what to build.

## Working with coding agents

Yar is too new for any model to have learned it, and an agent that guesses will write
something close to Go that doesn't compile. To fix that, the `yar` program carries its
own documentation, written for agents and always matching the version you have
installed:

```bash
yar docs                              # a guide, with the mistakes that agents make
yar docs errors ownership std/http    # the reference for these topics
```

Projects made with `yar new` include an `AGENTS.md` and a skill that tell the agent to
start there, so with Claude Code or Codex there's nothing for you to set up. If you
already have a project, [this section](docs/cli.md#agents) shows how to add them.

Agents also get a lot out of the compiler. `yar check` finishes in milliseconds, so
they can run it after every edit, and most error messages include the fix:

```text
main.yar:10:5: match on "main.Status" is not exhaustive; missing main.Status.Late
main.yar:10:5: function "wait" needs service "time.Clock"; add it to needs or bind it with provide
main.yar:3:8: standard library package "strings" must be imported as "std/strings"
```

## What makes it different

### Errors can't be ignored

A function that can fail returns `!T`, and the caller has to do something about it:
either pass the error up with `?` or handle it on the spot with `or`. If you forget,
the program doesn't compile.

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

### Memory safety without a garbage collector

Every value has one owner and is freed when that owner goes away, so there's no `free`
to call and no garbage collector running in the background. If you've used Rust, the
idea is the same, but there are no lifetimes to annotate. When you use a value after
giving it away, the compiler tells you where it went:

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

### Tests that look for bugs

If a test takes parameters, Yar runs it with 200 sets of generated values. The function
below forgets the last, partly filled page:

```
fn page_count(rows i32) i32 {
    return rows / 25
}

test "every row has a page" (seed i32) {
    rows := seed % 1000
    assert page_count(rows) * 25 >= rows
}
```

`yar test` catches it, then narrows the failure down to the smallest input it can find:

```text
FAIL: every row has a page
    failed on case 1, shrunk to:
      seed = 1
    main.yar:9: assertion failed: page_count(rows) * 25 >= rows
      left:  0
      right: 1
```

### Swapping out files and time in tests

A function that touches the disk says so with `needs`, and whoever calls it decides
what it gets. The program below uses the real disk, while its test uses one that lives
in memory, with no mocking library involved:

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

The clock works the same way, which means you can test a one-hour timeout without
waiting an hour.

### Concurrency that cleans up after itself

`race` runs several tasks and returns whichever result comes first. It cancels the
others and waits for them to stop before moving on, so you never end up with a
forgotten task still running in the background.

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

## Day-to-day use

`yar new` gives you a working program with tests, and there's no build file to write.
On an Apple silicon Mac, checking that program takes about 10 ms, and checking the API
at the top of this page takes about 0.1 s. A full optimized build of the API takes
about 3 s, mostly because it pulls in the database and TLS.

`yar test` remembers what passed and only reruns a test when the code behind it has
changed:

```console
$ yar test
PASS: greets by name (cached)
PASS: keeps every name intact (cached)

2 passed, 0 failed
```

For editors, there are three pieces:

| Tool | What it gives you |
| --- | --- |
| `yar lsp` | A language server, built into `yar`, with live errors, hover text, go to definition, references, and completion. It works in any editor that supports LSP. |
| [JetBrains plugin](https://github.com/yarlson/yar-jetbrains) | Highlighting, completion, navigation, rename, formatting, and run buttons in IntelliJ IDEA. It isn't in the Marketplace yet, so you have to build it from source. |
| [Tree-sitter grammar](https://github.com/yarlson/tree-sitter-yar) | Highlighting, folding, and indentation in Neovim. |

Setup instructions are in the [editor guide](docs/cli.md#editors).

## What's included

The standard library is written in Yar and covers HTTP, TLS, JSON, SQL, files,
processes, time, and command-line parsing. The `yar` command does everything else:
creating projects, building, running, testing, and managing Git dependencies with a
lock file.

It runs on macOS and Linux (amd64 and arm64) and on Windows (amd64), and it can also
compile to WebAssembly.

## Status

Yar is young, and until 1.0 you should expect updates to break your code now and then.
There are also a few gaps to know about:

- There are no floating-point numbers yet.
- The TLS and cryptography code hasn't been audited by an expert, so don't rely on it
  to protect anything important.
- TLS doesn't work on Windows.
- WebAssembly builds have no threads or sockets, and you need to build the runtime for
  them from source.

## Documentation

The reference pages are written with coding agents in mind, and `yar docs` prints the
same text, but they're perfectly readable for people too.

- [The guide](docs/llms.txt), which is what an agent should read first
- [The language](docs/YAR.md)
- [The standard library](docs/stdlib.md)
- [The `yar` command](docs/cli.md), including dependencies and cross-compiling
- [The Yar Code](docs/language/the-yar-code.md), on writing good Yar
- [Examples](examples/)

## Contributing

The compiler and runtime are written in Rust, and the standard library in Yar. The
[development workflow](docs/agents/development-workflow.md) and the
[architecture notes](docs/context/summary.md) are the best places to start, and new
language features begin as a [proposal](docs/language/README.md). Before you send a
change, please run:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./scripts/verify-rust-testdata.sh
./scripts/verify-rust-testdata-run.sh
```

## License

[MIT](LICENSE)
