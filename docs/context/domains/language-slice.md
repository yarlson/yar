# Language Slice

## Source Shape

- A source file starts with a package declaration.
- Entry builds require a `package main` root package with `main` returning
  `i32` or `!i32`.
- A package is one or more files in one directory that declare the same package
  name.
- Imports are explicit `import "path"` declarations immediately after the
  package clause.
- Import paths are slash-separated logical package names. Absolute paths,
  dot-prefixed paths, empty segments, and invalid identifier segments are
  rejected.
- A loaded package has `PackageId(origin, subpath)`, where the subpath is
  relative to one entry, path-dependency, pinned-git, or stdlib origin.
- `std/<package>` imports resolve exclusively to embedded stdlib. Other imports
  resolve in the importer origin: own packages, aliases declared by that
  origin, then error. Dependency aliases cannot be named `std`.
- Top-level declarations may be `struct`, `interface`, `enum`, `error`, `fn`, or
  receiver-style method declarations, optionally prefixed with `pub`.
- Top-level `struct` and `fn` declarations may declare explicit type
  parameters.
- Functions and methods have positional parameters and an explicit return type.
- A function may list service interfaces after its return type with
  `needs { ... }`. `pub` functions, `main`, and tests must list each service that
  they use; it is inferred for other functions.
- `test "name" (inputs) needs { ... } { ... }` blocks may appear in any file. Only the entry
  package's blocks run.
- `@derive(json)` may precede a struct declaration.
- `@derive(http)` and `@status` may precede an interface, and `@get`, `@post`,
  `@put`, `@patch`, and `@delete` its methods. `derive_http.rs` generates them.
- Return types may be prefixed with `!` to mark the function as errorable.
- `let` is not supported; local declarations use `:=` or `var`.

## Implemented Types

- `bool`
- `i32`
- `i64`
- `str`
- `void`
- `noreturn`
- `error`
- first-class errorable value types (`!T`)
- channel types (`chan[T]`)
- function types
- typed pointer types
- user-defined struct types
- user-defined interface types
- user-defined enum types
- fixed array types
- slice types
- map types

## Statements

- Block statements delimited by `{` and `}`
- `:=` bindings with inferred type from the assigned expression
- `var name Type`
- `var name Type = expr`
- Reassignment to an existing local, struct field, array index, slice index,
  dereferenced pointer, or map element
- Compound assignment: `+=`, `-=`, `*=`, `/=`, `%=` on non-map assignment
  targets. The target is evaluated exactly once.
- Map compound assignment is rejected because map lookup produces `!V`; use
  explicit lookup handling followed by ordinary map assignment.
- `if`, `else`, and `else if`
- `for { ... }`
- `for cond { ... }`
- `for init; cond; post { ... }`
- `break`
- `continue`
- `return`
- `match value { case Enum.Case { ... } ... [else { ... }] }`
- `spawn call(...)` inside a `taskgroup` or `race` body
- `provide { Service = value } { ... }`
- `assert condition` inside a `test` block
- Expression statements

## Expressions

- Local identifier lookup
- Package-qualified function calls such as `lexer.classify()`
- Method calls such as `user.display_name()`
- Interface method calls such as `writer.write(msg)`
- Integer literals with coercion into `i32` or `i64`; binary expressions on
  untyped literals stay untyped until a concrete type is required
