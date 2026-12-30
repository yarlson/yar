# Proposal: Simulated Clock

Status: accepted

Implementation: implemented

## 1. Summary

`time.simulated_clock` lets a test run tasks that sleep, race, and time out
without real delay and with the same result every time. Services can cross into
tasks when a copy acts like the original.

## 2. Motivation

The manual clock moved when any task slept, so two tasks could not wait at the
same time. A service could not cross `spawn` at all, so code with tasks had to use
the host clock, and its tests were slow or depended on luck.

## 3. User-Facing Examples

```yar
test "gives up after an hour" {
    provide { time.Clock = time.simulated_clock(start) } {
        assert is_too_slow(fetch())
    }
}
```

## 4. Semantics

- Time moves only when every task is blocked. It moves to the earliest sleep and
  wakes one task. Equal times follow the order of the spawns.
- A task that was woken but does not run yet counts as running.
- Host I/O and the host clock count as running.
- An interface value can cross into a task when every type that the program uses
  as the interface has only plain values and channels. The error names a type
  that breaks the rule.

## 5. Implementation

`simulation.rs` counts the tasks and keeps, for each blocked task, a test that
tells if it could go on. A task that blocks or ends runs these tests, and moves
the time when none is ready. The checker collects the types behind each interface
and checks the spawn boundaries last. Lowering clones the services of a spawned
call.

The bookkeeping costs about 5% in a program that only passes values through
channels.

## 6. Alternatives

- Advance the host clock faster. Results still depend on the scheduler.
- A marker on share-safe interfaces. It is new syntax, and every library would
  need it.

## 7. Limits

Tasks that do not sleep run in parallel, so their order is free. A deadlock still
hangs. Network deadlines use the host clock.
