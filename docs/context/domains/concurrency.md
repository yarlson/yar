# Concurrency

## Surface

- `taskgroup []R { ... }` is an expression that runs spawned calls
  concurrently and yields a result slice in spawn order.
- `spawn call(...)` as a statement is valid only inside the lexical body of a
  `taskgroup`. As an expression it is valid everywhere, and gives a `task`.
- `chan[T]` is a builtin bounded channel type.
- Channel builtins are `chan_new[T](capacity)`, `chan_send(ch, value)`,
  `chan_recv(ch)`, and `chan_close(ch)`.

## Taskgroup Rules

- The taskgroup annotation must be a slice type. Current code uses:
  - `taskgroup []T` for ordinary task results
  - `taskgroup []!T` for per-task errorable results
  - `taskgroup []void` when tasks return no value
- Each `spawn` target must be a call expression whose return shape matches the
  taskgroup element type.
- A spawn target must be a named function or an immediately called inline
  function literal. Arbitrary function values, builtins, and methods are not
  valid spawn targets.
- A direct host-intrinsic spawn also needs a task wrapper. Only `fs.read_file`
  currently has one; other host calls can be made from an inline literal.
- Spawn arguments and captures are owned by the task. The ownership check rejects
  a view or a borrowed value, so tasks never share a slice, map, or pointer.
- Function values and file resource structs, and values that contain them, cannot
  cross a spawn boundary. An interface crosses when every type that the program
  uses as it has only plain values and channels. The checker decides this after
  all bodies.
- Spawn result types are unrestricted by share-safety because results become
  visible to the parent only after the taskgroup joins.
- A `spawn` statement is rejected outside a taskgroup body.
- A `spawn` statement is also rejected inside a function literal nested under a taskgroup
  body. A nested closure may create and use its own inner taskgroup instead.
- `return` is rejected inside a taskgroup body in the current implementation.
- A `noreturn` expression statement is rejected inside a taskgroup body because
  it would make the mandatory join unreachable.
- `?` is rejected at the taskgroup body's current function-literal depth
  because propagation would return before the taskgroup join. A nested
  function literal may use `?` for its own errorable return.
- `break` and `continue` may be used for loops nested inside the taskgroup
  body, but may not jump out through an enclosing loop outside the taskgroup.
- Taskgroup bodies execute sequentially, but each `spawn` starts work
  immediately on one native thread. Tasks may overlap with later statements in
  the same body.
- The final result slice preserves spawn order, not completion order.

## Race and Cancellation

- `race T { ... }` lowers to a taskgroup over `[]T` that waits with
  `yar_race_wait` and indexes the single returned element.
- Each taskgroup owns a scope with a canceled flag and a link to the scope of the
  task that created it. A task is canceled when its scope or any ancestor is.
- `yar_race_wait` waits for the first finished task, cancels the scope, joins
  every task, and returns the winner's slot.
- Cancellation sets the flag, then wakes sleepers and channel waiters under the
  locks that they check it with. Socket waits and child-process waits poll it.
- Results: `sleep` gives `time.Canceled`; channel and socket operations give
  `error.Closed`; child processes are terminated.
- Cancellation never stops a thread. A task that only computes delays the join.

## Owned Tasks

- `task` is a builtin move-only type. `yar_task_start` makes a taskgroup with one
  `void` task, and the value is a pointer to that group.
- The drop glue calls `yar_task_release`, which cancels the scope, joins the task,
  and frees the group. The null value owns no task.
- The clone glue stores null, so a clone never owns the task. Interface values and
  closures can hide a task from the checker, and their clone glue acts the same.
- The scope of the task is a child of the scope of the task that started it.
- A `task` can enter another task. A task that drops its own handle would wait for
  itself, so `yar_task_release` stops the program in that case.
- On WebAssembly, an owned task has the limits of a race: a sleep that would keep its
  owner from running is a fatal error.

## Value Boundary