- Character literals (`'a'`, `'\n'`) producing `i32` values
- String literals with `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, and `\$` escapes and
  `${expr}` interpolation
- Boolean literals
- `nil`
- Package-level `error Name` and `pub error Name` declarations
- Local `error.Name` and imported public `pkg.Name` expressions as general
  values and in return position
- Struct literals
- Enum case constructors such as `TokenKind.Ident`,
  `Expr.Name{text: "main"}`, and `Expr.Name("main")` for single-field cases
- Array literals
- Slice literals
- Map literals
- Anonymous function literals such as `fn(x i32) i32 { return x + 1 }`
- Function calls
- Function-value calls such as `f(1)`
- Explicit generic function calls such as `first[i32](values)`
- `taskgroup []R { ... }`
- `race T { ... }`
- Grouping with parentheses
- Field access
- Indexing
- Slicing with `s[i:j]`, `s[i:]`, and `s[:j]`
- Address-of with `&expr` on addressable values and composite literals
- Dereference with `*expr`
- Postfix error propagation with `expr?`
- Local error handling with `expr or |err| { ... }`
- Unary operators: `-`, `!`, `&`, `*`
- Bit operators: `&`, `|`, `^`, `<<`, `>>`, `>>>`
- Short-circuit boolean operators: `&&`, `||`
- Binary arithmetic: `+`, `-`, `*`, `/`, `%`
- Binary comparison: `<`, `<=`, `>`, `>=`, `==`, `!=`

## Semantic Rules

- Entry `main` must exist and return `i32` or `!i32`.
- Imported package references must stay qualified.
- Generic uses must supply explicit type arguments; the language does not infer
  them.
- The current generic system has no constraints.
- Generic structs and generic functions are supported, but enums are not
  generic.
- Methods cannot declare type parameters, and methods on instantiated generic
  types are not supported.
- Function literals declare explicit parameter and return types.
- Function literals capture outer locals lexically by value.
- Non-generic, non-`noreturn` top-level functions (and exported `pkg.name`
  functions) are values; package lowering rewrites each reference into a
  capture-free forwarding literal. Locals shadow function names.
- Captured outer locals are readable inside closures but are not assignable
  through the closure body in the current implementation.
- Methods are allowed only on named local struct types or pointers to named
  local struct types.
- Value receiver methods and pointer receiver methods are distinct; method
  calls require an exact receiver type match.
- Methods are not first-class values; `value.method` is rejected outside an
  immediate call.
- Interface declarations contain only method requirements.
- A concrete type satisfies an interface when the exact receiver type provides
  every required method with matching parameter, return, and errorability
  shape.
- Interface values may hold satisfying concrete values and support dynamic
  dispatch through the declared method set.
- Interface-to-interface coercion is only supported for the same exact
  interface type in the current implementation.
- Calling a zero-valued interface traps via `panic("nil interface method call")`.
- The import path's final segment is its package qualifier. Distinct imports
  with the same final segment are rejected as ambiguous.
- Bare user packages may share a name with a stdlib package. If no user package
  or declared alias resolves a bare known stdlib name, the diagnostic points to
  its required `std/...` spelling.
- Package lowering uses origin-safe canonical names, so equal logical package
  paths from different origins do not collide.
- Imported packages expose only `pub` top-level declarations.
- Struct fields are package-private by default; `pub field Type` exports one
  field. Same-package code may use all fields. External selector reads,
  assignments, compound assignments, and address-taking require a public field.
- If any struct field is private, struct-literal construction is restricted to
  the declaring package, including empty and public-field-only literals. There
  is no separate `opaque` keyword.
- Exported functions, interfaces, enums, methods, and public struct fields cannot
  expose non-exported local struct, interface, or enum types. Private fields may
  use private types.
- Generic struct instantiations preserve field visibility and the declaration
  package remains the owner.
- Function literals retain their defining function's package authority for
  private field access and literals.
- Enum payload fields are unchanged and inherently public; `pub` is not part of
  enum payload field syntax and produces a targeted parse diagnostic.
- Implicit zero initialization is checked at its source use. It applies to an
  initializer-free `var`, each omitted struct field, and an omitted fixed-array
  tail.
- `bool`, `i32`, `i64`, `str`, pointers, slices, interfaces, and channels have
  implicit zero values. Zero interfaces retain the nil-interface method-call
  trap; zero channels are closed, so send and receive return `error.Closed` and
  close is a no-op.
- Maps, function values, errors, and enums require explicit values. Empty map
  and slice literals are explicit constructors. Errorable values have no
  implicit zero and must be handled before ordinary binding.
- A positive-length array is implicitly zeroable only when its element type is.
  A zero-length array requires no element value.
- A struct is implicitly zeroable in a package only when every field type is
  recursively zeroable there and every private field belongs to that package.
  Owning packages may zero their own private and resource structs; importing
  packages cannot zero structs with private fields.
- Generic structs apply the same rule to instantiated field types while private
  field ownership remains with the generic declaration package.
- Explicit initializers, fully initialized arrays, and explicitly initialized
  struct fields do not require an implicit zero value for their value type.
- Duplicate top-level names are rejected package-wide, including across files.
- Import cycles are rejected.
- Enum case names must be unique within their enum.
- Payload field names must be unique within an enum case.
- Parameters cannot use `void`, `noreturn`, or an unknown type.
- Struct fields and array elements cannot use `void`, `noreturn`, or an
  unknown type.
- Slice elements cannot use `noreturn` or an unknown type. `[]void` is used by
  taskgroup result annotations.
- Enum payload fields cannot use `void`, `noreturn`, or an unknown type.
- Channel element types cannot use `void`, `noreturn`, first-class errorable
  types, unknown types, or another channel type.
- Pointer targets cannot use `void`, `noreturn`, or an unknown type.
- Direct recursive struct or enum containment is rejected, but recursive shapes
  through `*T` and `[]T` remain valid.
- `noreturn` functions cannot also be errorable, cannot use `return`, and must
  not fall through.
- Plain `error` is a valid parameter or return type for non-`main` functions.
- Non-`void` functions must return on every reachable path.
- `if` and `for` conditions must be non-errorable `bool` expressions.
- Arithmetic and relational operators require matching integer operands after
  literal coercion.
- `i32` and `i64` addition, subtraction, multiplication, and unary negation
  wrap to the operand width. Division and remainder trap on a zero divisor or
  the signed overflow pair `MIN` and `-1`.
- String `==` and `!=` compare by exact byte equality.
- String `+` concatenates two strings into a new heap-allocated string.
- String indexing `s[i]` returns the byte value at offset `i` as `i32`, with
  runtime bounds checking.
- String slicing `s[i:j]`, `s[i:]`, and `s[:j]` returns the byte substring as
  `str`, with runtime bounds checking. Omitted start defaults to `0`, omitted
  end defaults to `len(s)`.
- Equality and inequality are supported for integers, `bool`, `str`, `error`,
  same-typed pointers, same-typed channels, and pointer-vs-`nil`.
- Equality and inequality work for enums without payloads.
- `&`, `|`, `^`, `<<`, `>>`, and `>>>` take two operands of one integer type. A
  shift count outside the width is a runtime failure.
- `&&` and `||` require `bool` operands and evaluate the right operand only
  when needed.
- Unary `-` requires an integer operand.
- Unary `!` requires a `bool` operand.
- Address-of requires an addressable operand or a composite literal.
- Dereference requires a non-errorable pointer operand.
- Dereferencing `nil`, including through pointer-to-struct field access or
  assignment, terminates with `runtime failure: nil pointer dereference`.
- Field access requires a struct value, a known field, and either same-package
  ownership or a public field. Pointer-to-struct values are implicitly
  dereferenced for field access and assignment.
- Plain enum cases are values of their enum type.
- Payload enum cases are constructed with keyed field syntax and produce the
  enclosing enum type. Single-field payload cases also accept positional syntax:
  `Enum.Case(value)` is sugar for `Enum.Case{field: value}`.
- Indexing an array or slice requires an integer index and returns the element
  type.
- Indexing a map requires a key of the map's key type and returns `!V`,
  yielding `error.MissingKey` on absent keys.
- Slicing requires a slice or `str` value and integer bounds. Start and end
  bounds may be omitted: `s[i:]` defaults the end to `len(s)`, `s[:j]` defaults
  the start to `0`.
- `match` requires a non-errorable enum value, each arm must use a case from
  that same enum, and every case must be covered (or an `else` arm present).
- `taskgroup []R { ... }` is an expression of type `[]R`; the annotation must
  be a slice type.
- `spawn` is only valid inside the lexical body of a `taskgroup`, not inside a
  function literal nested under that body.
- `return` is not currently allowed inside a taskgroup body.
- A `noreturn` expression statement is not allowed inside a taskgroup body
  because it would bypass the mandatory join.
- `?` is not allowed inside a taskgroup body at the current function-literal
  depth because propagation would bypass the taskgroup join.
- `break` and `continue` may not exit through an enclosing loop outside the
  current taskgroup body.
- A spawned expression must be a call, and its return shape must match the
  taskgroup element type exactly, including `!T` vs `T`.
- A spawn target must be a named function or an immediately called inline
  function literal; arbitrary function values, builtins, and methods cannot be
  spawned.
- Spawn arguments and inline-literal captures move into the task. Interfaces,
  function values, and file resource structs cannot cross the boundary.
- Spawn results do not need to be share-safe because the taskgroup exposes
  them only after joining every task.
- Taskgroup results preserve spawn order.
- `taskgroup []!T` is valid and yields first-class errorable values that may be
  handled with `?` or `or |err| { ... }` after indexing or binding.
- Taskgroup and channel element sizes use a checked signed 64-bit runtime ABI.
- Payload bindings in `match` arms have a generated payload-struct type, and
  `_` ignores a payload.
- `nil` is valid only in pointer-typed contexts; `p := nil` is rejected because
  there is no pointer type to infer, and `nil` does not coerce to interfaces.
- Out-of-range fixed-array reads, assignments, and element address-taking trap
  with `runtime failure: array index out of range`.
- Out-of-range slice indexing and slicing trap at runtime.
- Map key types are restricted to `bool`, `i32`, `i64`, and `str`.
- Map value types cannot be `void`, `noreturn`, or an unknown type.
- `m[key] = value` inserts or replaces the entry for `key` in a map.
- `len` requires an array, slice, map, or `str` argument and returns `i32`.
- `append` requires `append([]T, T)` and returns `[]T`.
- `error.Name` resolves a declared error in the current package; `pkg.Name`
  resolves a public error in an imported package. Both produce `error` values
  and may be returned from compatible functions. Unknown spellings and private
  imported errors are rejected, while same-leaf declarations from different
  origins remain distinct.
- A raw errorable call cannot be used directly as a value; it must be returned
  directly, propagated with `?`, or handled with `or |err| { ... }`. First-
  class `!T` values produced by constructs such as taskgroup results may be
  handled later.
- `?` is only valid on `!T` or `error` expressions and only inside a function
  that can return an error.
- `or |err| { ... }` is only valid on `!T` or `error` expressions.
- The handler name in `or |err| { ... }` is scoped only to the handler block.
- When `or` is used on a value-producing `!T` expression, the handler block
  must terminate control flow.

## Builtins

- `print(str) void`
- `panic(str) noreturn`
- `len([N]T | []T | map[K]V | str) i32`
- `append([]T, T) []T`
- `has(map[K]V, K) bool`
- `delete(map[K]V, K) void`
- `keys(map[K]V) []K`
- `to_str(i32 | i64 | bool | str | error) str`
- `sb_new() i64` — create a string builder (opaque handle)
- `sb_write(i64, str) void` — append to builder
- `sb_string(i64) str` — extract built string, reset builder
- `sb_finish(i64) str` — extract built string and release the builder
- `sb_discard(i64) void` — release the builder without extracting
- `chan_new[T](i32) chan[T]` — create a bounded channel with explicit element
  type
- `chan_send(chan[T], T) !void` — send one value, `error.Closed` on a closed
  channel
- `chan_recv(chan[T]) !T` — receive one value, `error.Closed` on a closed and
  drained channel
- `chan_close(chan[T]) void` — close a channel

Builtins remain globally available and are not imported.

Three additional builtins (`chr`, `i32_to_i64`, `i64_to_i32`) are internal to
the standard library. User code accesses their functionality through the `conv`
package (`conv.byte_to_str`, `conv.to_i64`, `conv.to_i32`).

## Standard Library Surface

- Embedded stdlib packages currently include `strings`, `utf8`, `conv`, `sort`,
  `path`, `fs`, `io`, `process`, `env`, `stdio`, `net`, `http`, `url`,
  `json`, `sql`, `crypto`, `time`, `testing`, `cli`, and `verify`.
- `sort` currently still provides in-place ascending helpers:
  `strings([]str)`, `i32s([]i32)`, and `i64s([]i64)`.
- `path` is pure Yar code and provides `clean`, `join`, `dir`, `base`, and
  `ext` for host-style path manipulation.
- `fs` provides explicit-error text file and directory operations as the services
  `fs.Read` and `fs.Write`, and `fs.memory()` as both of them without a disk.
  They also provide streaming `File` handles through `open_read`, `open_write`,
  and `read` / `write` / `close` methods.
- `fs.Read.read_dir` returns `[]fs.DirEntry`, where `DirEntry` has `name str` and
  `is_dir bool`.
- `fs.Read.stat` returns `!fs.EntryKind`, where `EntryKind` cases are `File`,
  `Directory`, and `Other`.
- Host filesystem failures surface through ordinary `error` values using stable
  names: `NotFound`, `PermissionDenied`, `AlreadyExists`, `CrossDevice`, `InvalidPath`,
  `InvalidArgument`, `Closed`, and `IO`.
- `io` defines stream interfaces (`Reader`, `Writer`, `Closer`,
  `ReadCloser`, `WriteCloser`, and `ReadWriter`) plus `copy`, `read_all`, and
  `close_quiet`.
- `env.Read.args()` returns `[]str`. Child execution requires explicit
  source-level timeouts and a share-safe cancellation signal; captured runs
  also require independent bounded stdout/stderr caps.
- `process.Result` has `exit_code i32`, `stdout str`, and `stderr str`.
- `env.Read.lookup(str)` returns `!str`.
- `stdio.Out.eprint(str)` writes to stderr and returns `void`. `stdio.Out.write(str)`
  writes to stdout and returns `!void`.
- `net` provides TCP networking primitives for listening, accepting,
  connecting, reading, writing, closing, inspecting addresses, setting
  per-operation timeouts and fixed deadlines, and DNS resolution. It also
  provides `Conn` and `Listener` wrapper structs with methods that satisfy the
  `io` stream interfaces.
- `http` provides bounded HTTP/1.1 server connections over `net`. The package
  incrementally parses strict request framing, applies fixed exchange
  deadlines, validates response headers, and leaves accept loops and
  concurrency explicit in user code. Its router adds method-aware path
  patterns with decoded parameters, `404`/`405` handling, and conflict checks.
- `url` provides percent-encoding and ordered form-query parsing.
- `json` provides a public `Value` enum with strict parsing, validated compact
  encoding, and typed accessors.
- `time` provides nominal wall-clock, monotonic, and duration values, checked
  arithmetic, sleep, strict UTC calendar conversion, and RFC 3339 text.
- Host process/environment failures surface through ordinary `error` values
  using stable names: `NotFound`, `PermissionDenied`, `InvalidArgument`, and
  `IO`.
