# Proposal: Owned Tasks

Status: accepted

Implementation: implemented

## 1. Summary

`spawn f(x)` as an expression starts a task and gives a value of the type `task`. When
the value is dropped, the task is canceled and joined.

## 2. Motivation

Tasks could run only inside a `taskgroup` or `race` block. A library with background
work, such as a progress indicator, had to take the work of its caller as a function:

```yar
pin.run(pin.new("Loading"), fn(p pin.Progress) void {
    p.stop("Done")
})
```

In that function, the caller could not return, propagate an error, or assign to its own
variables.

## 3. User-Facing Examples

```yar
struct Progress {
    animation task
}

p := pin.start("Loading")
p.stop("Done")
```

## 4. Semantics

- The call follows the rules of `spawn` in a taskgroup, and must return `void`.
- `task` is move-only and has a zero value that owns no task.
- A drop cancels the task as a race does, and waits for its end.
- A clone holds the zero value.
- A `spawn` statement outside a taskgroup is an error, because its task would end at
  once.
- A task that drops its own handle stops the program.

## 5. Implementation

The value is a taskgroup handle with one task. The drop glue cancels and joins the
group, so the runtime needs no new state.

## 6. Alternatives

- A shorter syntax for a function as the last argument. `return` and `?` would still
  belong to the function and not to its caller.
- Detached tasks. Nothing would stop them, and their errors would be lost.
- Reject a clone of a value with a task. An interface or a closure can hide the task,
  and a value without the task is useful for other tasks.

## 7. Limits

There is no operation that waits for the task without canceling it. Use a channel.
WebAssembly has no threads, so a task that must run at the same time as its owner stops
the program there.
