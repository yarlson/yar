---
name: yar
description: Write, change, test, and debug programs in Yar, a small compiled language that is not in your training data. Use whenever a task touches a .yar file, a yar.toml, the yar command, or Yar compiler errors, or when the user asks for a program, server, command-line tool, or test in Yar, even for a small change.
license: MIT
compatibility: Needs the yar program, and clang to build, run, and test.
---

# Write Yar

You do not know this language. It looks like Go, but code from memory of Go,
Rust, or TypeScript usually does not compile. Write only syntax that you have
seen in this skill, its references, or the project, and let the compiler check
the rest.

## Workflow

1. **Look at the project.** Read `yar.toml` and the `.yar` files near the change,
   and follow what they do. For a new project, run `yar new <directory>`.
2. **Look up what you will use.** Find the sections by heading instead of reading
   whole files.
   - [references/YAR.md](references/YAR.md): the language. Read `Errors` and
     `Ownership` before your first Yar code. Read `Services`, `Concurrency`, or
     `Derives` before you use them.
   - [references/stdlib.md](references/stdlib.md): signatures and error names, one
     heading for each package. Search it for every library function that you
     call. Do not guess a name.
   - [references/cli.md](references/cli.md): commands, dependencies, and targets.
3. **Write a small part,** then run `yar check <directory>`. It does not build, so
   run it often. Fix the first message first; later ones can follow from it.
4. **Test it.** Put `test` blocks in the same file, and run `yar test <directory>`.
   If a rule is true for every input, write a test with parameters.
5. **Run it** with `yar run <directory> -- <arguments>` when it does something that
   a test does not show.

Finish only when `yar check` and `yar test` pass. If a message makes no sense, make
a tiny program that shows the same message, and change that. If a feature seems
to be missing, search the reference for it before you work around it.

## A complete program

```
package main

import "std/fs"
import "std/sort"
import "std/strings"

error Empty

struct Entry {
    word str
    count i32
}

enum Order {
    ByName
    Top { limit i32 }
}

// Parameters borrow. The caller owns the result.
fn count_words(text str) ![]Entry {
    if len(text) == 0 {
        return error.Empty
    }
    words := strings.split(text, " ")
    counts := map[str]i32{}
    for i := 0; i < len(words); i += 1 {
        seen := 0
        if has(counts, words[i]) {
            seen = counts[words[i]]?
        }
        counts[words[i]] = seen + 1
    }
    names := keys(counts)
    sort.strings(names)
    entries := []Entry{}
    for i := 0; i < len(names); i += 1 {
        entries = append(entries, Entry{word: names[i], count: counts[names[i]]?})
    }
    return entries
}

fn describe(order Order) str {
    match order {
    case Order.ByName {
        return "by name"
    }
    case Order.Top(top) {
        return "top ${top.limit}"
    }
    }
}

fn report(path str) !str needs { fs.Files } {
    entries := count_words(fs.Files.read_file(path)?)?
    return "${len(entries)} words, ${describe(Order.Top{limit: 3})}"
}

fn main() i32 {
    provide { fs.Files = fs.disk() } {
        text := report("notes.txt") or |err| {
            print("cannot report: ${err}\n")
            return 1
        }
        print(text + "\n")
    }
    return 0
}

test "counts each word" {
    provide { fs.Files = fs.memory() } {
        fs.Files.write_file("a.txt", "b a b")?
        assert report("a.txt")? == "2 words, top 3"
    }
    assert count_words("b a b")?[1].count == 2
}

test "an empty text is an error" {
    count_words("") or |err| {
        assert err == error.Empty
        return
    }
    assert false
}
```

## Habits from other languages

| Do not write | Write |
| --- | --- |
| `let x = 1`, `const N = 3` | `x := 1`; there are no constants or global variables, so use a function: `fn page_size() i32 { return 25 }` |
| `fn f(a: i32) -> i32` | `fn f(a i32) i32` |
| `int`, `string`, `u8`, `f64`, `1.5` | `i32` or `i64`, `str`; there are no unsigned or floating-point numbers |
| `i64(n)`, `n as i64` | `conv.to_i64(n)` with `import "std/conv"` |
| `while c {}`, `for x in xs {}`, `for i, x := range xs {}` | `for c {}`, `for i := 0; i < len(xs); i += 1 {}` |
| `i++`, `c ? a : b`, `a; b` | `i += 1`, `if`/`else` statements, one statement on each line |
| `v, err := f()`, `if err != nil`, `try`/`catch`, `throw` | `v := f()?` or `v := f() or \|err\| { return 1 }` |
| `f() or ""`, `f() or \|err\| { "" }` | the block must leave: `return`, `break`, `continue`, or `panic` |
| `_ = f()` for a call that can fail | `f()?` or `f() or \|err\| {}` for a `!void` call |
| `errors.New("x")`, `error("x")` | `error NotFound` at the top level, then `error.NotFound` |
| `return a, b` | one result; return a struct |
| `import "strings"`, `import s "..."`, `import ( ... )` | `import "std/strings"`, one import on each line, no aliases |
| `println(x)`, `print(a, b)`, `print(1)` | `print("${x}\n")`; `print` takes one `str` and adds no line end |
| `enum E { A, B }`, `struct P { x i32, y i32 }` | each case and each field on its own line, without commas |
| `case A =>`, `case A:`, `switch`, `match` on a number | `match e { case E.A { ... } }`, on enums only, and it is a statement |
| `P{1, 2}`, `P{x}`, `[]P{{x: 1}}` | `P{x: 1, y: 2}`, `[]P{P{x: 1, y: 2}}` |
| `id(1)` for a generic `id[T]` | `id[i32](1)`; type arguments are never inferred |
| `m[k]` as a plain value, `m[k] += 1` | `m[k]?`, or `if has(m, k)`, then `m[k] = seen + 1` |
| `defer`, `async`/`await`, `go f()`, `c <- v` | values free themselves; `taskgroup`, `race`, `spawn`, `chan_send(c, v)?` |
| `/* ... */`, `` `raw` ``, `impl`, `class`, `const fn` | `//` comments, `"..."` with escapes, methods as `fn (p P) name() i32` |