- Spawn arguments and captures move into the task's context block. Strings and
  channels are the only shared values; both count their owners atomically.
- Bare `i64` values are treated as scalars. The checker cannot distinguish an
  ordinary integer from a raw runtime or OS handle represented as `i64`, so
  such handles are not rejected by this boundary.
- Runtime-backed `i64` handles are validated against a kind-tagged registry and
  their mutable state is synchronized. This prevents handle-derived invalid
  dereferences and serializes registered state, but does not provide
  compile-time handle provenance or make raw handles part of the share-safe
  source model.

## Error Model Integration

- `taskgroup []!T` produces a slice of first-class errorable values.
- After the taskgroup expression has joined, `?` and `or |err| { ... }` operate
  on its errorable results after indexing or binding, not just on direct
  errorable calls.
- Raw errorable call expressions are still not generally storable or passable;
  they must still be returned directly, propagated, or handled immediately.

## Channels

- `chan[T]` element types may not be `void`, `noreturn`, a first-class
  errorable type `!U`, or another `chan[U]`.
- Taskgroup and channel element sizes cross the compiler/runtime boundary as
  signed 64-bit values and are checked before host-size conversion.
- Channels are identity-comparable with `==` and `!=`.
- `chan_send` returns `!void` and uses `error.Closed` when the channel has
  been closed.
- `chan_recv` returns `!T` and uses `error.Closed` when receiving from a
  closed and drained channel.
- `chan_close` closes the channel and is non-errorable.
- Channels are FIFO and bounded; send blocks while the buffer is full and recv
  blocks while it is empty and still open.
- A channel is an allocation that counts its owners. The last owner frees its
  synchronized state and the values that are still buffered.

## Runtime Notes

- The current implementation creates one native OS thread immediately for
  each successful `spawn`; it does not use a thread pool or M:N scheduler.
- Taskgroup and channel helpers live in `crates/yar-runtime` for native build
  paths.
- Runtime bundles carry the target's ordered native-library requirements;
  Linux GNU bundles include `pthread`, while Darwin uses its own Rust
  static-library contract.
- The portable native-thread runtime supports Linux, macOS, and Windows GNU.
  CI executes the taskgroup, channel, share-safety, filesystem, and memory
  fixtures on Windows rather than only cross-compiling them.
- WebAssembly has no threads. `tasks.rs` queues each task there. A join, a wait on
  a condition, or a sleep starts queued tasks on the stack of the code that waits.
  A wait that nothing can end is a fatal error. In a `race`, the first task that
  ends cancels the others, and a sleep that could change the order is a fatal
  error.
- A task owns its context block: the argument and capture values move into it,
  and the task entry consumes them. The taskgroup frees the block.
- Task counts use checked updates; exhaustion or inconsistent decrement is a
  deterministic runtime failure rather than a wraparound.
- The mandatory taskgroup wait consumes and reclaims its compiler-internal
  handle after taking ownership of the tasks to join.
- A successful send moves the value into the buffer. When the channel is closed,
  the sender keeps the value, and generated code drops it.
- Runtime stdout and stderr writes are atomic per call. Fatal paths omit their
  diagnostic whenever any task is unjoined, then immediately terminate the
  whole process without waiting for output, shutdown handlers, or other tasks.
  A single-threaded fatal path still writes its diagnostic when the stderr lock
  is immediately available.
- Network close removes the handle from the runtime registry, wakes blocked
  accept/read/write operations with `error.Closed`, and waits for cleanup. File
  close is non-interrupting and has no implicit durability sync. String-builder
  handles have no close operation and remain registered for the process
  lifetime.

## Simulated Time

`crates/yar-runtime/src/simulation.rs` moves simulated time when all tasks are
blocked. Every blocking task operation must go through `simulation::blocking`
with a test that tells when it can go on. A blocking operation without it counts
as running, and simulated time then waits for it. Do not hold a channel lock when
you call `blocking`, because the tests take that lock.
