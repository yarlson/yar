package main

import "std/verify"

// Two workers take a lock before they enter. at is 0 outside, 1 waiting, and 2
// inside. A broken lock lets a worker enter without a look at the other one.
struct Lock {
    at []i32
    broken bool
}

fn moved(lock Lock, worker i32, to i32) Lock {
    next := clone(lock)
    next.at[worker] = to
    return next
}

fn lock_steps(lock Lock) []verify.Step[Lock] {
    steps := []verify.Step[Lock]{}
    for i := 0; i < 2; i += 1 {
        at := lock.at[i]
        if at == 0 {
            steps = append(steps, verify.Step[Lock]{action: "${i} waits", state: moved(lock, i, 1)})
        }
        if at == 1 && (lock.broken || lock.at[1 - i] != 2) {
            steps = append(steps, verify.Step[Lock]{action: "${i} enters", state: moved(lock, i, 2)})
        }
        if at == 2 {
            steps = append(steps, verify.Step[Lock]{action: "${i} leaves", state: moved(lock, i, 0)})
        }
    }
    return steps
}

fn lock_model(broken bool) verify.Model[Lock] {
    return verify.Model[Lock]{
        start: []Lock{Lock{at: []i32{0, 0}, broken: broken}},
        next: lock_steps,
        key: fn(lock Lock) str { return "${lock.at[0]}${lock.at[1]}" },
        max_states: 0,
    }
}

fn is_exclusive(lock Lock) bool {
    return lock.at[0] != 2 || lock.at[1] != 2
}

// A counter adds 1, 2, or both, up to a limit.
fn counter(limit i32, move adds []i32, max_states i32) verify.Model[i32] {
    return verify.Model[i32]{
        start: []i32{0},
        next: fn(at i32) []verify.Step[i32] {
            steps := []verify.Step[i32]{}
            for i := 0; i < len(adds); i += 1 {
                if at + adds[i] <= limit && at + adds[i] >= 0 {
                    steps = append(steps, verify.Step[i32]{action: "add ${adds[i]}", state: at + adds[i]})
                }
            }
            return steps
        },
        key: fn(at i32) str { return to_str(at) },
        max_states: max_states,
    }
}

fn main() i32 { return 0 }

test "only one worker is inside" {
    assert verify.always[Lock](lock_model(false), is_exclusive) == ""
}

test "a broken lock lets two workers in" {
    assert verify.always[Lock](lock_model(true), is_exclusive) == "the condition is false after:\n        start: 00\n        0 waits: 10\n        0 enters: 20\n        1 waits: 21\n        1 enters: 22"
}

test "the lock never gets stuck" {
    assert verify.never_stuck[Lock](lock_model(false), fn(lock Lock) bool { return false }) == ""
}

test "a worker can always get in, but can also wait for ever" {
    inside := fn(lock Lock) bool { return lock.at[1] == 2 }
    assert verify.can_reach[Lock](lock_model(false), inside) == ""
    assert verify.eventually[Lock](lock_model(false), inside) == "the goal can be avoided for ever after:\n        start: 00\n        then: 10\n        then: 20\n        and then again: 00"
}

test "a counter gets stuck above its goal" {
    is_ten := fn(at i32) bool { return at == 10 }
    assert verify.never_stuck[i32](counter(10, []i32{1, 2}, 0), is_ten) == ""
    assert verify.eventually[i32](counter(10, []i32{1, 2}, 0), is_ten) == ""
    assert verify.can_reach[i32](counter(10, []i32{1, 3}, 0), is_ten) == ""
    assert verify.never_stuck[i32](counter(10, []i32{4}, 0), is_ten) == "no step is possible after:\n        start: 0\n        add 4: 4\n        add 4: 8"
    assert verify.eventually[i32](counter(10, []i32{4, 6}, 0), is_ten) == "the goal is not reached, and no step is possible, after:\n        start: 0\n        add 4: 4\n        add 4: 8"
    assert verify.can_reach[i32](counter(10, []i32{4, 6}, 0), is_ten) == "the goal is out of reach after:\n        start: 0\n        add 4: 4\n        add 4: 8"
}

test "a search that stops early is not a pass" {
    fine := fn(at i32) bool { return true }
    unknown := "stopped after 5 states, so the result is unknown; raise max_states or make the model smaller"
    assert verify.always[i32](counter(10, []i32{1}, 5), fine) == unknown
    assert verify.never_stuck[i32](counter(10, []i32{1}, 5), fine) == unknown
    assert verify.can_reach[i32](counter(10, []i32{1}, 5), fine) == unknown
    assert verify.eventually[i32](counter(10, []i32{1}, 5), fn(at i32) bool { return at == 10 }) == unknown
    assert verify.always[i32](counter(10, []i32{1}, 11), fine) == ""
}

test "a model needs a start state" {
    model := verify.Model[i32]{
        start: []i32{},
        next: fn(at i32) []verify.Step[i32] { return []verify.Step[i32]{} },
        key: fn(at i32) str { return to_str(at) },
    }
    assert verify.always[i32](model, fn(at i32) bool { return true }) == "the model has no start state"
}