## Rules that the compiler enforces

- **Parameters borrow.** To return or store a borrowed slice, map, or pointer, use `clone(value)`, or declare the parameter with `move`: `fn new_team(move members []str) Team`.
- **Assignment moves** slices, maps, pointers, interfaces, function values, and structs that contain them. `str`, integers, `bool`, and channels stay usable.
- **`append` returns the slice.** Assign it to the same place: `s.items = append(s.items, x)`. A function that must grow the slice of its caller takes a pointer to the struct that owns it.
- **A slice such as `s[0:2]`, and the name in a `match` case, is a view.** Do not use it after its owner changes.
- **Receivers match exactly.** Make a value with pointer methods as `c := &Counter{count: 0}`. Call a value method on a pointer as `(*c).label()`. If a method has the receiver `*T`, then `&T{...}` satisfies the interface and `T{...}` does not.
- **`len` and indexes are `i32`.** A string index gives a byte as `i32`, so `s[0] == 'a'` works. `i32` and `i64` never mix.
- **`==` works** on integers, `bool`, `str`, `error`, pointers, channels, and enums in which no case has fields. Compare structs and slices field by field.
- **`<` and `>` work only on integers.** Sort strings with `sort.strings`, or compare their bytes in a loop.
- **The string escapes** are `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, and `\$`. Write other characters directly; there is no `\u`.
- **Unhandled mistakes stop the program:** an index outside the range, a `nil` pointer, a division by zero. Check first.

## Messages and what to do

| Message | Do this |
| --- | --- |
| `"x" was moved on line N` | Use `x` before the move, lend it to a function instead, or move `clone(x)`. |
| `x is borrowed; pass clone(x) or declare the parameter with move` | Use `move` if the function keeps the value, and `clone` if both need it. |
| `errorable value cannot be bound to a local` | Add `?` or `or \|err\| { ... }`. |
| `cannot use ? in a function that cannot return an error` | Return `!T`, or handle the error with `or`. |
| `or handler for a value result must terminate control flow` | End the block with `return`, `break`, or `continue`. |
| `type "C" has no method "m"` | Check the receiver: `C` and `*C` have different methods. |
| `function "f" needs service "fs.Files"` | Add `needs { fs.Files }` to the caller, or call it inside `provide`. |
| `error "X" is not declared in package "main"` | Add `error X` at the top level. An error of a library is `fs.NotFound`, not `error.NotFound`. |
| `has no accessible zero value` | Give a value, such as `map[str]i32{}`. |

## Tasks

```
package main

fn total(values []i32) i32 {
    sum := 0
    for i := 0; i < len(values); i += 1 {
        sum += values[i]
    }
    return sum
}

fn main() i32 {
    values := []i32{1, 2, 3, 4}
    sums := taskgroup []i32 {
        spawn total(clone(values[0:2]))     // a task owns its arguments
        spawn total(clone(values[2:4]))
    }
    print("${sums[0] + sums[1]}\n")
    return 0
}
```

- Results come in the order of the `spawn` lines. `spawn` works only inside
  `taskgroup` or `race`.
- To call a method or a builtin function in a task, wrap it:
  `spawn fn() i32 { return s.count() }()`.
- Tasks cannot share a slice, map, or pointer. Let one task own the data, and send
  it messages through a channel.

## Good Yar

- Use an enum with `match` for a closed set of choices, and leave out `else`, so
  that the compiler finds each place to change.
- Put files and the clock behind `needs`, so that a test can use `fs.memory()` and
  `time.simulated_clock(...)`.
- Before you write a parser, a router, an SQL mapper, or argument handling, look at
  `@derive(json)`, `@derive(http)`, `@derive(sql)`, and `@derive(cli)`.
- Always pass values to SQL as parameters.
- Pass an error on with `?` unless you know a good answer here. Do not hide it.
