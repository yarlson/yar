# The Yar Code

This is how to write good Yar. Most of these rules are choices that the language
already made; the rest is style. When two articles conflict, the lower number
wins.

For every detail of the language, see the [reference](../YAR.md).

## I. Decide what happens to every error

Pass an error on with `?` when the caller should decide. Handle it with `or` when
you know a good answer here.

```
import "std/fs"

fn load(path str) !str {
    return fs.read_file(path)
}

fn load_or_empty(path str) str {
    return fs.read_file(path) or |err| {
        return ""
    }
}
```

Do not hide an error that somebody needs. An empty string for a missing optional
file is fine. An empty string for a full disk is not.

## II. Lend first, move when you must, clone last

A parameter borrows by default, and that is right for most functions. Take a value
with `move` when you store it. Use `clone` when two places really need their own
copy, and not only to make the compiler quiet.

```
struct Team {
    members []str
}

fn count(team Team) i32 {
    return len(team.members)
}

fn new_team(move members []str) Team {
    return Team{members: members}
}
```

## III. Say what a function needs

A function that uses files or the clock should list them with `needs`. The program
gives it the real ones, and a test gives it others.

```
import "std/fs"

fn has_config() bool needs { fs.Files } {
    fs.Files.read_file("config.json") or |err| {
        return false
    }
    return true
}

test "no config in an empty directory" {
    provide { fs.Files = fs.memory() } {
        assert !has_config()
    }
}
```

## IV. State the rule, then the example

If something is true for every input, write a test with parameters, and let Yar
look for the input that breaks it. Add a plain test for a case that a reader
should see.

```
import "std/strings"

test "text survives a split and a join" (text str) {
    assert strings.join(strings.split(text, ","), ",") == text
}

test "a split keeps empty parts" {
    assert len(strings.split("a,,b", ",")) == 3
}
```

## V. Use an enum for a choice

When a value is one of a few things, make an enum and use `match`. Do not use
strings, numbers, or several `bool` fields. Avoid `else` in a `match` of your own
enum, because without it the compiler shows every place that a new case touches.

```
enum Payment {
    Cash
    Card { last_digits str }
}

fn describe(payment Payment) str {
    match payment {
    case Payment.Cash {
        return "cash"
    }
    case Payment.Card(card) {
        return "card ending in ${card.last_digits}"
    }
    }
}
```

## VI. Own trees, index graphs

A pointer owns its target, which fits a list or a tree. When two things refer to
the same third thing, keep all of them in a slice or a map, and store indexes or
keys.

```
struct Node {
    name str
    edges []i32
}

struct Graph {
    nodes []Node
}

fn neighbor(graph Graph, node i32, edge i32) str {
    return graph.nodes[graph.nodes[node].edges[edge]].name
}
```

## VII. Do not let a missing key surprise you

A map lookup can fail, and `?` returns `error.MissingKey` to a caller who may not
know about your map. Handle it where you know what a missing key means.

```
fn count_word(counts map[str]i32, word str) void {
    seen := counts[word] or |err| {
        counts[word] = 1
        return
    }
    counts[word] = seen + 1
}
```

## VIII. Hide first, export later

Everything is private until you write `pub`. Export the smallest set of names. If
a struct must keep a promise about its fields, keep them private and export a
function that makes it.

```
pub struct Percent {
    value i32
}

pub error OutOfRange

pub fn percent(value i32) !Percent {
    if value < 0 || value > 100 {
        return error.OutOfRange
    }
    return Percent{value: value}
}
```

## IX. Keep interfaces small

Write an interface where you use it, with only the methods that you call. One or
two methods are normal. If only one type will ever satisfy it, and no test needs
another, use the type itself.

```
interface Writer {
    write(text str) !void
}

fn greet(out Writer) !void {
    return out.write("hello")
}
```

## X. Give shared state to one task

Tasks do not share slices, maps, or pointers. Let one task own the state, and let
the others send it messages through a channel.
[`examples/todo_api`](../../examples/todo_api/main.yar) is built like this. When you
only need the results, a `taskgroup` is enough.

## XI. Give every wait a limit

A network call can wait for a long time. Set a deadline, or put the call in a
`race` with a task that sleeps and returns an error.

## XII. Use the standard library first

It has text, files, time, JSON, HTTP, SQL, and more. Look
[there](../stdlib.md) before you write a helper or add a dependency.
