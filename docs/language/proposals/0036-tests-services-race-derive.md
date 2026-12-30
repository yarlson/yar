# Proposal: Test Blocks, Services, Race, and Derives

Status: accepted

Implementation: implemented

## 1. Summary

Add `test` blocks with `assert` and generated inputs, `needs`/`provide`
services, `race` with cancellation, string interpolation, and `@derive(json)`.
`yar new` creates a project that uses them.

## 2. Motivation

Tests needed a separate file, a `*testing.T` parameter, and a typed assertion
call. Code that read files or the clock could not be tested without the host.
A time limit needed a channel protocol, and a losing task could not be stopped.
Each JSON type needed handwritten conversion in both directions.

## 3. User-Facing Examples

```yar
fn page_size() i64 needs { fs.Files } {
    text := fs.Files.read_file("page_size") or |err| {
        return 25
    }
    return conv.to_i64(len(text))
}

test "default page size" {
    provide { fs.Files = fs.memory() } {
        assert page_size() == 25
    }
}

test "sorting keeps the length" (items []i32) {
    assert len(sorted(items)) == len(items)
}
```

Invalid:

- `page_size()` where `fs.Files` is not bound: the diagnostic names the service.
- `test "x" (m map[str]i32) { ... }`: the input type has no generator.
- `race void { ... }`: there is no result to yield; use `!void`.
- `@derive(json)` on a struct with a function field: it has no JSON form.

## 4. Semantics

`docs/YAR.md` defines the current behavior. The main guarantees are:

- a service is resolved at compile time and has no runtime lookup;
- `race` joins every task before it yields;
- a derived decoder rejects a missing member unless the field is a pointer;
- property inputs are deterministic, and shrinking keeps only inputs that fail.

## 5. Type Rules

Services are interfaces, and `provide` uses ordinary interface satisfaction.
Race tasks return the race type exactly. An interpolated expression has a type
that `to_str` accepts. Derived fields use a fixed set of types.

## 6. Grammar / Parsing Shape

`test`, `assert`, `needs`, `provide`, and `race` are contextual words. `@` is a
new token. `${` is special in string literals, and `\$` escapes it. A `(` or `[`
at the start of a line begins a new statement.

## 7. Lowering / Implementation Model

Interpolation is rewritten in the lexer. Test blocks, `provide`, and `race` are
desugared in the parser. Services become trailing interface parameters in
package lowering. Derives generate Yar source that the parser reads. `race` adds
the runtime function `yar_race_wait` and changes runtime ABI 6 to ABI 7.

## 8. Interactions

- A service with state behind it cannot cross into a task. Proposal 0044 has the
  rule.
- Function values capture their services and keep an ordinary function type.
- Cancellation reaches taskgroups that a canceled task started.
- Test blocks of imported packages do not run.

## 9. Alternatives Considered

- Library-only assertions: they cannot show the source or both operands.
- Services as explicit parameters everywhere: this works today, but each layer
  between the caller and the user must repeat them.
- Stopping loser threads: this can leave locks and collector state broken.
- User-defined macros for derives: far more surface than one closed set.

## 10. Complexity Cost

Five contextual words, one token, one escape, and one runtime function. The
checker and code generator see mostly existing constructs.

## 11. Why Now?

The language can write JSON services. Testing them and limiting their waits was
the largest remaining friction.

## 12. Open Questions

None that change the contract. A replay seed is not needed while inputs are
deterministic.

## 13. Decision

Accepted. The user chose capability over a minimal surface.

## 14. Acceptance and Implementation Checklist

- [x] lexer, parser, lowering, checker, and code generation
- [x] runtime cancellation and ABI 7 bundle manifests
- [x] fixtures: `test_blocks`, `test_blocks_fail`, `services`, `race`,
  `derive_json`, `string_interpolation`, `error_return`, `shadowing`
- [x] diagnostics, CLI, and runtime unit tests
- [x] `testdata/syntax_surface`
- [x] public, internal, and derived documentation
