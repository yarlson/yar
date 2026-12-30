# Proposal: Bit Operators

Status: accepted

Implementation: implemented

## 1. Summary

Integers have `&`, `|`, `^`, `<<`, `>>`, `>>>`, their assignment forms, and
hexadecimal literals.

## 2. Motivation

Hashes, encryption, and binary formats need them. Without them, such code had to
be in the runtime.

## 3. User-Facing Examples

```yar
low := value & 0xff
turned := x << 7 | x >>> 25
```

## 4. Semantics

- Both operands have the same type, `i32` or `i64`.
- `>>` keeps the sign, and `>>>` fills with zeros, because Yar has no unsigned
  types.
- A shift count outside the width is a runtime failure.
- `&` and the shifts bind like `*`, and `|` and `^` bind like `+`, so a comparison
  with a mask needs no parentheses.

## 5. Implementation

The operators become single LLVM instructions. A constant shift count needs no
check.

## 6. Alternatives

- Functions such as `bits.and(a, b)`. Long formulas become hard to read.
- Take the shift count modulo the width. It hides mistakes.

## 7. Limits

There is no operator for bitwise not. Use `x ^ -1`.
