# The Yar language

This is the reference for the language that the compiler implements today. If
this page and the compiler disagree, the compiler is right, and the page is a
bug.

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

A package is a directory. All its `.yar` files start with the same `package`
line and share their declarations. A program is a package named `main` with a
function `main` that returns `i32` or `!i32`. The number becomes the exit status.

At the top level, a file has imports first and then `struct`, `interface`,
`enum`, `error`, `fn`, and `test` declarations, in any order.

**Imports.** The last part of the path is the name of the package, and you
always write it: `strings.to_upper`. There are no import aliases, so one package
cannot import two paths with the same last part. Yar resolves a path in this
order:

1. `std/...` is the standard library. Nothing can replace it.
2. A directory of the same project.
3. A dependency in the `yar.toml` of that project. See
   [Dependencies](cli.md#projects-and-dependencies).

**Visibility.** A declaration is private to its package unless it starts with
`pub`. A `pub` declaration cannot show a private type in its public fields,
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

A variable lives until the end of its block. An inner block can declare the same
name again, and the outer variable does not change.

`var name T` without a value gives the zero value:

| Type | Zero value |
| --- | --- |
| `bool`, `i32`, `i64`, `str` | `false`, `0`, `0`, `""` |
| `*T` | `nil` |
| `[]T` | an empty slice |
| interface | a nil interface; a method call on it stops the program |
| `chan[T]` | a closed channel |
| array, struct | the zero value of every part |

Maps, enums, function values, and errors have no zero value and need one from
you. The same is true for a struct from another package that has private fields.
This rule also applies to the fields that you omit from a struct literal.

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
needs. In `x := 42`, `x` is an `i32`, or an `i64` if the number needs one. Yar never converts between `i32` and `i64` by itself. Use `conv.to_i64`
and `conv.to_i32` from [`std/conv`](stdlib.md#conv).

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

`for` is the only loop. It has three parts, one condition, or nothing. Conditions
are `bool`; Yar does not treat other values as true or false. For branches on an
enum, see [`match`](#enums-and-match).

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

Parameters and results have written types. A function returns one value or
nothing. There are no optional or variable parameters.

**Function values.** A function literal and the name of a function are values of
a type such as `fn(i32) i32` or `fn(str) !i32`. Generic functions, methods,
`main`, and functions that return `noreturn` are not values.

**Closures.** A function literal captures outer variables by value when it is
created. It can read them, but it cannot assign to them or take their address.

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

The receiver must match exactly. Yar does not turn a `*Counter` into a `Counter`
for you, or the other way. An exported method starts with `pub fn (`.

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

Literals name their fields. A field that you omit gets its zero value.

A field is private to the package unless it starts with `pub`. Other packages can
use only the `pub` fields, and they cannot write a literal of a struct that has a
private field. Give them a function that makes one:

```
pub struct User {
    id i32
    pub name str
}

pub fn new_user(id i32, name str) User {
    return User{id: id, name: name}
}
```

A struct cannot contain itself. Use a pointer for a list or a tree:

```
struct Node {
    value i32
    next *Node
}
```

## Enums and match

An enum is a closed set of cases. A case can carry fields.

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

An interface lists methods. A type satisfies it when it has all of them with the
same signatures. You do not declare it.

```
interface Writer {
    write(text str) !void
}

struct Console {
    prefix str
}

fn (c Console) write(text str) !void {
    print(c.prefix + text + "\n")
    return
}

fn greet(out Writer) !void {
    return out.write("hello")
}

fn main() !i32 {
    greet(Console{prefix: "> "})?
    return 0
}
```

The receiver counts. If `write` has the receiver `*Console`, then `*Console`
satisfies `Writer` and `Console` does not. Interface values cannot be compared,
`nil` is not an interface value, and an interface cannot be generic.

## Arrays, slices, and maps

An **array** `[N]T` has a fixed size. A **slice** `[]T` grows. A **map**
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

An error is a value. There are no exceptions, so you see every place where a
function can stop early.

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

**Declare** an error with `error Name`. Your package writes it as `error.Name`.
With `pub error Name`, other packages write `yourpackage.Name`. Two packages can
use the same name, and the errors stay different. Every package also has
`error.MissingKey`, from maps, and `error.Closed`, from channels, files, and
connections.

**Return** one from a function whose result is `!T` or `error`. `!T` is a `T` or
an error, and `!void` is an error or nothing. In a `!void` function, a bare
`return` means success.

**Handle** a call that can fail in one of three ways. The compiler rejects a call
that you ignore.

| Form | Meaning |
| --- | --- |
| `f()?` | On an error, return it from this function. |
| `f() or \|err\| { ... }` | On an error, run the block. |
| `return f()` | Give the caller whatever `f` returns. |

If the call has a value, the `or` block must leave: with `return`, `break`,
`continue`, or a function such as `panic`.

`${err}` and `to_str(err)` give text such as `error.DivideByZero`. An error that
leaves `main` prints `unhandled error: DivideByZero`, and the exit status is 1.

## Ownership

Yar has no garbage collector and no `free`. Every value has one owner, and the
compiler frees the value when the owner ends. A program that could use freed
memory does not compile.

### Copy or move

| Types | On assignment |
| --- | --- |
| `bool`, `i32`, `i64`, `error` | copied |
| `str`, `chan[T]` | shared; the last owner frees the data |
| slices, maps, pointers, interfaces, function values | moved |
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

`clone(value)` makes an independent copy of anything: `team := clone(names)`.

### Parameters

A parameter borrows. The function can read the value, and can change what a slice,
map, or pointer refers to, but the caller keeps it. A parameter with `move` takes
the value.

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

A name for a part of another value is a view. The owner keeps the value.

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

A value is freed when its block ends, also when `return`, `break`, `continue`, or
`?` leaves the block, or when an assignment replaces it.

Run a test suite with `YAR_MEMORY_CHECK=1` to stop on a leak or a double free.
This mode keeps freed memory, so do not use it in production.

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

Structs and functions can have type parameters. You always write the type
arguments; the compiler does not guess them. There are no constraints: the
compiler makes one copy of the code for each set of types and checks that copy.
So code that nothing uses is not fully checked.

Enums, interfaces, and methods cannot have type parameters, so you cannot write a
method for every `Pair[A, B]`. Write a function instead.

## Services

A function can say what it needs from the outside, such as files or a clock. The
caller supplies it with `provide`.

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

- A service is an interface, one of yours or one from the library. In a function
  that needs it, its name is the value.
- A call compiles only where every needed service is available: inside
  `provide`, or in a function that lists the same service in its own `needs`.
- An inner `provide` replaces an outer one for its block.
- `main` and methods cannot have `needs`. An exported function can need only
  exported interfaces.
- Where its services are available, such a function can be a function value. The
  value keeps the services.
- `spawn` can start such a function, and the task gets a copy of each service.
  This needs an interface whose types hold only plain values and channels.
  `time.Clock` works, and `fs.Files` does not.

## Concurrency

### Taskgroups

A `taskgroup` starts tasks, waits for all of them, and gives their results in the
order of the `spawn` lines.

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
  on the spot: `spawn fn() void { ... }()`. Use a literal for methods, builtin
  functions, and most calls into the standard library.
- A task owns its arguments and captures, so two tasks never share a slice, map,
  or pointer. Use `clone` to give each task a copy.
- Function values and `fs.File` cannot enter a task. An interface can, if all its
  types hold only plain values and channels.
- In the group itself, you cannot use `return`, `?`, or a `break` out of the
  group, because it must wait for its tasks.

### Race

A `race` gives the result of the first task that finishes, and cancels the rest.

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

### Channels

A channel moves values between tasks. It holds a fixed number of them.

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

WebAssembly has no threads, so tasks take turns. A task starts when its group or
`race` waits, or when running code waits on a channel or sleeps, and it then runs
to its end. A program that needs to switch between two started tasks stops with
an error.

## Derives

`@derive(...)` writes code for a type. It can be before a struct or an interface.

| Derive | Before | Writes |
| --- | --- | --- |
| [`@derive(json)`](stdlib.md#json) | a struct | an encoder and a decoder |
| [`@derive(sql)`](stdlib.md#sql) | a struct | a function that reads a row |
| [`@derive(cli)`](stdlib.md#cli) | a struct | a command-line parser with help |
| [`@derive(http)`](stdlib.md#http-apis) | an interface | an HTTP server and its client |

The file must import the package that the derive uses. You cannot define your own
derives.

## Tests

A `test` block sits next to the code that it tests. `yar test` runs it, and it is
not part of a build.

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

A test with parameters runs 200 times with generated values. When it fails, Yar
looks for a smaller input that also fails, and shows that one.

```
test "every row has a page" (seed i32) {
    rows := seed % 1000
    assert page_count(rows) * 25 >= rows
}
```

With the wrong `rows / 25` in `page_count`, the report is:

```
FAIL: every row has a page
    failed on case 1, shrunk to:
      seed = 1
    main.yar:18: assertion failed: page_count(rows) * 25 >= rows
      left:  0
      right: 1
```

A parameter is a `bool`, `i32`, `i64`, `str`, `[]i32`, `[]i64`, `[]str`, or a
`*testing.Gen`, which makes values in a [range](stdlib.md#testing) that you
choose. The values are the same in every run of the same program.

To check every state of a small model instead of some inputs, use
[`std/verify`](stdlib.md#verify).

### Test functions

A file whose name ends in `_test.yar` is compiled only for tests. In it, each
function whose name starts with `test_` is a test. It takes one `*testing.T` and
returns `void`:

```
import "std/testing"

fn test_page_count(t *testing.T) void {
    testing.equal[i32](t, page_count(26), 2)
}
```

## Builtin functions

| Function | Meaning |
| --- | --- |
| `print(text str) void` | Write to standard output. |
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

A string builder is faster than many `+` in a loop:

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

`sb_new()` returns a handle of type `i64`. `sb_write(handle, text)` adds text.
`sb_finish(handle)` returns the text and frees the builder. `sb_discard(handle)`
frees it without the text, and `sb_string(handle)` returns the text and empties
the builder so that you can use it again. The compiler does not free a builder
for you.

## When a program stops

Some mistakes are not errors that a program can handle. They print
a message to standard error and end the program with status 1:

- an index or a slice range outside the value
- the use of a `nil` pointer or a nil interface
- a division by zero, or one that does not fit
- a shift count that does not fit the type
- a string builder that was already freed
- no memory left

`panic("...")` ends the program too, with your text.

## What Yar does not have

Exceptions, a garbage collector, macros, operator overloading, implicit
conversions, import aliases, floating-point numbers, inheritance, and struct
embedding.
