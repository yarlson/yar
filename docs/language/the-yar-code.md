# The Yar Code

This is a short guide to writing good Yar. Most of it follows from choices the language
has already made, and the rest is style. If two articles pull in different directions,
the one with the lower number wins.

For every detail of the language, see the [reference](../YAR.md).

## I. Decide what happens to every error

Pass an error on with `?` when the caller is in a better position to decide, and handle
it with `or` when you already know a good answer here.

```
import "std/fs"

fn load(path str) !str {
    return fs.Read.read_file(path)
}

fn load_or_empty(path str) str {
    return fs.Read.read_file(path) or |err| {
        return ""
    }
}
```

Don't hide an error that somebody needs to know about. Returning an empty string is fine
when an optional file is missing, but not when the disk is full.

## II. Lend first, move when you must, clone last

A parameter borrows by default, which is right for most functions. Take a value with
`move` when the function is going to store it, and use `clone` when two places really do
need their own copy, not just to make the compiler stop complaining.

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

## III. Keep the outside world near `main`

The compiler makes every public function list the services that it uses. A long list is a
hint that a function does too much. Read and write in a few functions, and pass text and
values to the ones that compute, because those need no list and no stand-in in a test.

```
import "std/fs"
import "std/strings"

fn is_enabled(config str) bool {
    return strings.contains(config, "enabled")
}

pub fn load_enabled() !bool needs { fs.Read } {
    return is_enabled(fs.Read.read_file("config.txt")?)
}

test "an empty config is not enabled" {
    assert !is_enabled("")
}
```

## IV. State the rule, then the example

If something should be true for every input, write a test with parameters and let Yar
look for an input that breaks it. Then add a plain test for any case that's worth
showing to the next reader.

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

When a value is one of a few things, make it an enum and use `match`, instead of
encoding it in strings, numbers, or several `bool` fields. Avoid `else` when you match on
your own enum: without it, the compiler points out every place that has to change when
you add a case.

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

A pointer owns what it points to, which works well for a list or a tree. When two things
need to refer to the same third thing, keep them all in a slice or a map and store
indexes or keys instead of pointers.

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

A map lookup can fail, and if you pass that on with `?`, your caller gets an
`error.MissingKey` about a map they may not know exists. Handle it in the place where you
know what a missing key means.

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

Everything is private until you write `pub`, so export as little as you can. If a
struct has to keep a promise about its fields, keep the fields private and export a
function that builds the struct.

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

Define an interface next to the code that uses it, with only the methods that code
calls. One or two methods is normal. If only one type will ever satisfy it, and no test
needs a second one, you don't need the interface, so use the type itself.

```
interface Writer {
    write(text str) !void
}

fn greet(out Writer) !void {
    return out.write("hello")
}
```

## X. Give shared state to one task

Tasks can't share slices, maps, or pointers, so let one task own the state and have the
others send it messages through a channel.
[`examples/todo_api`](../../examples/todo_api/main.yar) is built this way. When all you
need is the results, a plain `taskgroup` is enough.

## XI. Give every wait a limit

A network call can hang for a very long time. Either set a deadline, or put the call in a
`race` with a task that sleeps for a while and then returns an error.

## XII. Use the standard library first

It covers text, files, time, JSON, HTTP, SQL, and more, so [look
there](../stdlib.md) before you write a helper or add a dependency.
