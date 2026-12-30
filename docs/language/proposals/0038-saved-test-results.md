# Proposal: Saved Test Results

Status: accepted

Implementation: implemented

## 1. Summary

`yar test` skips a test that passed before when no code that it can reach has
changed.

## 2. Motivation

A small edit reran every test. Property tests run 200 cases each, so the wait
grew with the project and not with the edit.

## 3. User-Facing Examples

```
$ yar test
PASS: adds numbers (cached)
PASS: rounds up

2 passed, 0 failed
```

`yar test --fresh` runs every test.

## 4. Semantics

The compiler hashes the generated code that a test reaches: functions, function
values, interface tables, types, and constants. The hash replaces global names
with their order of discovery, because an unrelated edit renumbers them. It
leaves out the text of a failing `assert`, which holds the line number.

A test has no hash when it can reach a runtime function that observes or changes
something outside the program, or that depends on scheduling. The compiler keeps
a list of the runtime functions that are safe, so a function that is not on the
list prevents a skip.

Only a passed test is saved. The saved file also holds a hash of the runtime
archive, the C compiler version, and its name. A different value discards all
results.

## 5. Alternatives

- Hash the source files. One edit then reruns every test in the project.
- Save the output of each test. A test that prints would then be skipped, but
  its output would need its own storage and order.

## 6. Limits

- The code generator processes the whole program on each run. Only the tests are
  skipped, and the C compiler is skipped when no test has to run.
- Adding or removing an error name can rerun tests that convert an error to
  text, because error codes are numbered for the whole program.
- A test that is slow enough to hit the time limit can pass once and be skipped
  after that.
