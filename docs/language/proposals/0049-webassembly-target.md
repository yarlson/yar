# Proposal: WebAssembly Target

Status: accepted

Implementation: implemented

## 1. Summary

`YAR_OS=wasi YAR_ARCH=wasm yar build` writes a WebAssembly module for hosts that
support WASI preview 1.

## 2. Motivation

One module runs on each operating system and processor, and the host decides
which files the program can use.

## 3. User-Facing Examples

```sh
YAR_OS=wasi YAR_ARCH=wasm yar build main.yar -o main.wasm
```

## 4. Semantics

- Programs, the standard library, and memory checks behave as on other targets.
- The target has no threads. A task starts when its taskgroup or `race` waits for
  it, or when running code waits on a channel or sleeps. It runs up to its end
  on the stack of the code that waits.
- If all started tasks wait and no other task can start, the program stops with a
  runtime failure. The same occurs when a `race` result would need a switch
  between two started tasks.
- Outside a `race`, a sleep does not order the effects of different tasks. A task
  that sleeps continues only after the tasks that started during its sleep end.
  Use channels when the order is important.
- The target has no sockets, child processes, or file locks. These calls return
  errors. `std/sql` opens only `:memory:`, because without a lock two programs
  could damage one database file.
- The host must give access to a directory before a program can use its files.
- `yar run` and `yar test` do not support the target.

## 5. Implementation

The compiler selects the triple `wasm32-wasip1`, 4-byte pointers, and the entry
symbol of the target. The runtime archive contains the C library that comes
with the Rust target, so programs link without a WASI SDK.

## 6. Alternatives

- WebAssembly threads. Few hosts support them, and WASI preview 1 has no standard
  way to start one.
- A compiler pass that lets a task stop and continue. It changes all generated
  code for one target. The runtime failure keeps this option open.
