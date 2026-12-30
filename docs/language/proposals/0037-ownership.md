# Proposal: Ownership

Status: accepted

Implementation: implemented

## 1. Summary

Remove the garbage collector. Give every value one owner, free it when the owner
ends, and reject programs that would use freed memory. Add the `move` parameter
modifier and the `clone` builtin.

## 2. Motivation

The collector needed safepoints in every function and loop, a conservative stack
scan on each platform, and a stop of every task. It freed memory at times that
programs could not know. It also forced a rule that no slice, map, or pointer
could enter a task, because nothing showed that the sender stopped using it.

## 3. User-Facing Examples

### Valid examples

```yar
struct Stack {
    head *Node
}

struct Node {
    value i32
    next *Node
}

fn (s *Stack) push(value i32) void {
    (*s).head = &Node{value: value, next: (*s).head}
}

fn longest(words []str) str {
    best := ""
    for i := 0; i < len(words); i += 1 {
        if len(words[i]) > len(best) {
            best = words[i]
        }
    }
    return best
}

fn load(move batch []str) i32 {
    return len(batch)
}

fn main() i32 {
    words := []str{"a", "abc"}
    print(longest(words))
    counts := taskgroup []i32 {
        spawn load(clone(words))
        spawn load(words)
    }
    return counts[0] - counts[1]
}
```

### Invalid examples

```yar
fn same(values []i32) []i32 {
    return values                 // values is borrowed
}

fn stale(p *Team) str {
    members := (*p).members
    (*p).members = []str{}
    return members[0]             // "members" views "p", which changed
}

fn twice(move values []i32) i32 {
    kept := values
    return len(values)            // "values" was moved
}
```

## 4. Semantics

`docs/YAR.md`, section Memory Management, states the rules. In short:

- Scalars copy, `str` and `chan` share by count, and everything else moves.
- Parameters borrow. `move` parameters, results, fields, elements, channels, and
  tasks own.
- A local that is bound to a part of another value is a view.
- `&x` borrows until something must own it. Then `x` moves to the heap.

## 5. Type Rules

Whether a type moves follows from its structure. `clone(T) T` accepts every value
type. `move` parameters are part of a method signature for interface satisfaction,
and a method with a `move` receiver cannot satisfy an interface. Function
types have no `move`, so a function with a `move` parameter is not a function
value.

## 6. Grammar

```
parameter = [ "move" ] name type
receiver  = "(" [ "move" ] name type ")"
```

`move` is contextual: it stays an ordinary identifier elsewhere.

## 7. Lowering and Runtime

- Each owned local and each temporary has one stack slot. A move zeroes its
  source, and dropping a zero value does nothing, so no drop flags exist.
- The compiler emits one drop and one clone function per type.
- Every allocation has a header with an owner count and a size. Only strings and
  channels use the count.
- A replaced value moves out of its place only when the call takes it, after the
  other arguments, so an early exit leaves the old value.
- Nested boxes, slices, and maps are dropped and cloned without recursion.
- Interface tables and closure environments store the size of their data, so that
  `clone` can copy a value that is only borrowed.

## 8. Checking

The check follows control flow after type checking. It records which parts of
each local moved and which places each view can read. A view with more than four
places in one local reads their common part, so the check of a loop always ends. A write, a move, or a call that
can change a place marks the views that depend on it. The compiler works out
which parameters each function can change, so signatures need no annotation for
it. A call through an interface counts as a change when any method with that name
makes one. A call of a function value always counts as a change.

The body of a function literal is checked against the state of the enclosing
function, and as if the literal can run more than once.

The code generator has its own check: it refuses to move a value that its place
does not own.

## 9. Alternatives Considered

- Reference counting for every value. It keeps aliasing, leaks cycles, and pays
  for a count on each copy.
- Owned references with runtime borrow checks. Errors would appear at run time.
- Lifetimes in signatures. They allow returned views, at a cost that this
  language does not want. `clone` and `move` cover those programs.

## 10. Complexity Cost

- One modifier, one builtin, and two new kinds of diagnostic.
- Cyclic structures need indexes.
- A linear pass over each function, repeated for loops until nothing changes.

## 11. Compatibility

This breaks programs that alias slices, maps, or pointers. No compatibility mode
exists.

## 12. Tests

- `testdata/ownership` runs valid programs, and the run gate executes every
  fixture with `YAR_MEMORY_CHECK=1`.
- `crates/yar-compiler/src/ownership.rs` rejects invalid programs.

## 13. Decision

Accepted and implemented.
