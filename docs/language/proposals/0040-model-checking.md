# Proposal: Model Checking

Status: accepted

Implementation: implemented

## 1. Summary

`std/verify` checks a property in every state that a model can reach.

## 2. Motivation

A lock, a retry, or an order of messages fails in one rare sequence of steps. A
unit test covers the sequences that its author thought of, and a property test
covers random ones.

## 3. User-Facing Examples

```yar
import "std/verify"

fn is_exclusive(lock Lock) bool {
    return lock.at[0] != 2 || lock.at[1] != 2
}

test "only one worker is inside" {
    assert verify.always[Lock](verify.Model[Lock]{
        start: []Lock{Lock{at: []i32{0, 0}}},
        next: lock_steps,
        key: fn(lock Lock) str { return "${lock.at[0]}${lock.at[1]}" },
    }, is_exclusive) == ""
}
```

## 4. Semantics

A model gives its start states, the steps from a state, and a key that names a
state. The search is breadth-first, so a counterexample is as short as possible.
The four properties are `always`, `never_stuck`, `can_reach`, and `eventually`.

Each function returns a report in a string, and an empty string means that the
property holds. A test then needs only `assert`, and a failure shows the steps.
An unfinished search is not a pass.

The package is ordinary Yar with generic functions. It needs no language
feature and no runtime function, so `yar test` can skip a passed check.

## 5. Alternatives

- Derive the key from the state. A key function also merges states that differ
  only in a detail, and it needs no new derive.
- Return an enum. Enums cannot be generic or compared, so a test would need a
  `match`.

## 6. Limits

- There is no fairness, so `eventually` fails when a step can be put off for
  ever.
- There is no reduction by symmetry, except through the key.
- The model is not connected to the program that it describes.
