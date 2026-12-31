# The Yar language

This is the reference for the language as currently implemented. Where it disagrees with
the compiler, the compiler is correct and this page has a bug.

- Before you write code, read the guide: run `yar docs`, or open
  [`llms.txt`](llms.txt). It has the mistakes to avoid.
- `yar docs <topic>` prints one section of this page, such as `yar docs errors`.
- For packages such as `std/http`, read [The standard library](stdlib.md).
- For commands, dependencies, and editors, read [The yar tool](cli.md).
- For how to write good Yar, read [The Yar Code](language/the-yar-code.md).

## Contents

- [Programs and packages](#programs-and-packages)
- [Variables](#variables)
- [Basic types](#basic-types)
- [Operators](#operators)
- [Control flow](#control-flow)
- [Functions](#functions)
- [Structs](#structs)
- [Enums and match](#enums-and-match)
- [Interfaces](#interfaces)
- [Arrays, slices, and maps](#arrays-slices-and-maps)
- [Errors](#errors)
- [Ownership](#ownership)
- [Pointers](#pointers)
- [Generics](#generics)
- [Services](#services)
- [Concurrency](#concurrency)
- [Derives](#derives)
- [Tests](#tests)
- [Builtin functions](#builtin-functions)
- [When a program stops](#when-a-program-stops)
- [What Yar does not have](#what-yar-does-not-have)

## Programs and packages

```
package main

import "std/strings"

// Execution starts here.
fn main() i32 {
    print(strings.to_upper("hello") + "\n")
    return 0
}
```

A package is a directory whose `.yar` files all start with the same `package` line and
share their declarations. A program is a package named `main` that has a function `main`
returning `i32` or `!i32`, and the number it returns becomes the exit status.

At the top level, a file has imports first and then `struct`, `interface`,
`enum`, `error`, `fn`, and `test` declarations, in any order.

**Imports.** The last part of the path is the name of the package, and you always write
it in front of what you use, as in `strings.to_upper`. There are no import aliases, so
one package can't import two paths that end with the same name. Yar looks for a path in
this order:

1. `std/...` is the standard library. Nothing can replace it.
2. A directory of the same project.
3. A dependency in the `yar.toml` of that project. See
   [Dependencies](cli.md#projects-and-dependencies).

**Visibility.** A declaration is private to its package unless it starts with
`pub`. A `pub` declaration can't expose a private type through its public fields,
parameters, or results.

**Comments** start with `//` and end with the line.

**Lines.** A statement ends with its line. A line that starts with `(`, `[`, or
`*` starts a new statement, so put a `*` that multiplies at the end of the line
before.

## Variables

```
fn main() i32 {
    count := 1              // type from the value
    var total i64 = 0       // type written out
    var name str            // zero value
    count += 1
    print("${count} ${total} ${name}\n")
    return 0
}
```

A variable lives until the end of its block. If an inner block declares the same name
again, that creates a new variable and leaves the outer one alone.

`var name T` without a value gives the zero value:

| Type | Zero value |
| --- | --- |
| `bool`, `i32`, `i64`, `str` | `false`, `0`, `0`, `""` |
| `*T` | `nil` |
| `[]T` | an empty slice |
| interface | a nil interface; a method call on it stops the program |
| `chan[T]` | a closed channel |
| `task` | no task |
| array, struct | the zero value of every part |

Maps, enums, function values, and errors have no zero value and must be initialized
explicitly, as must structs from other packages that have private fields. Fields of these
types cannot be omitted from a struct literal.

## Basic types

| Type | Values |
| --- | --- |
| `bool` | `true`, `false` |
| `i32`, `i64` | signed integers |
| `str` | a sequence of bytes, normally UTF-8 text |
| `error` | an error, see [Errors](#errors) |
| `void` | no result |
| `noreturn` | the result of a function that never returns |

**Integers.** A literal such as `42` or `0xff` takes the type that its context
needs. In `x := 42`, `x` is an `i32`, or an `i64` if the number does not fit. There is no
implicit conversion between `i32` and `i64`; use `conv.to_i64` and `conv.to_i32`
from [`std/conv`](stdlib.md#conv).

**Characters.** `'a'` is an `i32` with the Unicode code point. The escapes are
`\n`, `\t`, `\r`, `\0`, `\\`, and `\'`.

**Strings.** A string cannot be changed.

```
fn main() i32 {
    name := "Ada"
    print("hello, ${name}, ${len(name)} bytes\n")
    print(name[0:1] + "\n")         // "A"
    print(to_str(name[0]) + "\n")   // 65, the byte
    return 0
}
```

- `${...}` inserts an `i32`, `i64`, `bool`, `str`, or `error`. Write `\${` for the
  two characters themselves.
- `len(s)`, `s[i]`, and `s[i:j]` count bytes, not characters. Use
  [`std/utf8`](stdlib.md#utf8) to read characters.
- `+` joins two strings, and `==` compares bytes.
- The escapes are `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, and `\$`.

## Operators

From the strongest to the weakest:

| Operators | Meaning |
| --- | --- |
| `-x` `!x` `&x` `*x` | negate, not, address of, value of |
| `*` `/` `%` `&` `<<` `>>` `>>>` | multiply, divide, remainder, bit and, shifts |
| `+` `-` `\|` `^` | add, subtract, bit or, bit exclusive or |
| `<` `<=` `>` `>=` | order |
| `==` `!=` | equality |
| `&&` | and |
| `\|\|` | or |

- Both sides must have the same type.
- `<`, `<=`, `>`, and `>=` compare only integers. To put strings in order, use
  [`std/sort`](stdlib.md#sort).
- `==` and `!=` compare integers, `bool`, `str`, `error`, pointers, channels, and
  enums in which no case has fields. They do not compare structs, slices, or maps.
- `+`, `-`, and `*` wrap around when a result does not fit. Division by zero, and
  the smallest number divided by `-1`, stop the program.
- `>>` keeps the sign, and `>>>` fills with zeros. A shift by a negative count, or
  by the width of the type or more, stops the program.
- `&&` and `||` evaluate the right side only when they need it.
- Every binary arithmetic and bit operator has an assignment form, such as `+=`
  and `<<=`. It does not work on a map entry, because a lookup can fail.

## Control flow

```
fn main() i32 {
    for i := 0; i < 3; i += 1 {
        if i == 1 {
            continue
        } else if i == 2 {
            break
        }
        print("${i}\n")
    }

    left := 3
    for left > 0 {
        left -= 1
    }

    for {
        break
    }
    return 0
}
```

`for` is the only loop. It takes three clauses, a single condition, or nothing. Conditions
must be of type `bool`. To branch on an enum, use [`match`](#enums-and-match).

## Functions

```
fn add(a i32, b i32) i32 {
    return a + b
}

fn apply(value i32, change fn(i32) i32) i32 {
    return change(value)
}

fn main() i32 {
    base := 10
    shift := fn(value i32) i32 {
        return value + base
    }
    print("${apply(add(1, 2), shift)}\n")   // 13
    return 0
}
```

Parameter and result types are always explicit. A function returns at most one value; use
a struct to return several. There are no optional or variadic parameters.

**Function values.** You can use a function literal or the name of a function as a
value, with a type such as `fn(i32) i32` or `fn(str) !i32`. This doesn't work for generic
functions, methods, `main`, or functions that return `noreturn`.

**Closures.** A function literal captures outer variables by value at the moment it's
created. It can read them, but it can't assign to them or take their address.

**Methods** belong to a struct of the same package:

```
struct Counter {
    count i32
}

fn (c Counter) label() str {
    return "count ${c.count}"
}

fn (c *Counter) add(step i32) void {
    c.count += step
}

fn main() i32 {
    counter := &Counter{count: 1}
    counter.add(4)
    print((*counter).label() + "\n")   // count 5
    return 0
}
```

The receiver type must match exactly. There is no implicit conversion between `*Counter`
and `Counter`, which is why the example calls `(*counter).label()`. An exported method
starts with `pub fn (`.

## Structs

```
struct Point {
    x i32
    y i32
}

fn main() i32 {
    p := Point{x: 1, y: 2}
    p.x = 5
    origin := Point{}
    print("${p.x} ${origin.x}\n")
    return 0
}
```

A struct literal names its fields, and any field you leave out gets its zero value.

A field is private to its package unless it starts with `pub`. Other packages can use
only the `pub` fields, and if a struct has any private field, they can't write a literal
of it either, so give them a function that makes one:

```
pub struct User {
    id i32
    pub name str
}

pub fn new_user(id i32, name str) User {
    return User{id: id, name: name}
}
```

A struct can't contain itself directly, so a list or a tree needs a pointer:

```
struct Node {
    value i32
    next *Node
}
```

## Enums and match

An enum is a closed set of cases, and each case can carry its own fields.

```
enum Shape {
    Circle { radius i32 }
    Rect {
        w i32
        h i32
    }
    Empty
}

fn area(shape Shape) i32 {
    match shape {
    case Shape.Circle(c) {
        return c.radius * c.radius * 3
    }
    case Shape.Rect(r) {
        return r.w * r.h
    }
    case Shape.Empty {
        return 0
    }
    }
}

fn main() i32 {
    print("${area(Shape.Rect{w: 4, h: 5})}\n")   // 20
    print("${area(Shape.Circle(2))}\n")          // 12, one field needs no name
    return 0
}
```

- `match` is a statement. It must name every case, or end with
  `else { ... }`. When you add a case to an enum, the compiler shows every
  `match` that needs it.
- `case Shape.Circle(_)` ignores the fields.
- `==` and `!=` work only for an enum in which no case has fields.
- The fields of a case are always public. `pub` is not allowed there.
- Like a struct, an enum can contain itself only through a pointer.

## Interfaces

An interface lists methods, and any type that has all of them with the same signatures
satisfies it without an explicit declaration.

```
import "std/stdio"

interface Writer {
    write(text str) !void
}

struct Console {
    prefix str
    out stdio.Out
}

fn (c Console) write(text str) !void {
    return c.out.write(c.prefix + text + "\n")
}

fn greet(out Writer) !void {
    return out.write("hello")
}

fn main() !i32 needs { stdio.Out } {
    greet(Console{prefix: "> ", out: clone(stdio.Out)})?
    return 0
}
```

The receiver matters here: if `write` had the receiver `*Console`, then `*Console` would
satisfy `Writer` but `Console` wouldn't. Interface values can't be compared, `nil` is not
an interface value, and an interface can't be generic.

## Arrays, slices, and maps

An **array** `[N]T` has a fixed size, a **slice** `[]T` can grow, and a **map**
`map[K]V` finds values by key.

```
fn main() !i32 {
    days := [3]i32{31, 28, 31}
    print("${days[1]}\n")

    names := []str{"Ada"}
    names = append(names, "Grace")
    first := names[0:1]
    print("${len(names)} ${first[0]}\n")

    ages := map[str]i32{"Ada": 36}
    ages["Grace"] = 85
    if has(ages, "Ada") {
        print("${ages["Ada"]?}\n")
    }
    missing := ages["Alan"] or |err| {
        print("${err}\n")               // error.MissingKey
        return 0
    }
    return missing
}
```

**Arrays and slices**

- An index outside the range stops the program.
- `append` takes the slice and returns it with the new element, so assign the
  result to the same variable.
- `s[i:j]`, `s[i:]`, and `s[:j]` give a [view](#views) of the same elements. To
  grow a view, copy it first: `append(clone(view), x)`.

**Maps**

- A key is a `bool`, `i32`, `i64`, or `str`.
- A lookup returns `!V`, because the key can be absent. The error is
  `error.MissingKey`.
- `has(m, key)` checks for a key, `delete(m, key)` removes it, `len(m)` counts the
  entries, and `keys(m)` returns all keys in no fixed order.

## Errors

Errors are ordinary values. There are no exceptions, so every early exit from a function
is visible in its code.

```
error DivideByZero

fn divide(a i32, b i32) !i32 {
    if b == 0 {
        return error.DivideByZero
    }
    return a / b
}

fn half_of_ratio(a i32, b i32) !i32 {
    ratio := divide(a, b)?          // on an error, return it
    return ratio / 2
}

fn main() i32 {
    result := half_of_ratio(10, 0) or |err| {
        if err == error.DivideByZero {
            print("cannot divide by zero\n")
        }
        return 1
    }
    print("${result}\n")
    return 0
}
```

**Declare** an error with `error Name`, and refer to it in the same package as
`error.Name`. Other packages can use an error declared with `pub error Name` as
`yourpackage.Name`. Errors with the same name from different packages are distinct. Two
errors are predeclared in every package: `error.MissingKey`, which
comes from maps, and `error.Closed`, which comes from channels, files, and connections.

**Return** an error from a function whose result is `!T` or `error`. `!T` means either a
`T` or an error, and `!void` means either nothing or an error, so in a `!void` function a
bare `return` means success.

**Handle** a call that can fail in one of these three ways. Ignoring the error is a
compile error.

| Form | Meaning |
| --- | --- |
| `f()?` | On an error, return it from this function. |
| `f() or \|err\| { ... }` | On an error, run the block. |
| `return f()` | Give the caller whatever `f` returns. |

If the call returns a value, the `or` block must end with `return`, `break`, `continue`,
or a call to a `noreturn` function such as `panic`.

`${err}` and `to_str(err)` give you text such as `error.DivideByZero`. If an error leaves
`main`, the program prints `unhandled error: DivideByZero` and exits with status 1.

## Ownership

Yar has no garbage collector and no manual `free`. Every value has one owner and is freed
when that owner goes out of scope. The compiler rejects any program that could use freed
memory.

### Copy or move

| Types | On assignment |
| --- | --- |
| `bool`, `i32`, `i64`, `error` | copied |
| `str`, `chan[T]` | shared; the last owner frees the data |
| slices, maps, pointers, interfaces, function values, tasks | moved |
| arrays, structs, enums | moved if any part moves, and otherwise copied |

```
fn main() i32 {
    names := []str{"Ada"}
    team := names               // the slice moves to team
    print("${len(team)}\n")
    print("${len(names)}\n")    // error: "names" was moved
    return 0
}
```

`clone(value)` makes an independent copy of any value: `team := clone(names)`.

### Parameters

A parameter borrows its value. The function can read it, and can change what a slice,
map, or pointer refers to, but the value still belongs to the caller. If the function
needs to keep the value, mark the parameter with `move`, and it takes ownership.

```
struct Team {
    members []str
}

fn total(values []i32) i32 {               // borrows
    sum := 0
    for i := 0; i < len(values); i += 1 {
        sum += values[i]
    }
    return sum
}

fn new_team(move members []str) Team {     // takes
    return Team{members: members}
}
```

- The caller owns every result. To return something borrowed, return
  `clone(value)`, or take the parameter with `move`.
- A function cannot assign to a borrowed parameter that moves, or change a field
  of a struct that it borrows by value. Pass a pointer for that.
- A receiver can also take its value: `fn (move t Team) close() void`. Such a
  method cannot satisfy an interface.
- A method of an interface can have `move` parameters. The method that satisfies
  it must have the same ones.
- Function literals and function types always borrow.

### Views

A name bound to part of another value is a view. It does not own the value.

```
struct Team {
    members []str
}

fn main() i32 {
    team := Team{members: []str{"Ada", "Grace"}}
    first := team.members[0:1]                  // a view
    team.members = append(team.members, "Alan")
    print(first[0])                             // error: "first" views "team", which changed
    return 0
}
```

- A view is good until its owner changes, moves, or ends. Only a later use is an
  error, so the program above compiles without its last `print`.
- You cannot return a view, store it, send it, or capture it in a function that
  lives longer. Use `clone`.
- The name in a `match` case is a view too. A change to it changes the matched
  value. For an entry of a map, store a new value in the map instead.
- An assignment can use the value that it replaces, so
  `s.items = append(s.items, x)` and `m[k] = append(m[k]?, x)` work.
- One part of a call or an expression cannot change what another part uses. Store
  it in a variable first.

### When values are freed

A value is freed when an assignment replaces it or when its block ends, no matter whether
the block ends normally or through `return`, `break`, `continue`, or `?`.

If you set `YAR_MEMORY_CHECK=1` while running tests, the program stops on a leak or a
double free. This mode holds on to freed memory, so don't use it in production.

## Pointers

```
struct Counter {
    count i32
}

fn bump(counter *Counter) void {
    counter.count += 1          // the same as (*counter).count
}

fn new_counter() *Counter {
    counter := Counter{count: 0}
    return &counter             // counter moves to the heap
}

fn main() i32 {
    counter := new_counter()
    bump(counter)
    local := Counter{count: 5}
    bump(&local)
    print("${counter.count} ${local.count}\n")   // 1 6
    return 0
}
```

- `&x` lends `x` when it is an argument or the value of a local variable. When
  the pointer must own its target, as in a result or a field, `x` moves to the
  heap.
- `&T{...}` makes a new value on the heap.
- A pointer owns its target, so a list or a tree frees all its nodes. If two
  nodes must refer to the same third node, use indexes or keys.
- The use of a `nil` pointer stops the program.
- `nil` needs a known type: write `var next *Node = nil`, not `next := nil`.
- Pointers can be compared. There is no pointer arithmetic.

## Generics

```
struct Pair[A, B] {
    left A
    right B
}

fn last[T](values []T) T {
    return clone(values[len(values) - 1])
}

fn main() i32 {
    pair := Pair[str, i32]{left: "Ada", right: 36}
    print("${pair.left} ${last[i32]([]i32{1, 2, 3})}\n")
    return 0
}
```

Structs and functions can have type parameters. The compiler never infers type arguments,
so you always write them. There are no constraints either: the compiler makes a copy of
the code for each set of types and checks that copy, which means that generic code nobody
uses isn't fully checked.

Enums, interfaces, and methods can't have type parameters. If you want something like a
method for every `Pair[A, B]`, write a function instead.

## Services

Code reaches files, the network, the clock, other programs, the environment, random bytes,
and the output only through services. A signature lists them with `needs`, and the compiler
rejects a signature that leaves one out. A test replaces a service with `provide`.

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

| Service | What it reaches |
| --- | --- |
| [`fs.Read`](stdlib.md#fs), [`fs.Write`](stdlib.md#fs) | files: looking at them, and changing them |
| [`time.Clock`](stdlib.md#time) | the time, and sleeping |
| [`net.Connect`](stdlib.md#net), [`net.Listen`](stdlib.md#net) | other computers: outgoing and incoming connections |
| [`process.Run`](stdlib.md#process) | other programs |
| [`env.Read`](stdlib.md#env) | environment variables, arguments, and whether there is a terminal |
| [`stdio.Out`](stdlib.md#stdio) | standard output and standard error |
| [`crypto.Random`](stdlib.md#crypto) | random bytes |

**Who writes `needs`:**

- A `pub` function, `main`, and a test must list every service that they use, also
  through the functions that they call. The error shows the complete list and how the
  function gets there: `function "greeting" must declare needs { fs.Read }: greeting ->
  load -> fs.Read`.
- A private function can leave `needs` out, and the compiler works it out. If you write
  it, it must be complete.
- `main` and tests receive the real library services that they list. Nothing else can
  make one, so the list of `main` is the limit for the whole program. A test takes the
  list after its name and inputs: `test "reads" needs { fs.Read } { ... }`.
- Because they receive the real services, `main` and tests cannot be called.
- `print(x)` uses `stdio.Out`, so a `pub` function that prints lists it. `main` and tests
  always have it and don't list it.

**How to use a service:**

- A service is an interface, one of yours or one from the library. Its name is the
  value: `fs.Read.read_file("a")`.
- `provide { Service = value } { ... }` binds a service for a block and replaces an outer
  one. `main` and tests must bind your own interfaces this way.
- A method cannot use a service by name and cannot have `needs`. Give the struct a field
  for it, such as `clock time.Clock`, and fill it with `clone(time.Clock)`, or take the
  service as a parameter. In a method, `provide { time.Clock = s.clock } { ... }` lets
  you call functions that need it.
- A function value keeps the services that it uses, and its type does not show them. The
  same is true for a value such as an open file or a database. So a function can reach
  what its `needs` lists and what its caller hands to it.
- A task gets a copy of each service. This needs an interface whose types hold only plain
  values, channels, and other such services. All library services do.
- An exported function can need only exported interfaces.

`needs` says what code can reach, not that its result is correct. A function without it
can still run forever, use all memory, or stop the program.

## Concurrency

### Taskgroups

A `taskgroup` starts tasks, waits for all of them to finish, and returns their results in
spawn order.

```
fn square(value i32) i32 {
    return value * value
}

fn main() i32 {
    values := taskgroup []i32 {
        for i := 1; i <= 3; i += 1 {
            spawn square(i)
        }
    }
    print("${values[0]} ${values[1]} ${values[2]}\n")   // 1 4 9
    return 0
}
```

- Each task is a thread of the operating system and starts immediately.
- The result type is a slice of what each task returns. Use `[]void` for tasks
  without a result, and `[]!T` for tasks that can fail. Handle each `!T` after
  the group.
- `spawn` takes a call of a named function, or a function literal that you call
  on the spot: `spawn fn() void { ... }()`. Use a literal for methods, services, and
  builtin functions.
- A task owns its arguments and captures, so two tasks never share a slice, map,
  or pointer. Use `clone` to give each task a copy.
- Function values and `fs.File` cannot enter a task. An interface can, if all its
  types hold only plain values, channels, and other such interfaces.
- In the group itself, you cannot use `return`, `?`, or a `break` out of the
  group, because it must wait for its tasks.

### Race

A `race` returns the result of the first task to finish and cancels the rest.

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
    print("${winner} won\n")
    return 0
}
```

- The first task wins, also when it finishes with an error.
- `race` waits until the canceled tasks stop, so no task outlives it.
- In a canceled task, a sleep returns `time.Canceled`, an operation on a channel or
  a connection returns `error.Closed`, and a child process is stopped. The tasks
  that it started are canceled too. A task that only computes runs to its end.
- The type is that of one task, and cannot be `void`. Use `!void`. A race without
  a task stops the program.

### Background tasks

Outside a group, `spawn` gives a value of the type `task` that owns the new task. When
that value goes out of scope, the task is canceled, and the program waits until it ends.
So a background task stops at each `return` and at each error that leaves the block.

```
import "std/time"

fn report(started str) void {
    for {
        time.Clock.sleep(time.nanoseconds(1000000000)) or |err| {
            print("report stopped\n")
            return
        }
        print("still running since ${started}\n")
    }
}

struct Server {
    name str
    reporting task
}

fn new_server(name str) Server {
    return Server{name: name, reporting: spawn report("noon")}
}

fn main() !i32 needs { time.Clock } {
    server := new_server("api")
    time.Clock.sleep(time.nanoseconds(1500000000))?
    print("${server.name} is done\n")
    return 0                                 // cancels the report and waits for it
}
```

- The task must return `void`. Send its results and errors through a channel.
- The rules for the call, the arguments, and the captures are those of a taskgroup.
- A canceled task acts as in a race. It can still receive the values that are in a
  channel, so a task that writes a log can write the rest of it. A task that only
  computes delays the end of its owner.
- Assigning a new task to a variable or field cancels the old one. The new task starts
  first.
- A `task` moves like a slice: return it, or store it in a struct or a collection.
- A `clone` of a value with a task does not own the task, and its end cancels nothing.
  Use a clone to let other tasks work with such a value.
- A task that a canceled task started is canceled too.

### Channels

A channel moves values between tasks and has a fixed capacity.

```
fn produce(jobs chan[i32]) i32 {
    for i := 1; i <= 3; i += 1 {
        chan_send(jobs, i) or |err| {
            break
        }
    }
    chan_close(jobs)
    return 0
}

fn consume(jobs chan[i32]) i32 {
    sum := 0
    for {
        job := chan_recv(jobs) or |err| {
            break
        }
        sum += job
    }
    return sum
}

fn main() i32 {
    jobs := chan_new[i32](2)
    results := taskgroup []i32 {
        spawn produce(jobs)
        spawn consume(jobs)
    }
    print("${results[1]}\n")   // 6
    return 0
}
```

- `chan_send` waits while the channel is full, and `chan_recv` waits while it is
  empty. Both return `error.Closed` when the channel is closed and nothing is
  left to receive.
- A sent value moves to the receiver.
- A channel cannot carry `!T` or another channel.

### WebAssembly

WebAssembly has no threads, so tasks take turns there. A task starts when its group or
`race` waits, or when the code that's running waits on a channel or sleeps, and from then
on it runs to its end. If a program would have to switch between two tasks that have both
started, it stops with an error.

## Derives

`@derive(...)` in front of a struct or an interface makes the compiler write code for that
type.

| Derive | Before | Writes |
| --- | --- | --- |
| [`@derive(json)`](stdlib.md#json) | a struct | an encoder and a decoder |
| [`@derive(sql)`](stdlib.md#sql) | a struct | a function that reads a row |
| [`@derive(cli)`](stdlib.md#cli) | a struct | a command-line parser with help |
| [`@derive(http)`](stdlib.md#http-apis) | an interface | an HTTP server and its client |

The file has to import the package that the derive belongs to, such as `std/json`. You
can't define your own derives.

## Tests

A `test` block goes in the same file as the code it tests. `yar test` runs it, and
normal builds leave it out.

```
fn page_count(rows i32) i32 {
    return (rows + 24) / 25
}

test "a full page" {
    assert page_count(25) == 1
}
```

- `assert` ends the test when its condition is false. The report shows the
  condition and the value of each side.
- `?` works here, and an error that leaves the block fails the test. A bare
  `return` passes it.
- `yar test` runs the blocks of the package that you name, not those of its
  imports.

### Property tests

A test with parameters runs 200 times with generated values. If one of them makes it
fail, Yar looks for a smaller input that fails too, and shows you that one.

```
test "every row has a page" (seed i32) {
    rows := seed % 1000
    assert page_count(rows) * 25 >= rows
}
```

If `page_count` had the common mistake `rows / 25`, the report would be:

```
FAIL: every row has a page
    failed on case 1, shrunk to:
      seed = 1
    main.yar:18: assertion failed: page_count(rows) * 25 >= rows
      left:  0
      right: 1
```

A parameter can be a `bool`, `i32`, `i64`, `str`, `[]i32`, `[]i64`, or `[]str`. It can
also be a `*testing.Gen`, which makes values in a [range](stdlib.md#testing) that you
choose. The generated values are the same every time you run the same program, so a
failure is easy to repeat.

To check every state of a small model instead of a sample of inputs, use
[`std/verify`](stdlib.md#verify).

### Test functions

You can also put tests in a separate file whose name ends in `_test.yar`, which is
compiled only for tests. Every function in it whose name starts with `test_` is a test,
and it takes one `*testing.T` and returns `void`:

```
import "std/testing"

fn test_page_count(t *testing.T) void {
    testing.equal[i32](t, page_count(26), 2)
}
```

## Builtin functions

| Function | Meaning |
| --- | --- |
| `print(text str) void` | Write to standard output, through [`stdio.Out`](#services). |
| `panic(text str) noreturn` | Write to standard error and exit with status 1. |
| `to_str(value) str` | Text of an `i32`, `i64`, `bool`, `str`, or `error`. |
| `clone(value T) T` | An independent copy. |
| `len(value) i32` | Size of a string, array, slice, or map. |
| `append(s []T, value T) []T` | The slice with one more element. |
| `has(m map[K]V, key K) bool` | Is the key in the map? |
| `delete(m map[K]V, key K) void` | Remove a key. |
| `keys(m map[K]V) []K` | All keys, in no fixed order. |
| `chan_new[T](capacity i32) chan[T]` | A new channel. |
| `chan_send(c chan[T], value T) !void` | Send a value. |
| `chan_recv(c chan[T]) !T` | Receive a value. |
| `chan_close(c chan[T]) void` | Close the channel. |

When you build a long string in a loop, a string builder is faster than `+`:

```
fn main() i32 {
    out := sb_new()
    for i := 0; i < 3; i += 1 {
        sb_write(out, "${i} ")
    }
    print(sb_finish(out) + "\n")
    return 0
}
```

`sb_new()` returns a handle of type `i64`, and `sb_write(handle, text)` adds text to it.
At the end, `sb_finish(handle)` returns the text and frees the builder, or
`sb_discard(handle)` frees it if you don't need the text. To use the same builder again,
call `sb_string(handle)`, which returns the text and empties the builder. Unlike other
values, a builder is not freed automatically and must be finished or discarded.

## When a program stops

The following conditions cannot be handled. The program prints a message to standard error
and exits with status 1:

- an index or a slice range outside the value
- the use of a `nil` pointer or a nil interface
- a division by zero, or one that does not fit
- a shift count that does not fit the type
- a string builder that was already freed
- no memory left

`panic("...")` exits the same way with a custom message.

## What Yar does not have

Yar has no exceptions, garbage collector, macros, operator overloading, implicit
conversions, import aliases, floating-point numbers, inheritance, or struct embedding.
