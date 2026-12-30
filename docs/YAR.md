# YAR

This document tracks the language that the compiler implements today.

It is intentionally descriptive, not aspirational. If the compiler and this
document disagree, the compiler is the source of truth and this file should be
updated.

## Scope

- Multi-file packages
- Entry `package main` plus imported packages
- Top-level `struct`, `interface`, `enum`, `error`, and `fn` declarations, with optional `pub`
- `test` blocks, property tests, services, `race`, `@derive(json)`,
  `@derive(cli)`, `@derive(http)`, and `@derive(sql)`
- Explicit generic structs and functions
- Function types and anonymous function literals
- Native code generation through LLVM IR, with an installed LLVM library or with
  `clang`, which also links (overridable via `CC` environment variable)
- Cross-compilation via `YAR_OS` and `YAR_ARCH` environment variables, including
  WebAssembly (`wasi`/`wasm`)

Current implementation note: the shipped CLI is the Rust 2024 `yar` binary from
`crates/yar-cli`. It supports `new`, `check`, `emit-ir`, `build`, host `run`, host
`test`, `init`, and dependency manifest, lock, fetch, and update commands. The
Rust compiler path produces a checked program after semantic analysis; `check`
stops there, while code-producing commands explicitly invoke LLVM emission.
The shared `crates/yar-process-control` boundary applies typed tool-start
errors, absolute deadlines, and descendant containment to external build, test,
and Git processes.
It enforces package export visibility for imported declarations and exported
API types, and its LLVM emitter has clang-accepted coverage for
every current `testdata/**/main.yar` entry program, including host-backed `fs`,
`process`, `env`, `stdio`, and `net` runtime calls. Native paths link a Rust
runtime bundle. `YAR_RUNTIME_BUNDLE` selects a directory containing a strict
`yar-runtime.toml` manifest and one static archive. The CLI validates the target
triple, bundle format, runtime ABI, compiler compatibility epoch, archive path,
and ordered system-library list before invoking `clang`. Packaged compilers
discover `runtimes/<target-triple>/` beside the executable; source-tree host
builds use the same checked-in manifests with a Cargo-built archive. Cross
builds require a matching explicit or installed bundle. Native builds use the
Rust runtime only.

## File Shape

A valid entry package:

- starts with `package main`
- may contain one or more `.yar` files in the same directory
- may contain zero or more `import "path"` declarations after the package clause
- contains zero or more top-level `struct` declarations
- contains zero or more top-level `interface` declarations
- contains zero or more top-level `enum` declarations
- contains zero or more top-level `error` declarations
- contains zero or more top-level `fn` declarations
- contains zero or more top-level `test` blocks
- must define `main`

Imported packages:

- use `import "path"` with slash-separated package paths
- must declare a package name matching the final import path segment
- may expose top-level `struct`, `interface`, `enum`, `error`, and `fn` declarations with `pub`
- use the reserved `std/<package>` namespace for embedded standard-library
  packages; these imports bypass project and dependency lookup
- otherwise resolve within the importing source origin: same-origin packages →
  aliases declared directly by that origin → error
- cannot share a final path segment with another distinct import in the same
  package, because that segment is the source qualifier

The compiler identifies a loaded package as `PackageId = (source origin,
source-relative subpath)`. The entry tree, each path dependency, each pinned git
source, and embedded stdlib are distinct origins. Import strings and dependency
aliases are bindings into that identity space; they are not package identity.
Package graphs, lowering, and cycle checks retain `PackageId`, and lowered
symbols use origin-safe canonical names.

`main` must return either:

- `i32`
- `!i32`

## Comments

The lexer supports line comments:

```
// this is a comment
```

## Types

Implemented types:

- `bool`
- `i32`
- `i64`
- `str`
- `void`
- `noreturn`
- `error`
- typed pointer types such as `*Node` and `*[4]i32`
- user-defined `struct` types
- user-defined `interface` types
- instantiated generic struct types such as `Box[i32]`
- user-defined `enum` types
- fixed-size array types such as `[4]i32` and `[3]User`
- slice types such as `[]i32` and `[]User`
- map types such as `map[str]i32` and `map[i32]bool`
- channel types such as `chan[i32]`
- function types such as `fn(i32) i32` and `fn(str) !i32`

### Error-Related Types

- `!T` means either a success value of type `T` or an error.
- `!void` is valid and represents an operation that either succeeds or returns an error.
- Plain `error` is also a valid type for non-`main` functions, parameters, locals, and fields.
- The compiler also produces first-class `!T` values for taskgroup results such as `taskgroup []!i32 { ... }`.

Current restrictions:

- parameters cannot use `void`
- parameters cannot use `noreturn`
- functions cannot use `!noreturn`
- functions cannot use `!error`
- struct fields cannot use `void`
- struct fields cannot use `noreturn`
- array elements cannot use `void`
- array elements cannot use `noreturn`
- slice elements cannot use `noreturn`
- `[]void` is valid and is primarily used as a taskgroup result type
- channel elements cannot use `void`
- channel elements cannot use `noreturn`
- channel elements cannot use first-class errorable types such as `!i32`
- channel elements cannot use another `chan[U]`
- enum payload fields cannot use `void`
- enum payload fields cannot use `noreturn`
- pointer targets cannot use `void`
- pointer targets cannot use `noreturn`
- direct recursive struct or enum containment is rejected, but recursive shapes through pointers are valid

## Memory Management

Yar has no garbage collector and no `free`. Every value has one owner, and the
compiler frees the value when its owner ends. The compiler rejects programs
that would use freed memory.

### Values that copy and values that move

- `bool`, `i32`, `i64`, and `error` copy.
- `str` and `chan[T]` share their data. A copy adds an owner, and the last owner
  frees the data.
- Slices, maps, pointers, interfaces, and function values move: they have
  exactly one owner.
- An array, struct, or enum moves when any part of it moves. Otherwise it
  copies.

```yar
names := []str{"ada"}
team := names            // the slice moves to team
print(names[0])          // error: "names" was moved on line 2
```

`clone(value)` makes an independent deep copy of any value.

### Parameters

A parameter borrows its argument: the caller keeps the value. The function can
read it, and can change what a slice, map, or pointer refers to. It cannot keep
it. A parameter with `move` takes the value.

```yar
fn total(values []i32) i32 {              // borrows
    sum := 0
    for i := 0; i < len(values); i += 1 {
        sum += values[i]
    }
    return sum
}

fn new_team(move members []str) Team {    // takes
    return Team{members: members}
}
```

- Receivers accept `move` too: `fn (move t Team) close()`. A call through an
  interface borrows its receiver, so such a method cannot satisfy an interface.
- Interface methods accept `move` parameters. A method and the interface method
  that it satisfies must agree.
- Function literals and function types always borrow their arguments.
- A result is always owned by the caller. To return a borrowed value, return
  `clone(value)` or declare the parameter with `move`.
- A function cannot assign to a borrowed parameter that moves, or change a
  field of a struct that it borrows by value, also not through `&param`. Pass a
  pointer to the owner for that.

### Views

Binding a field, an element, or a part of another value does not move it. The
new local is a view, and the owner keeps the value.

```yar
first := team.members[0:1]                 // a view
team.members = append(team.members, "bob")
print(first[0])                            // error: "first" views "team", which changed on line 2
```

- A view is valid until its owner changes, moves, or ends. Only a later use of
  the view is an error.
- A view can read a different place on each path: `if long { best = b }`. It
  becomes invalid when any of them changes.
- A view cannot be returned, stored, sent, or captured by a function value that
  outlives it. Use `clone`.
- An assignment can move the value that it replaces, so
  `s.items = append(s.items, x)` works through a pointer. This includes map
  entries: `m[k] = append(m[k]?, x)`. The rest of the new value cannot use the
  old one.
- A match payload names memory in the matched value, so `node.left = nil` in an
  arm changes that value. The payload of a map entry is a view: store a new
  value in the map to change it.
- An argument, an index, or a function value cannot change what another part of
  the same call or expression uses. Store it in a local first.

### Pointers

`&x` borrows `x` when it is an argument or initializes a local. When something
must own the pointer, such as a result, a field, or an element, `x` moves to the
heap. `&T{...}` creates an owned heap value.

```yar
fn new_counter() *Counter {
    counter := Counter{count: 0}
    return &counter                        // counter moves to the heap
}
```

A pointer owns its target, so a list or a tree frees all its nodes. A structure
in which two nodes point to the same node needs indexes or keys instead.

### Runtime behavior

- Values are freed at the end of their scope, in reverse order, and also when
  `return`, `break`, `continue`, or `?` leaves the scope.
- Assigning to a variable, field, element, or map entry frees the old value.
- Allocation failure is an unrecoverable runtime failure, not a YAR `error`.
- `YAR_MEMORY_CHECK=1` makes a program stop with an error on a leak or a double
  free. It keeps freed memory, so use it only in tests.

## Generics

The current implementation supports a narrow explicit generic system:

```
struct Box[T] {
    value T
}

fn first[T](values []T) T {
    return values[0]
}

fn main() i32 {
    box := Box[i32]{value: first[i32]([]i32{7, 9})}
    return box.value
}
```

Current generic rules:

- generic declarations are supported on top-level `struct` and `fn`
- every use site must supply explicit type arguments
- type arguments are ordinary Yar types such as `i32`, `str`, `[]User`, or `Box[i64]`
- generic structs may be used in fields, parameters, returns, locals, and literals
- generic functions may be called across packages with explicit type arguments
- instantiations are monomorphized before semantic checking and code generation
- generic code is type-checked after substitution at each instantiated use site

Current generic restrictions:

- there is no type-argument inference
- there are no constraints
- enums cannot declare type parameters
- methods cannot declare type parameters
- methods on instantiated generic types are not supported
- generic declarations cannot be referenced without instantiation
- generic declarations that are never instantiated are not fully type-checked

## Declarations

Local declarations:

```
x := 1
msg := "hi"
var count i32 = 0
var user User
```

`let` is not part of the language surface.

Locals:

- are block-scoped
- may be reassigned after declaration
- cannot be redeclared in the same scope
- may shadow a local of an enclosing block; the outer local is unchanged when
  the inner block ends

An initializer-free `var name T` is valid only when `T` has an implicit zero
value accessible in the current package. Implicit zeros are:

- `false` for `bool`, `0` for `i32` and `i64`, and `""` for `str`
- `nil` for pointers
- an empty nil-backed slice
- a nil interface
- a closed nil channel
- a recursively eligible fixed array or struct

Maps, function values, errors, and enums require explicit initializers. Use an
empty map literal such as `map[str]i32{}` when an initialized empty map is
needed. Errorable `!T` values have no implicit zero and must be handled before
ordinary local binding.

## Structs

User-defined structs are declared at top level:

```
struct User {
    id i32
    pub name str
}
```

Struct fields are package-private by default. Prefix a field with `pub` to make
it accessible outside the struct's declaring package. There is no `opaque`
keyword: an exported struct whose fields are all private is an opaque,
package-owned type by ordinary field visibility.

Supported struct operations:

- field access: `user.name`
- keyed literals: `User{id: 1, name: "bob"}`
- empty literals: `User{}`
- field assignment: `user.name = "eve"`

Within the declaring package, every field may be read, assigned, used as a
compound-assignment target, or addressed, and struct literals may initialize
private fields. Function literals defined there retain the same package
authority. Outside that package, those selector operations are available only
for `pub` fields. If a struct has any private field, all struct-literal
construction of that type is package-owned, including empty literals and
literals that mention only public fields. Exported constructors and methods are
the intended external boundary for such types.

Generic structs preserve each declared field's visibility in every concrete
instantiation. Package ownership follows the generic declaration, not the
instantiating package.

Implicit zero construction follows the same package boundary recursively. A
struct is implicitly zeroable only when every field type is zeroable in the
current package and every private field belongs to that package. Owning packages
may zero their own private and resource structs. Importers cannot zero structs
with private fields, including through containing arrays, wrappers, or omitted
aggregate slots.

Each omitted struct-literal field must have an accessible implicit zero. Fields
with explicit values do not impose that requirement. Generic structs apply the
rule to instantiated field types while ownership remains with the generic
declaration package.

Recursive data is modeled through pointer indirection:

```
struct Node {
    value i32
    next *Node
}
```

There are no:

- embedding
- tags

Top-level and struct-field visibility use `pub`:

```
pub struct User {
    id i32
    pub name str
}

pub fn lookup() User {
    return User{id: 1, name: "Ada"}
}
```

Exported declarations cannot expose package-local types (struct, interface, or
enum) through public fields, parameters, or return types. Private fields may use
package-local types because they are not part of the exported surface.

## Interfaces

Interfaces describe required behavior through method signatures:

```
interface Writer {
    write(msg str) !void
}
```

Concrete values satisfy interfaces implicitly when the exact receiver type
provides matching methods:

```
struct Buffer {
    prefix str
}

fn (b Buffer) write(msg str) !void {
    print(b.prefix + msg)
    return
}

fn emit(w Writer) !void {
    return w.write("ok")
}
```

Current interface rules:

- interface bodies contain method requirements only; fields are not allowed
- interface methods may return ordinary or errorable results
- concrete satisfaction is implicit
- satisfaction uses the exact receiver type, so `T` and `*T` remain distinct
- interface values support method calls only through the declared method set
- interface values are not comparable
- interface-to-interface conversion is supported only for the same exact interface type
- `nil` remains pointer-only; it does not coerce to interface types
- calling a zero-valued interface panics with `nil interface method call`
- interfaces are not generic in the current implementation

## Enums

Enums model closed sets of named variants:

```
enum TokenKind {
    Ident
    Int
}

enum Expr {
    Int { value i32 }
    Name { text str }
}
```

Enums have no implicit zero case. An initializer-free enum local is invalid;
source code must choose a case explicitly. Omitted enum payload fields follow
the same implicit-zero rule as omitted struct fields.

Supported enum operations:

- plain cases such as `TokenKind.Ident`
- payload constructors such as `Expr.Name{text: "main"}` (keyed form)
- positional constructors for single-field cases such as `Expr.Name("main")`
- exhaustive `match`
- payload binding inside `match` arms with `case Expr.Name(v) { ... }`
- payload ignore binding with `case Expr.Int(_) { ... }`

Enum payload field syntax and visibility are unchanged. Payload fields are
inherently public. Writing `pub` inside an enum case payload produces
`enum payload fields are inherently public and do not accept 'pub'`.

`match` is a statement in the current implementation:

```
match expr {
case Expr.Int(v) {
    print(to_str(v.value))
}
case Expr.Name(v) {
    print(v.text)
}
}
```

An `else` arm can replace any number of unmatched cases:

```
match color {
case Color.Red { return 1 }
else { return 0 }
}
```

Current enum restrictions:

- case names must be unique within an enum
- payload field names must be unique within a case
- `match` requires exhaustive arms or an `else` wildcard
- `==` and `!=` work only when no case of the enum has a payload; use `match` for
  the others
- direct recursive enum containment is rejected; use pointers for recursive shapes

## Arrays

Fixed arrays are supported:

```
nums := [4]i32{1, 2, 3, 4}
first := nums[0]
nums[1] = 10
```

Supported array operations:

- array types: `[N]T`
- array literals
- indexing
- index assignment
- taking addresses of addressable elements with `&array[i]`
- `len(array)`

Array reads, assignments, and element address-taking are bounds-checked at
runtime and trap with `runtime failure: array index out of range`.

A zero-length array is implicitly zeroable for any element type. A
positive-length array is implicitly zeroable only when its element type is.
Array literals may use non-zeroable element types when every element is
provided; an omitted tail requires an accessible implicit zero for the element
type.

## Slices

Slices are supported:

```
values := []i32{}
values = append(values, 1)
values = append(values, 2)
part := values[0:1]
part[0] = 9
```

Supported slice operations:

- slice types: `[]T`
- slice literals
- indexing
- index assignment
- slicing with `s[i:j]`, `s[i:]` (end defaults to `len(s)`), and `s[:j]` (start
  defaults to `0`)
- taking addresses of addressable elements with `&slice[i]`
- `len(slice)`
- `append(slice, value)` returning an updated slice

A slice owns its elements. Slicing gives a view that shares them. `append` takes
its slice and returns it with the new element; it may reuse the storage or
allocate a larger buffer and free the old one. A view cannot be appended to:
use `append(clone(view), value)`.

Slice indexing and slicing are bounds-checked at runtime and trap on invalid ranges.

The implicit zero slice is empty and nil-backed regardless of element type.
An empty slice literal is an explicit empty value.

## Maps

Maps are built-in associative containers:

```
counts := map[str]i32{"main": 1}
counts["check"] = 2

if has(counts, "main") {
    x := counts["main"]?
    print(to_str(x))
}

delete(counts, "check")
print(to_str(len(counts)))
```

Supported map operations:

- map types: `map[K]V`
- map literals: `map[K]V{key1: value1, key2: value2}`
- element assignment: `m[key] = value`
- element lookup: `m[key]` returns `!V` (yields `error.MissingKey` if key is absent)
- `has(m, key)` returns `bool`
- `delete(m, key)` returns `void`
- `keys(m)` returns `[]K`
- `len(m)` returns `i32`

A map owns its keys and values. A lookup gives a view of the value, and
assignment and `delete` free the old value.

Maps have no implicit zero value. Use an explicit map literal, including
`map[K]V{}` for an initialized empty map.

Supported key types: `bool`, `i32`, `i64`, `str`.

Map values are heap-allocated opaque handles. Map lookups return `!V` and compose
with `?` and `or |err| { ... }` like any other errorable expression. `keys(m)`
returns a snapshot slice containing each present key exactly once, with no
ordering guarantee.

There are no:

- ordering guarantees
- live iterators
- set syntax

## Functions

Functions are declared with `fn`:

```
fn add(a i32, b i32) i32 {
    return a + b
}
```

Parameters are positional and explicitly typed.

Function values use explicit function types. They come from anonymous literals
or from named functions:

```
fn make_adder(base i32) fn(i32) i32 {
    return fn(delta i32) i32 {
        return base + delta
    }
}
```

```
fn double(value i32) i32 {
    return value * 2
}

fn apply(value i32, transform fn(i32) i32) i32 {
    return transform(value)
}

fn main() i32 {
    return apply(21, double)
}
```

Current closure rules:

- function types are written as `fn(T1, T2) R` or `fn(T) !R`
- anonymous function literals use `fn(...) R { ... }`
- function values may be stored in locals, passed as parameters, returned, and called
- a non-generic top-level function name, or an exported `pkg.name`, is a
  function value of the declared function type; locals with the same name win
- generic functions, `noreturn` functions, and the entry `main` cannot be used
  as values
- closures capture outer locals lexically by value at closure creation time
- captured outer locals are readable inside a closure but cannot be assigned there
- captured outer locals are not addressable, so closures cannot mutate captured state indirectly through pointers
- methods are still not first-class values, so `value.method` without `(...)` is rejected

Methods attach behavior to named struct types:

```
struct User {
    name str
}

fn (u User) label() str {
    return u.name
}

fn (u *User) rename(name str) void {
    (*u).name = name
}
```

Current method rules:

- methods are allowed only on named struct types declared in the same package
- receivers may be either `T` or `*T`
- method calls use `value.method(...)`
- pointer and value receivers do not auto-convert; match the receiver type explicitly
- interface satisfaction follows the same exact receiver matching
- methods are not first-class values, so `value.method` without `(...)` is rejected
- exported methods use `pub fn (...)`

There are no:

- variadics

Cross-package function calls stay qualified:

```
package main

import "lexer"

fn main() i32 {
    return lexer.exit_code()
}
```

### Services

A function lists the interfaces that it needs from its caller. The caller binds
them with `provide`:

```yar
fn page_size() i64 needs { fs.Files } {
    text := fs.Files.read_file("page_size.txt") or |err| {
        return 25
    }
    return strings.parse_i64(text) or |err| {
        return 25
    }
}

test "uses the default page size" {
    provide { fs.Files = fs.memory() } {
        assert page_size() == 25
    }
}
```

- Every service is an interface. Inside the function, the interface name is the
  value: `fs.Files.read_file(path)`.
- `provide { Service = value, ... } { ... }` binds services for its block. Each
  value is evaluated once. An inner `provide` replaces an outer one for its
  block.
- A call to a function with `needs` is valid only where every needed service is
  bound by `provide` or by the caller's own `needs`. A missing service is a
  compile-time error that names it.
- A function with `needs` can be used as a value where its services are bound.
  The value captures them, so its type is the ordinary function type.
- `main` and methods cannot declare `needs`. An exported function can need only
  exported interfaces.
- `spawn` can start a function with `needs`. The task gets a copy of each service.
  This works when a copy acts like the original: every type that the program uses
  as that interface must have only plain values and channels. `time.Clock` does,
  and `fs.Files` does not, because `fs.memory()` has state.
- `needs` and `provide` are ordinary identifiers everywhere else.

## Pointers

Pointers are explicit and typed:

```
struct Node {
    value i32
    next *Node
}

fn set_value(node *Node, value i32) void {
    (*node).value = value
}
```

Supported pointer operations:

- pointer types: `*T`
- address-of on addressable values: `&x`, `&items[0]`, `&node.next`
- address-of on composite literals: `&Node{value: 1, next: nil}`
- `nil`
- dereference: `*ptr`
- dereference assignment: `*ptr = value`
- implicit dereference for field access: `ptr.field` (equivalent to `(*ptr).field`)
- implicit dereference for field assignment: `ptr.field = value`
- pointer equality and inequality against `nil` or the same pointer type
- dereferencing `nil`, including through implicit field access, terminates with
  `runtime failure: nil pointer dereference`

Current pointer restrictions:

- `nil` is only valid in pointer-typed contexts, so `p := nil` is rejected
- pointers do not support arithmetic, casts, or raw address exposure
- `*void` and `*noreturn` are rejected

## Statements

Implemented statements:

- block statements: `{ ... }`
- short local declarations: `x := expr`
- typed local declarations: `var name Type` and `var name Type = expr`
- assignment to locals, struct fields, array indices, slice indices,
  dereferenced pointers, and map elements
- compound assignment: `+=`, `-=`, `*=`, `/=`, `%=` for non-map assignment
  targets; the target is evaluated exactly once
- map compound assignment is rejected because lookup is errorable; handle the
  lookup explicitly before assigning a replacement value
- `if`
- `if` / `else`
- `else if`
- `for { ... }`
- `for cond { ... }`
- `for init; cond; post { ... }`
- `break`
- `continue`
- `return`
- `spawn call(...)` inside a taskgroup or race body
- `provide { Service = value } { ... }`
- `assert condition` inside a test block
- expression statements

A `(` or `[` at the start of a line begins a new statement. It does not continue
the expression on the previous line.

## Expressions

Implemented expressions:

- local identifiers
- package-qualified function calls
- method calls
- integer literals
- string literals
- boolean literals
- `nil`
- struct literals
- array literals
- slice literals
- function calls
- `taskgroup []R { ... }`
- `race T { ... }`
- parenthesized expressions
- field access
- indexing
- slicing
- unary `-`
- unary `!`
- unary `&`
- unary `*`
- short-circuit boolean operators: `&&`, `||`
- unary `-`, and binary arithmetic: `+`, `-`, `*`, `/`, `%`
- binary bit operators: `&`, `|`, `^`, `<<`, `>>`, `>>>`
- binary comparison: `<`, `<=`, `>`, `>=`, `==`, `!=`
- postfix error propagation: `expr?`
- local error handling: `expr or |err| { ... }`

A line that starts with `(`, `[`, or `*` starts a new statement, such as
`*pointer = 1`. To continue a multiplication on the next line, put the `*` at the
end of the first line.

## Concurrency

Structured concurrency is available through taskgroups and bounded channels.

### Taskgroups

`taskgroup []R { ... }` is an expression that spawns concurrent calls and
returns a result slice in spawn order. Each successful `spawn` starts one
native thread immediately; the taskgroup joins every task before it yields.

WebAssembly has no threads. There, a task starts when its taskgroup or `race`
waits for it, or when running code waits on a channel or sleeps, and it runs up
to its end. If all started tasks wait and no other task can start, or if a `race`
needs a switch between started tasks, the program stops with a runtime failure.
Outside a `race`, a task that sleeps can continue later than its span, after the
tasks that started during its sleep end.
Socket, child process, and file lock calls return errors on that target.
`std/sql` needs a file lock, so it opens only `:memory:` there.

```yar
fn square(v i32) i32 {
    return v * v
}

fn main() i32 {
    values := taskgroup []i32 {
        spawn square(2)
        spawn square(3)
    }
    print(to_str(values[0]) + "\n")
    print(to_str(values[1]) + "\n")
    return 0
}
```

Taskgroup rules:

- the annotation must be a slice type
- each `spawn` target must be a named function call or an immediately called
  inline function literal; arbitrary function values, builtins, and methods
  cannot be spawned
- direct host-intrinsic spawns require a dedicated task wrapper; currently
  only `fs.read_file` has one, and other host calls must be wrapped in an
  inline function literal
- the spawned call must return the taskgroup element type exactly
- a task owns its arguments and captures: values that move are moved into the
  task, so two tasks never share a slice, map, or pointer. Use `clone` to give
  each task a copy
- function values and file resource structs cannot cross the spawn boundary, and
  neither can values that contain them
- an interface can cross when every type that the program uses as that interface
  has only plain values and channels, directly or in structs, enums, and arrays
- the share-safety restriction does not apply to results because the parent
  observes them only after the taskgroup joins
- `spawn` is only valid inside the taskgroup body
- `spawn` is rejected inside a function literal nested under that taskgroup body
- `return` is not currently allowed inside a taskgroup body
- `noreturn` expression statements are rejected inside taskgroup bodies because
  they would bypass the mandatory join
- `?` is rejected inside a taskgroup body because propagation could bypass the
  taskgroup join; nested function literals may propagate from their own bodies
- `break` and `continue` may not exit through an enclosing loop outside the taskgroup body
- tasks start when `spawn` executes, but the taskgroup expression waits for all tasks before yielding its result
- `taskgroup []void` is valid for side-effecting tasks
- `taskgroup []!T` is valid and yields first-class errorable values

Strings and channels are the only values that tasks share. Both count their
owners atomically, and a channel synchronizes its contents. Sending a value on a
channel moves it. Bare `i64` values are scalars, so the checker cannot
distinguish an ordinary integer from a raw runtime or OS handle represented as
`i64`.
Runtime-backed handles are kind-checked registry IDs with synchronized state,
so invalid or concurrently used IDs do not become unchecked pointer
dereferences. This runtime validation does not add nominal handle types or
compile-time provenance, and raw handles remain outside the intended
share-safe source model.

### Race

`race T { ... }` spawns tasks and yields the result of the first task that
finishes:

```yar
fn limit(milliseconds i64) !str {
    time.sleep(time.milliseconds(milliseconds)?)?
    return error.Timeout
}

page := race !str {
    spawn fetch("primary")
    spawn fetch("replica")
    spawn limit(500)
}?
```

- The body follows the taskgroup rules. `T` is the task result type, not a
  slice, and cannot be `void`. Use `!void` for tasks without a value.
- The first task to finish wins, even when it finishes with an error.
- The other tasks are canceled, and `race` joins them before it yields. No task
  outlives the expression.
- Cancellation is cooperative. A canceled task's sleep returns `time.Canceled`,
  blocked channel and socket operations return `error.Closed`, and child
  processes stop. Tasks started by a canceled task are canceled too. A task that
  only computes runs to its end.
- A race that spawns no task is a runtime failure.
- `race` is an ordinary identifier everywhere else.

### Channels

`chan[T]` is a builtin bounded FIFO channel type.

```yar
jobs := chan_new[i32](4)
results := chan_new[i32](4)
```

Channel builtins:

- `chan_new[T](capacity i32) chan[T]`
- `chan_send(ch chan[T], value T) !void`
- `chan_recv(ch chan[T]) !T`
- `chan_close(ch chan[T]) void`

Channel rules:

- channel element types may not be `void`, `noreturn`, first-class errorable
  types, or another channel type
- taskgroup and channel element sizes use a checked signed 64-bit runtime ABI
- channels support `==` and `!=` identity comparison
- `chan_send` and `chan_recv` use `error.Closed` for closed-channel failures
- the implicit zero channel is closed: send and receive return `error.Closed`,
  and close is a no-op
- the native-thread runtime supports Linux, macOS, and Windows GNU
- the last owner of a channel frees it and the values that are still buffered
- each taskgroup join consumes its internal handle, and task accounting rejects
  overflow or underflow
- concurrent runtime output is atomic per call; fatal paths omit diagnostics
  while any task is unjoined and immediately terminate the process without
  waiting for output or running shutdown handlers

### Integer Literals

Integer literals start as untyped integers and are coerced by context into `i32`
or `i64`. Binary expressions on untyped integer literals (e.g., `0 - 1`) remain
untyped until a concrete type is required, allowing `var x i64 = 0 - 1`.

### Integer Arithmetic

`i32` and `i64` use two's-complement arithmetic:

- `+`, `-`, `*`, and unary `-` wrap to the operand width
- compound `+=`, `-=`, and `*=` use the same wrapping behavior
- `/` and `%` trap when the divisor is zero
- `/` and `%` also trap for the signed overflow pair `MIN` and `-1`

The zero-divisor trap is `runtime failure: integer division or remainder by
zero`. The overflow trap is `runtime failure: integer division or remainder
overflow`.

### Strings

Supported string operations:

- `len(str)` returns the byte count as `i32`
- `s == t` and `s != t` compare strings by exact byte equality
- `s + t` concatenates two strings (allocates a new string)
- `s[i]` returns the byte value at offset `i` as `i32`
- `s[i:j]`, `s[i:]`, and `s[:j]` return the byte substring as `str` (omitted
  start defaults to `0`, omitted end defaults to `len(s)`)

Out-of-range string indexing and slicing trap at runtime.

Supported escapes:

- `\n` — newline
- `\t` — tab
- `\r` — carriage return
- `\0` — null byte
- `\\` — backslash
- `\"` — double quote
- `\$` — dollar sign

`${expr}` inside a string literal inserts the text of an expression:

```yar
print("rows=${count + 1} name=${user.name}\n")
```

The expression must have a type that `to_str` accepts. The literal is equivalent
to `"rows=" + to_str(count + 1) + ...`. Interpolations may contain nested string
literals. A `$` that no `{` follows is an ordinary character, and `\${` writes a
literal `${`.

### Character Literals

Character literals use single quotes and produce an `i32` value representing
the Unicode code point:

```yar
x := 'a'      // 97
y := '\n'      // 10
z := '\''      // 39
```

Supported escapes in character literals: `\n`, `\t`, `\r`, `\0`, `\\`, `\'`.

### Hexadecimal Literals

`0xff` is an integer literal. Its largest value is `0x7fffffffffffffff`.

### Bit Operators

- `a & b`, `a | b`, and `a ^ b` combine the bits of two `i32` or two `i64` values
- `a << n` moves the bits to the left. `a >> n` moves them to the right and keeps
  the sign. `a >>> n` moves them to the right and fills with zeros.
- `n` has the type of `a`. A value outside 0 to 31, or 0 to 63 for `i64`, is a
  runtime failure.
- `&`, `<<`, `>>`, and `>>>` bind like `*`. `|` and `^` bind like `+`. So
  `flags & mask == 0` needs no parentheses.
- `&=`, `|=`, `^=`, `<<=`, `>>=`, and `>>>=` assign the result

### Boolean Operators

- `a && b` evaluates `b` only when `a` is `true`
- `a || b` evaluates `b` only when `a` is `false`
- both operands must be non-errorable `bool`
- the result type is `bool`

## Error Model

Errors are explicit values. There are no exceptions, hidden stack unwinding, or
`try`/`catch` semantics.

Named errors are package-level declarations. They are private by default:

```yar
error Internal
pub error Public
```

The declaring package refers to either declaration as `error.Name`. An importer
refers to a public error through its import qualifier, such as `storage.Public`.
Unknown names are compile-time errors; writing a name does not create an error.

Named error identity includes the origin-safe declaring package. Two packages
may declare the same leaf name without making equal values. Declarations in the
same package refer to one identity even when reached through different valid
import paths.

Named error expressions are valid as:

- the direct operand of `return` inside an errorable function or a function returning plain `error`
- a general expression producing a value of type `error`
- an operand in `==` or `!=` comparisons with other error values

Private errors may propagate through an exported errorable function, but
callers cannot name or construct them. Callers can still propagate them, bind
them in `or |err|`, compare obtained values, and stringify them.

The compiler assigns each canonical declaration identity a deterministic,
non-zero code within one compiled program. Codes are not stable across programs
and are not a host ABI. `to_str` preserves the legacy `"error.Name"` display,
so stringification is not an identity operation when two packages use the same
leaf name.

`error.MissingKey` and `error.Closed` are compiler-owned shared declarations
for maps, channels, and closed or invalid resources. They cannot be redeclared.

## Error Handling Forms

### Direct Return

An errorable call may be returned directly from a function with the same
errorable result type:

```
error Boom

fn fail() !i32 {
    return error.Boom
}

fn main() !i32 {
    return fail()
}
```

A `!T` function may also return a value of type `error`, which returns that
error, and a first-class `!T` value:

```yar
fn load() !str {
    text := fs.read_file("a") or |err| {
        print("cannot load: ${err}\n")
        return err
    }
    return text
}
```

### `?`

`?` is propagation sugar.

It is valid on:

- `!T`
- `error`

Examples:

```
x := divide(10, 2)?
user := lookup(1)?
write_file(path, data)?
```

Meaning:

- if the expression succeeds, continue
- if it carries an error, return that error from the current function

Current checker rule:

- `?` may only be used inside a function that can return an error, meaning a
  function returning `!T` or plain `error`

### `or |err| { ... }`

`or |err| { ... }` is local handling sugar.

Examples:

```
x := divide(10, 2) or |err| {
    return 0
}

user := lookup(1) or |err| {
    return User{}
}
```

Handler rules:

- valid on `!T`
- valid on `error`
- the bound name has type `error`
- the bound name exists only inside the handler block
- the handler runs only when the error is non-nil

Additional rule for value-producing `!T`:

- if `or` is used where success produces a value, the handler block must
  terminate control flow

## Raw Errorable Values

Raw errorable call expressions cannot be used directly in:

- `:=` declarations
- `var` initializers
- assignments
- function arguments
- unary operators
- binary operators
- field access
- indexing
- conditions
- non-propagating returns
- plain expression statements

They must be handled immediately with one of:

- direct `return`
- `?`
- `or |err| { ... }`

First-class `!T` values produced by the language, such as `taskgroup []!T`
elements after indexing, may be handled later with `?` or `or |err| { ... }`.

## Return Rules

- `void` functions may use bare `return`
- `!void` functions may use bare `return` for successful completion
- non-`void` functions must return a value on all reachable paths
- `noreturn` functions cannot contain `return`

## Builtins

Builtins are fixed by the compiler:

- `print(str) void`
- `panic(str) noreturn`
- `len([N]T | []T | map[K]V | str) i32`
- `append([]T, T) []T`
- `has(map[K]V, K) bool`
- `delete(map[K]V, K) void`
- `keys(map[K]V) []K`
- `to_str(i32 | i64 | bool | str | error) str`
- `sb_new() i64` — create a new string builder (returns opaque handle)
- `sb_write(i64, str) void` — append a string to the builder
- `sb_string(i64) str` — extract the built string and reset the builder
- `sb_finish(i64) str` — extract the built string and release the builder
- `sb_discard(i64) void` — release the builder without extracting a string
- `chan_new[T](i32) chan[T]` — create a bounded channel
- `chan_send(chan[T], T) !void` — send one value
- `chan_recv(chan[T]) !T` — receive one value
- `chan_close(chan[T]) void` — close a channel

They are not user-overridable.

String-builder handles are positive, process-local opaque `i64` tokens backed by
generation-tagged registry slots. Their mutable state is synchronized. Passing
an unknown, stale-generation, or wrong-kind token to a string-builder operation
terminates with `runtime failure: invalid string builder`.
`sb_string` retains the handle for deliberate reuse. One-shot builders must use
`sb_finish` on success or `sb_discard` when abandoning a partial value.

Across runtime handle kinds, removing an entry advances its slot generation and
changes the full token before that slot can be reused. Stale-generation and
wrong-kind access does not consume the current entry. A slot whose maximum
generation has been removed is retired rather than wrapped.

## Runtime Behavior

When `main` returns `!i32`:

- success returns the `i32` value to the process
- error prints `unhandled error: <Name>` and exits with status `1`

If the runtime sees an unknown error code, it prints `unhandled error` and exits
with status `1`.

`panic(str)` writes to stderr and exits with status `1`.

Out-of-range slice indexing and invalid slice ranges trap with a runtime failure.

## Standard Library

The compiler ships with an embedded standard library written in Yar. Its
compiler-owned import namespace is `std/<package>`. The resolver selects that
namespace before project-local or dependency lookup, so those sources cannot
replace direct or transitive stdlib packages. Stdlib packages use the same
canonical paths for their internal imports. A missing bare import that names a
known stdlib package receives a diagnostic pointing to its `std/...` path;
genuine user-owned packages may still use those bare names.

### `strings`

```
import "std/strings"
```

Available functions:

- `strings.contains(s str, substr str) bool`
- `strings.has_prefix(s str, prefix str) bool`
- `strings.has_suffix(s str, suffix str) bool`
- `strings.index(s str, substr str) i32` — returns `-1` if not found
- `strings.count(s str, substr str) i32`
- `strings.repeat(s str, n i32) str`
- `strings.replace(s str, old str, new str, n i32) str` — `n < 0` replaces all
- `strings.trim_left(s str, cutset str) str`
- `strings.trim_right(s str, cutset str) str`
- `strings.trim(s str, cutset str) str` — strip both ends
- `strings.split(s str, sep str) []str` — split string by separator
- `strings.to_lower(s str) str` — ASCII lowercase conversion
- `strings.to_upper(s str) str` — ASCII uppercase conversion
- `strings.join(parts []str, sep str) str`
- `strings.from_byte(i32) str` — construct a single-byte string from a byte value
- `strings.parse_i64(str) !i64` — parse a base-10 signed integer; returns
  `strings.InvalidInteger` or `strings.IntegerOverflow`

### `utf8`

```
import "std/utf8"
```

Available functions:

- `utf8.decode(s str, off i32) !i32` — decode the rune at byte offset `off`
- `utf8.width(s str, off i32) !i32` — byte width of the rune at byte offset `off`
- `utf8.is_letter(r i32) bool` — classify a decoded rune as a letter or underscore
- `utf8.is_digit(r i32) bool` — classify a decoded rune as an ASCII digit
- `utf8.is_space(r i32) bool` — classify a decoded rune as whitespace

UTF-8 errors return `utf8.InvalidUTF8`. Out-of-range offsets return
`utf8.OutOfRange`.

### `conv`

```
import "std/conv"
```

Available functions:

- `conv.to_i64(n i32) i64` — widen an i32 to i64
- `conv.to_i32(n i64) i32` — truncate an i64 to i32
- `conv.byte_to_str(b i32) str` — construct a one-byte string from a byte value (traps if value is outside 0–255)
- `conv.itoa(n i32) str` — convert an i32 to its base-10 decimal string
- `conv.itoa64(n i64) str` — convert an i64 to its base-10 decimal string

### `sort`

```
import "std/sort"
```

Available functions:

- `sort.strings(values []str) void` — sort a string slice in place by ascending bytewise lexicographic order
- `sort.i32s(values []i32) void` — sort an i32 slice in place in ascending order
- `sort.i64s(values []i64) void` — sort an i64 slice in place in ascending order

Current implementation note: these helpers use a simple in-place insertion sort.

### `path`

```
import "std/path"
```

Available functions:

- `path.clean(p str) str`
- `path.join(parts []str) str`
- `path.dir(p str) str`
- `path.base(p str) str`
- `path.ext(p str) str`

Current implementation notes:

- path helpers normalize `\` to `/`
- joined and cleaned paths use `/` separators

### `fs`

```
import "std/fs"
```

Types:

- `fs.DirEntry { pub name str, pub is_dir bool }`
- `fs.EntryKind { File, Directory, Other }`
- `fs.File` — package-owned resource value with a private runtime handle

`fs.File` is a resource struct and cannot be passed to or captured by a
spawned task.

Its `handle` is a kind-checked, generation-tagged process-local opaque `i64`
token, not a native address. File operations synchronize access to the
underlying file. Closing removes the token so new lookups fail, then waits for
an operation holding the file lock before releasing the host file; it does not
interrupt blocking I/O. Close does not call an implicit durability sync.
Unknown, stale-generation, and wrong-kind tokens produce `error.Closed`.

Available functions:

- `fs.read_file(path str) !str`
- `fs.write_file(path str, data str) !void`
- `fs.read_dir(path str) ![]fs.DirEntry`
- `fs.stat(path str) !fs.EntryKind`
- `fs.mkdir_all(path str) !void`
- `fs.remove_all(path str) !void`
- `fs.temp_dir(prefix str) !str`
- `fs.open_read(path str) !fs.File`
- `fs.open_write(path str) !fs.File`
- `fs.open_shared(path str) !fs.SharedFile`
- `fs.rename(from str, to str) !void` — replaces a file at the new path

Methods on `fs.File`:

- `read(max_bytes i32) !str` — read up to `max_bytes`; returns empty string on
  EOF
- `write(data str) !i32` — write data and return bytes written
- `close() !void` — close the host file handle

`fs.SharedFile` is an open file for reading and writing that tasks can share. The
file is created if it does not exist.

- `read_at(offset i64, max_bytes i32) !str` — fewer bytes than `max_bytes` mean
  the end of the file
- `append(data str) !void` — write all bytes at the end
- `truncate(size i64) !void`
- `sync() !void` — return when the data is on the disk
- `try_lock() !bool` and `unlock() !void` — a lock against other open files of
  the same path, also in other processes. It works only if all of them ask for it.
- `close() !void`

The `fs.Files` interface has `read_file`, `write_file`, and `remove_all`. Use it
as a [service](#services) so that tests can replace the disk:

- `fs.disk() fs.Files` — the host filesystem
- `fs.memory() fs.Files` — an empty in-memory filesystem

Filesystem errors surface through package-owned public errors:

- `fs.NotFound`
- `fs.PermissionDenied`
- `fs.AlreadyExists`
- `fs.InvalidPath`
- `fs.InvalidArgument`
- `error.Closed`
- `fs.IO`

`fs.temp_dir` uses `TMPDIR` or `/tmp` on Unix and the system temporary
directory on Windows.

### `io`

```
import "std/io"
```

Interfaces:

- `io.Reader { read(max_bytes i32) !str }`
- `io.Writer { write(data str) !i32 }`
- `io.Closer { close() !void }`
- `io.ReadCloser { read(max_bytes i32) !str, close() !void }`
- `io.WriteCloser { write(data str) !i32, close() !void }`
- `io.ReadWriter { read(max_bytes i32) !str, write(data str) !i32 }`

Available functions:

- `io.copy(dst io.Writer, src io.Reader, chunk_size i32) !i64`
- `io.read_all(src io.Reader, chunk_size i32, max_bytes i32) !str`
- `io.close_quiet(c io.Closer) void`

`io.copy` and `io.read_all` use `io.InvalidArgument`; `io.copy` uses `io.IO`
for a short write, and `io.read_all` uses `io.LimitExceeded` when its bound
would be exceeded. Errors from the supplied reader, writer, or closer preserve
their original identities.

### `process`

```
import "std/process"
```

Types:

- `process.Result { pub exit_code i32, pub stdout str, pub stderr str }`
- `process.Limits` — package-owned validated execution limits
- `process.Cancellation` — package-owned share-safe cancellation signal

Available functions:

- `process.args() []str`
- `process.limits(timeout_milliseconds i64, max_stdout_bytes i64, max_stderr_bytes i64) !process.Limits`
- `process.cancellation() process.Cancellation`
- `process.cancel(value process.Cancellation) void`
- `process.run(argv []str, limits process.Limits, cancellation process.Cancellation) !process.Result`
- `process.run_inherit(argv []str, timeout_milliseconds i64, cancellation process.Cancellation) !i32`

Host-process launch failures surface through package-owned public errors:

- `process.NotFound`
- `process.PermissionDenied`
- `process.InvalidArgument`
- `process.Timeout`
- `process.LimitExceeded`
- `process.Cancelled`
- `process.IO`

If a child process launches successfully, a non-zero child exit code is reported
as data in `process.Result.exit_code` or the returned `i32`, not as a YAR
`error`.

Timeouts must be between 1 millisecond and 24 hours. Each capture cap must be
between 0 and 64 MiB; zero permits no bytes, and the exact cap is allowed.
`run` drains stdout and stderr concurrently. A timeout, cancellation, or the
first byte beyond either cap terminates and reaps the leader and ordinary
descendants before returning, and partial output is discarded. Cleanup failure
returns `process.IO`. `run_inherit` has the same timeout and cancellation
semantics but no capture limits because it inherits stdio.

On Unix, a descendant that deliberately starts a new session may escape the
process-group boundary. Process controls are not a sandbox and impose no CPU,
address-space, file, network, or process-count quotas. A blocking call consumes
only its calling native task thread; sibling tasks continue and can close the
share-safe cancellation signal.

### `env`

```
import "std/env"
```

Available functions:

- `env.lookup(name str) !str`

Environment lookup returns `env.NotFound` when a variable is absent. Names
that cannot cross the host boundary return `env.InvalidArgument`. Other host
failures use `env.PermissionDenied` or `env.IO`.

### `stdio`

```
import "std/stdio"
```

Available functions:

- `stdio.eprint(msg str) void`

### `net`

```
import "std/net"
```

Types:

- `net.Addr { pub host str, pub port i32 }`
- `net.Conn` — opaque connection reference
- `net.Listener` — opaque listener reference

`net.Conn` and `net.Listener` have private handle fields, so ordinary struct
visibility prevents external field access and literal construction. They are
typed, share-safe references backed by
kind-checked, generation-tagged process-local opaque `i64` tokens. They may be
passed to or captured by spawned tasks. Raw `i64` network intrinsics are
compiler/runtime implementation details rather than public stdlib API.

A connection permits one reader and one writer at the same time. Concurrent
reads serialize with reads, and concurrent writes serialize with writes.
Closing linearizes when the registry entry is removed: new operations fail,
blocked accept/read/write calls wake with `error.Closed`, and close waits until
in-flight operations and the host resource have finished releasing.

Available functions:

- `net.listen_stream(host str, port i32) !net.Listener` — bind and listen on a
  TCP address; empty host means the IPv4 wildcard address
- `net.connect_stream(host str, port i32) !net.Conn` — resolve and connect
- `net.connect_stream_within(host str, port i32, timeout_millis i32) !net.Conn` —
  the same, or `net.Timeout` after the limit
- `net.resolve(host str, port i32) !net.Addr` — DNS resolution; returns first
  IPv4 or IPv6 result

Methods on `net.Listener`:

- `accept() !net.Conn`
- `use_certificate(certificate str, key str) !void` — make the connections that
  `accept` returns from now on use TLS 1.3. Both values are PEM text: the
  certificate chain, with the certificate of the server first, and its private
  key. The handshake runs in the first `read` or `write` of the connection, under
  its deadlines. Call it again to replace the certificate. If the two do not
  belong together, the result is `net.InvalidCertificate`, and nothing changes.
- `addr() !net.Addr`
- `close() !void`

Methods on `net.Conn`:

- `shutdown_write() !void` — send EOF after queued writes while keeping reads open
- `start_tls(server_name str) !net.Conn` — return the encrypted form of a client
  connection. Use only the result from then on. The server must speak TLS 1.3 and
  have a valid certificate for the name. The read and write deadlines limit it.
- `read(max_bytes i32) !str`
- `write(data str) !i32` — perform one host write and return its exact byte
  count, which may be shorter than `len(data)`
- `close() !void`
- `local_addr() !net.Addr`
- `remote_addr() !net.Addr`
- `set_read_deadline(millis i32) !void`
- `set_write_deadline(millis i32) !void`
- `set_read_deadline_after(millis i32) !void`
- `set_write_deadline_after(millis i32) !void`

`read(max_bytes)` accepts 1 through 67,108,864 bytes inclusive and returns an
empty string only on EOF. Read and write deadlines are relative, per-operation
socket timeouts; zero disables the timeout. The `*_deadline_after` variants
instead store one fixed deadline measured from the setter call and shared by
later operations in that direction. When both forms are active, the earlier
deadline wins. Changing a deadline is not promised to interrupt a syscall that
is already running. DNS resolution and connection creation are synchronous host
calls. Only cancellation by a race, or the limit of
`connect_stream_within`, ends them early: a canceled task gets `net.Closed`
and the abandoned host call ends in the background. A sibling
task can end blocked accept, read, or write by closing the typed listener or
connection.
`shutdown_write` serializes after earlier writes, disables further output on
that socket, and leaves the read half available until `close`.

Networking errors surface through package-owned public errors:

- `net.ConnectionRefused`
- `net.InvalidCertificate`
- `net.UntrustedCertificate`
- `net.TLSFailure`
- `net.Timeout`
- `net.AddrInUse`
- `net.ConnectionReset`
- `net.NotFound` (DNS failure)
- `net.PermissionDenied`
- `net.InvalidArgument`
- `net.IO`
- `error.Closed`

### `http`

```
import "std/http"
```

`http` provides a bounded HTTP/1.1 server and client over `std/net`.

Public request types:

- `http.Header { pub name str, pub value str }`
- `http.Request { pub method str, pub target str, pub headers []http.Header, pub body str, pub path_values []url.Param }`

Package-owned types with private fields:

- `http.Limits` — request/response-head limits, request-body limits, and fixed
  exchange deadlines
- `http.Response` — validated final status, headers, and body
- `http.Server` — listener and limits
- `http.Connection` — one accepted connection and its limits
- `http.Route` — one validated method, path pattern, and handler
- `http.Router` — a conflict-free set of routes

Construction:

- `http.default_limits() http.Limits` — 32 KiB request/response head, 1 MiB decoded body,
  5-second read deadline, and 5-second write deadline
- `http.limits(max_head_bytes i32, max_body_bytes i32, read_timeout_millis i32, write_timeout_millis i32) !http.Limits`
- `http.listen(addr net.Addr, limits http.Limits) !http.Server`
- `http.response(status i32, body str) !http.Response`
- `http.text(status i32, body str) !http.Response`
- `http.json(status i32, body str) !http.Response` — sets
  `content-type: application/json`
- `http.route(method str, pattern str, move handler fn(http.Request) !http.Response) !http.Route`
- `http.router(move routes []http.Route) !http.Router`

Methods:

- `Request.header(name str) !str` returns the first case-insensitive field or
  `http.HeaderNotFound`
- `Request.header_values(name str) ![]str` returns every matching field;
  invalid field names return `http.InvalidArgument`
- `Request.path() str` returns the target path without the query; for
  absolute-form targets it drops the scheme and authority
- `Request.query() !url.Query` parses the target query with `url.parse_query`
- `Request.path_value(name str) !str` returns a router path parameter or
  `http.PathValueNotFound`
- `Response.status() i32`, `Response.body() str`, and
  `Response.header(name str) !str` read a response, which makes handlers
  testable without sockets
- `Response.with_header(name str, value str) !Response` takes the response and
  returns it with every existing instance of the field replaced
- `Response.add_header(name str, value str) !Response` takes the response and
  returns it with one more field
- `Server.accept() !Connection`, `addr() !net.Addr`, and `close() !void`
- `Server.use_certificate(certificate str, key str) !void` serves `https`
- `Connection.serve(handler fn(Request) !Response) !void`, `local_addr() !net.Addr`,
  `remote_addr() !net.Addr`, and `close() !void`
- `Router.serve(req Request) !Response` dispatches a request and has the
  handler shape, so it can be passed to `Connection.serve` through a closure

Example:

```yar
package main

import "std/http"
import "std/net"

fn main() !i32 {
    server := http.listen(
        net.Addr{host: "127.0.0.1", port: 8080},
        http.default_limits(),
    )?
    for true {
        connection := server.accept()?
        connection.serve(fn(req http.Request) !http.Response {
            if req.method == "GET" && req.target == "/health" {
                return http.text(200, "ok\n")
            }
            return http.text(404, "not found\n")
        }) or |err| {
            print("http connection failed: " + to_str(err) + "\n")
        }
    }
    return 0
}
```

Each `Connection.serve` incrementally parses one request, writes one response,
performs a bounded input drain, and closes. Request heads require strict CRLF
and HTTP/1.1 grammar. Bodies use a
bounded `Content-Length` or one final `chunked` transfer coding; conflicting or
duplicate framing is rejected. Chunk metadata and trailers are bounded and
validated, including chunk-extension token and quoted-string syntax. `Host` is
required exactly once and must contain a valid authority. Origin-form,
absolute-form, and `OPTIONS *` targets are accepted; other target/method
combinations and URI fragments are rejected. For absolute-form targets, the
target authority replaces the received `Host` value before the request reaches
the handler. Unsupported expectations,
`CONNECT`, and transfer codings receive explicit errors and responses.
An overlong request target receives `414`; an overlong completed header section
receives `431`. Malformed version syntax is a bad request, while a syntactically
valid unsupported HTTP version receives `505`.

Response status and headers are validated before serialization. Applications
cannot set framing, connection, trailer, or upgrade fields, and CR/LF in values
is rejected. Responses always use `Connection: close`; `HEAD` omits body bytes.
Package-generated protocol and handler-error responses are bodyless. Protocol,
handler, and transport failures remain ordinary errors returned to the caller.
The caller explicitly owns the accept loop, concurrency, cancellation, logging,
and error policy. `http.Server` is share-safe, so a taskgroup can spawn
several workers that each loop on `accept` for the same server;
`examples/todo_api` combines such a worker pool with a store task that owns
shared state behind a channel. A sibling owner can cancel blocked connection I/O with
`Connection.close`; closing the socket does not interrupt handler computation.
For `HEAD`, the handler is responsible for returning the metadata and body
length that the corresponding `GET` would have produced; the serializer omits
the body bytes.

HTTPS:

```yar
server := http.listen(net.Addr{host: "", port: 443}, http.default_limits())?
server.use_certificate(fs.read_file("chain.pem")?, fs.read_file("key.pem")?)?
```

- Call `use_certificate` before the first `accept`. A server without it speaks
  plain HTTP.
- To renew the certificate, call it again while the server runs. Open connections
  continue.
- The handshake runs in `Connection.serve`, so a slow client does not block
  `accept`. The read timeout limits the handshake and the request together.
- A failed handshake is `net.TLSFailure`. A client that speaks plain HTTP to the
  server also gets this result.

Routing:

```yar
fn get_user(req http.Request) !http.Response {
    return http.text(200, "user " + req.path_value("id")?)
}

router := http.router([]http.Route{
    http.route("GET", "/users/{id}", get_user)?,
    http.route("GET", "/files/{path...}", serve_file)?,
})?
```

A pattern starts with `/`. `{name}` matches one non-empty segment, and a final
`{name...}` matches the rest of the path, including an empty rest after a
trailing slash. Other segments are literals of URI path characters without
`%`, `{`, or `}`; an empty literal may only end a pattern, so `/users` and
`/users/` are different routes. Parameter names are unique identifiers, and
methods are case-sensitive HTTP tokens. Invalid methods and patterns return
`http.InvalidArgument`. Two routes with the same method and the same segment
shape (ignoring parameter names) return `http.RouteConflict`.

`Router.serve` percent-decodes each path segment and answers a bad escape with
`400`. Literals match decoded segments; parameters receive decoded segments,
so `%2F` stays inside one value; a rest value is the decoded remainder. Among
routes for the request method, the most specific match wins, comparing
segments left to right: literal before parameter before rest. `HEAD` falls back
to the matching `GET` route. A path that matches only other methods receives a
bodyless `405` with `Allow` in registration order (`HEAD` follows `GET`); any
other path receives a bodyless `404`. The handler receives the request with
`path_values` filled in. `Router` holds function values, so it is not
share-safe; build one router per worker task.

Client:

```yar
response := http.get("https://example.com/todos/1")?
print("${response.status()} ${response.body()}\n")

request := http.client_request("PUT", "http://localhost:8080/todos/1", body)?
request = request.with_header("content-type", "application/json")?
updated := request.send(http.limits(32768, 1048576, 10000, 2000)?)?
```

- `http.get(url str) !Response` and
  `http.post(url str, content_type str, body str) !Response` use
  `http.default_limits()`.
- `http.client_request(method str, url str, body str) !http.ClientRequest`
  checks the method and the URL. `ClientRequest.with_header(name, value)` takes
  the request and returns it with the field replaced.
  `ClientRequest.send(limits http.Limits) !Response` sends it.
- The URL starts with `https://` or `http://`. Another scheme is
  `http.UnsupportedScheme`. A fragment is not sent.
- `https` uses TLS 1.3. The certificate must be valid for the host in the
  URL, or the result is `net.UntrustedCertificate`. No option turns this off.
  The trusted roots are the ones that Homebrew or the operating system has. To trust other roots,
  set `SSL_CERT_FILE` to a PEM file, which replaces them.
- The write timeout limits the connection, and then the TLS handshake and the
  sending of the request.
  The read timeout limits the wait for the complete response. A late step is
  `net.Timeout`.
- A status such as 404 is a response, not an error. The client does not follow
  redirects or retry.
- A malformed or incomplete response is `http.InvalidResponse`. A body above the
  limit is `http.BodyTooLarge`.
- A received response keeps its framing fields, so build a new response to pass
  it on from a handler.

The package does not provide keep-alive, pipelining, HTTP/2, upgrades, compression, middleware, or streaming body APIs.

HTTP-owned errors are `http.BadRequest`, `http.BodyTooLarge`,
`http.ExpectationFailed`, `http.HeaderNotFound`, `http.HeaderTooLarge`,
`http.HTTPVersionNotSupported`, `http.InvalidArgument`,
`http.InvalidResponse`, `http.PathValueNotFound`, `http.RouteConflict`,
`http.URITooLong`, `http.UnsupportedMethod`, `http.UnsupportedScheme`, and
`http.UnsupportedTransferEncoding`. Network and handler failures preserve their
original error identities.

### HTTP APIs from an interface

`@derive(http)` before an interface generates the server and the client of an
HTTP API. The file must import `std/http` and `std/json`.

```yar
error NotFound

@derive(http)
@status(404, error.NotFound)
interface Todos {
    @get("/todos")
    list(done *bool, limit i32) ![]Todo

    @post("/todos")
    create(draft Draft) !Todo

    @get("/todos/{id}")
    find(id i64) !Todo

    @delete("/todos/{id}")
    remove(id i64) !void
}
```

- `todos_serve(api Todos, request http.Request) !http.Response` calls the method
  that fits the request. `api` is any value with these methods.
- `todos_client(client http.Client) TodosClient` makes a value with the same
  methods that sends requests. It satisfies `Todos` too, so a test can use the
  service with or without the network. `http.Client` has `with_header(name, value)`
  and `with_limits(limits)`.

```yar
connection.serve(fn(request http.Request) !http.Response {
    return todos_serve(store, request)
})?

api := todos_client(http.client("http://127.0.0.1:8080")?)
todo := api.find(7)?
```

Each method has one of `@get`, `@post`, `@put`, `@patch`, and `@delete` with a
path, and returns an errorable result.

- A parameter with the name of a path part, such as `{id}`, comes from the path.
  It is `str`, `i32`, or `i64`. `{name...}` takes the rest of the path as `str`.
- Another `str`, `bool`, `i32`, or `i64`, or a pointer to one, comes from the
  query. A pointer is optional.
- One parameter of another type is the JSON body. It needs `@derive(json)` or a
  type that JSON supports. `@get` and `@delete` have no body.
- A result is JSON with status 200. A `void` result is status 204.

`@status(code, error.Name)` connects an error with a status. The server sends the
status, and the client returns the same error. Another error of the service is
status 500, and its name does not go to the client. A request that does not fit
gets 400, 404, 405, or 415.

### `url`

```
import "std/url"
```

`url` percent-encodes and decodes text and parses
`application/x-www-form-urlencoded` queries and form bodies.

- `url.Param { pub name str, pub value str }`
- `url.Query` — ordered query parameters with private fields
- `url.percent_decode(s str) !str` — replaces `%XX` escapes with bytes; `+`
  stays `+`; a truncated or non-hex escape returns `url.InvalidEscape`
- `url.percent_encode(s str) str` — keeps `A-Z a-z 0-9 - . _ ~` and writes
  every other byte as uppercase `%XX`
- `url.parse_query(raw str) !url.Query` — splits on `&`, skips empty pairs,
  splits each pair at the first `=`, turns `+` into a space, and decodes names
  and values; a pair without `=` has an empty value
- `Query.get(name str) !str` — first value or `url.NotFound`
- `Query.values(name str) []str` — every value in order
- `Query.params() []url.Param` — a copy of every pair in order

### `json`

```
import "std/json"
```

`json` represents JSON as an explicit value tree:

```yar
pub enum Value {
    Null
    Bool { value bool }
    Number { text str }
    String { value str }
    Array { items []Value }
    Object { members []Member }
}

pub struct Member {
    pub name str
    pub value Value
}
```

Functions:

- `json.parse(text str) !json.Value`
- `json.encode(value json.Value) !str` — compact output in member order
- `json.int(value i64) json.Value`
- `json.number(text str) !json.Value` — validates JSON number text
- `json.get(value json.Value, name str) !json.Value`
- `json.get_optional(value json.Value, name str) !json.Value` — returns `Null` for
  a missing member
- `json.is_null(value json.Value) bool`
- `json.as_bool`, `json.as_str`, `json.as_i64`, `json.as_i32`,
  `json.as_array`, and `json.as_object` return a copy of the typed payload

Example:

```yar
body := json.parse(req.body)?
title := json.as_str(json.get(body, "title")?)?
reply := json.Value.Object([]json.Member{
    json.Member{name: "title", value: json.Value.String(title)},
})
return http.json(201, json.encode(reply)?)
```

Numbers keep their validated source text, so large integers and decimals stay
exact. `as_i64` and `as_i32` accept only in-range integer text without a
fraction or exponent and otherwise return `json.OutOfRange`.

`parse` accepts one value with surrounding JSON whitespace and rejects invalid
UTF-8, raw control characters, lone surrogate escapes, leading zeros, and
trailing content with `json.InvalidJSON`. Duplicate object names return
`json.DuplicateName`. Nesting deeper than 128 arrays or objects returns
`json.TooDeep`.

`encode` escapes `"`, `\`, and control characters and writes other UTF-8
unchanged. It validates caller-built values: invalid number text returns
`json.InvalidNumber`, invalid UTF-8 returns `json.InvalidString`, duplicate
names return `json.DuplicateName`, and nesting deeper than 128 returns
`json.TooDeep`.

`get` returns `json.NotFound` for a missing member. Accessors return
`json.TypeMismatch` when the value has a different kind.

`@derive(json)` before a struct generates its encoder and decoder. The file must
import `std/json`:

```yar
@derive(json)
pub struct Todo {
    pub id i64
    pub title str
    pub tags []str
    pub parent *Todo
}

todo := todo_from_json(json.parse(body)?)?
text := json.encode(todo.to_json())?
```

- The generated functions are `(value Todo) to_json() json.Value` and
  `todo_from_json(input json.Value) !Todo`. The decoder name is the struct name
  in snake case. Both are exported when the struct is.
- Field types are `bool`, `i32`, `i64`, `str`, `[]T`, `map[str]T`, `*T`, and
  structs that have the same two functions, derived or handwritten. Other field
  types and generic structs are rejected.
- Members use the field names. The decoder ignores unknown members. A missing
  member is `json.NotFound`, except that a missing or `null` pointer field
  is `nil`.

### `time`

```
import "std/time"
```

`time` keeps three domains nominally distinct. Their fields are private, so
values come only from the package's functions:

- `time.Timestamp` — wall-clock signed Unix nanoseconds (about years 1677
  through 2262)
- `time.Instant` — process-local monotonic reading; never persist or compare
  across processes
- `time.Duration` — signed nanosecond span
- `time.Date { pub year, pub month, pub day, pub hour, pub minute, pub second, pub nanosecond, pub weekday i32 }`
  — UTC decomposition; `weekday` is `0` for Sunday

Clocks and sleep:

- `time.now() !time.Timestamp`
- `time.instant() time.Instant`
- `time.sleep(duration time.Duration) !void` — blocks the calling native task
  thread for at least the span; negative spans return `time.InvalidArgument`, and
  a sleep in a canceled task returns `time.Canceled`

Durations:

- `time.nanoseconds(value i64) time.Duration`
- `time.microseconds`, `time.milliseconds`, `time.seconds`, `time.minutes`,
  and `time.hours` take `i64` and return `!time.Duration`; multiplication is
  checked and returns `time.Overflow` instead of wrapping
- `time.duration_nanoseconds(value time.Duration) i64`

Timestamps and instants:

- `time.timestamp_from_unix_nanoseconds(value i64) time.Timestamp` and
  `time.timestamp_unix_nanoseconds(value time.Timestamp) i64`
- `time.timestamp_add`, `time.timestamp_subtract`, and
  `time.timestamp_difference(left, right)` (`left - right`, possibly negative)
  return `time.Overflow` when the result does not fit
- `time.timestamp_before` and `time.timestamp_equal`
- `time.instant_difference(later, earlier) !time.Duration` returns
  `time.InvalidArgument` when `later` precedes `earlier`
- `time.instant_before` and `time.instant_equal`

UTC calendar and RFC 3339:

- `time.utc_date(value time.Timestamp) time.Date`
- `time.from_utc(year, month, day, hour, minute, second, nanosecond i32) !time.Timestamp`
  validates every field strictly (no leap seconds, no `24:00:00`, no
  normalization) and returns `time.InvalidArgument` or `time.Overflow`
- `time.format_rfc3339(value time.Timestamp) str` writes UTC with `Z` and up to
  nine fractional digits without trailing zeros
- `time.parse_rfc3339(value str) !time.Timestamp` requires
  `YYYY-MM-DDTHH:MM:SS`, an optional `.` with one to nine digits, and `Z` or
  `+HH:MM`/`-HH:MM`; uppercase `T` and `Z` only; `-00:00` is rejected.
  Malformed text returns `time.InvalidFormat`; results outside the range
  return `time.Overflow`

```yar
start := time.instant()
created := time.format_rfc3339(time.now()?)
elapsed := time.instant_difference(time.instant(), start)?
print(created + " in " + to_str(time.duration_nanoseconds(elapsed)) + "ns\n")
```

The `time.Clock` interface has `now` and `sleep`. Use it as a
[service](#services) so that tests control the time:

- `time.system_clock() time.Clock` — the host clock
- `time.simulated_clock(start time.Timestamp) time.Clock` — a clock for tests

Simulated time stands still while a task can run. When all tasks are blocked in a
channel, a `taskgroup`, a `race`, or a simulated sleep, it moves to the earliest
sleep and wakes that one task. Equal wake times follow the order of the spawns.
So a test of a one-hour timeout takes no real time and gives the same result
every time:

```yar
fn fetch() !str needs { time.Clock } {
    return race !str {
        spawn download()
        spawn give_up(time.hours(1))
    }
}

test "gives up after an hour" {
    provide { time.Clock = time.simulated_clock(start) } {
        fetch() or |err| {
            assert err == error.TooSlow
            return
        }
        assert false
    }
}
```

- Real work, such as file or network I/O and `time.sleep`, counts as running, so
  simulated time waits for it.
- Tasks that do not sleep still run in parallel, in any order.
- All simulated clocks in a process share the flow of time. Each one starts at
  its own `start`.

Local and named timezones, timers, and tickers are not provided.

### `testing`

```
import "std/testing"
```

Types:

- `testing.T` — package-owned test state with private fields

Construction used by the generated runner:

- `testing.new(name str) *testing.T`

Methods on `*testing.T`:

- `t.fail(msg str) void` — mark test as failed with a message
- `t.log(msg str) void` — record a message (shown on failure)
- `t.has_failed() bool` — check if the test has failed
- `t.message_count() i32` — return the number of recorded messages
- `t.message(index i32) str` — return one recorded message

Assertions:

- `testing.equal[V](t *testing.T, got V, want V) void` — fail if `got != want`, with "got X, want Y" message via `to_str`
- `testing.not_equal[V](t *testing.T, got V, want V) void` — fail if `got == want`

`V` can be any `==`-comparable type: `i32`, `i64`, `bool`, `str`, or `error`.

Boolean assertions:

- `testing.is_true(t *testing.T, value bool) void`
- `testing.is_false(t *testing.T, value bool) void`

Explicit failure:

- `testing.fail(t *testing.T, msg str) void`

Generated inputs for [property tests](#property-tests), on `*testing.Gen`:

- `range_i32(name, low, high)` and `range_i64(name, low, high)` — both bounds are
  included
- `any_i32(name)`, `any_i64(name)`, `any_bool(name)`, `any_str(name)`,
  `any_i32s(name)`, `any_i64s(name)`, and `any_strs(name)`

`name` labels the value in a failure report.
`testing.falsify(property fn(*testing.Gen) !str) str` is the entry point that the
generated runner uses.

### `cli`

```
import "std/cli"
```

`@derive(cli)` before a struct generates a command-line parser for it. The
comments above the struct and its fields become the help text.

```yar
import "std/cli"

// Prints a greeting.
@derive(cli)
struct Greet {
    // Who to greet.
    name str
    // How many times.
    count *i32
    loud bool
    others []str
}

fn main() i32 {
    args := cli.args()
    options := greet_from_args(args) or |err| {
        return args.report()
    }
    print("hello ${options.name}\n")
    return 0
}
```

```
$ greet --help
Prints a greeting.

usage: greet [options] <name> [others...]

arguments:
  <name>          Who to greet.
  [others...]

options:
  --count NUMBER  How many times.
  --loud
  --help          Show this help.
```

| Field type          | On the command line                               |
| ------------------- | ------------------------------------------------- |
| `str`, `i32`, `i64` | a required argument, in the order of the fields   |
| `*str`, `*i32`, `*i64` | `--name VALUE` or `--name=VALUE`; `nil` if absent |
| `bool`              | `--name`; `false` if absent                       |
| `[]str`, `[]i32`, `[]i64` | all arguments that are left; must come last |

- The generated function is `greet_from_args(args *cli.Args) !Greet`. Its name is
  the struct name in snake case, and it is exported when the struct is.
- `cli.args() *cli.Args` reads the arguments of the program.
  `cli.from(move argv []str) *cli.Args` takes a program name and arguments, for
  tests.
- The parser returns `cli.Help` for `--help` or `-h`, and `cli.Usage` for wrong
  arguments. `args.report() i32` prints the help and returns 0, or prints what is
  wrong to stderr and returns 2.
- An underscore in a name becomes a dash: `dry_run` is `--dry-run`. `--` ends the
  options. A word such as `-5` is a value.
- `args.help()` and `args.usage()` return the text.

Without the derive, call `describe`, `argument`, `option`, `flag`, and `rest` on
`*cli.Args`, then `parse`, and read values with `has`, `count`, `as_str`,
`as_i32`, and `as_i64`.

### `crypto`

```
import "std/crypto"
```

The cryptography that `std/net` uses for TLS, written in Yar. No expert has
audited it. Values are byte strings.

- `random(count i32) !str` — secret random bytes from the operating system
- `equal(a, b str) bool` — a comparison whose time does not depend on the content
- `sha256`, `sha384`, `sha512`, `hmac_sha256(key, data)`, `hkdf_extract`, and
  `hkdf_expand`. The results are bytes and not hexadecimal text.
- `seal(cipher, key, nonce, extra, data) !str` and `open(...) !str` — encrypt and
  decrypt with `Cipher.ChaCha20Poly1305` or `Cipher.AES128GCM`. Never use a nonce
  twice with one key.
- `x25519(secret, point) !str` and `x25519_public(secret) !str`
- `sign_ecdsa`, `verify_ecdsa`, and `ecdsa_public` for the curves `P256` and
  `P384`
- `rsa_key(modulus, exponent) !RSAKey` with `verify_pkcs1` and `verify_pss`
- `certificates_from_pem`, `private_key_from_pem`, and
  `verify_server(chain, roots, name, now) !void`

A wrong signature or changed data is `crypto.InvalidSignature`. `random` works on
systems with `/dev/urandom` and returns `crypto.RandomUnavailable` elsewhere.

### `sql`

```
import "std/sql"
```

An embedded SQL database in one file, written in Yar.

```yar
import "std/sql"

@derive(sql)
struct Todo {
    id i64
    title str
    done bool
    priority *i32
}

fn main() !i32 {
    db := sql.open("todos.db")?
    db.script("create table if not exists todos (id integer primary key, title text not null, done boolean not null default false, priority integer)")?
    db.execute("insert into todos (title) values (?)", []sql.Value{sql.text("ship it")})?
    rows := db.query("select * from todos where done = ?", []sql.Value{sql.boolean(false)})?
    for i := 0; i < len(rows); i += 1 {
        todo := todo_from_row(rows[i])?
        print("${todo.id} ${todo.title}\n")
    }
    db.close()?
    return 0
}
```

- `sql.open(path str) !sql.Database` creates the file if it does not exist. The
  path `:memory:` gives an empty database without a file.
- `db.execute(sql str, params []sql.Value) !i64` runs one statement and returns
  the number of rows that it changed.
- `db.query(sql str, params []sql.Value) ![]sql.Row` runs one statement and
  returns all rows. A result can have at most 64 MiB; more is `LimitExceeded`.
- `db.query_one(sql str, params []sql.Value) !sql.Row` returns the first row, or
  `sql.NoRows`.
- `db.script(sql str) !void` runs any number of statements without parameters. If
  one fails, none of them has an effect.
- `db.transaction(body fn(sql.Database) !void) !void` gives `body` a database to
  use inside the transaction. It keeps the changes when `body` succeeds. When
  `body` returns an error, or the task is canceled, it undoes them.
- `db.message() str` explains the last error, for example
  `not unique: todos (title)`.
- `db.close() !void` closes the database.

```yar
db.transaction(fn(tx sql.Database) !void {
    tx.execute("update accounts set total = total - 5 where id = 1", []sql.Value{})?
    tx.execute("update accounts set total = total + 5 where id = 2", []sql.Value{})?
})?
```

Always pass values as parameters, not inside the SQL text. The number of
parameters must match the SQL. `sql.text`, `sql.integer`, `sql.boolean`, and
`sql.decimal` make them, and the variants of `sql.Value` are `Null`, `Integer`,
`Decimal`, `Text`, `Boolean`, and `Blob`.

A row has `get`, `is_null`, `as_str`, `as_i64`, `as_i32`, `as_bool`, and
`columns`. The typed reads do not convert: a wrong type is `sql.TypeMismatch`,
and an unknown column is `sql.NotFound`.

`@derive(sql)` generates `todo_from_row(row sql.Row) !Todo`. Each field reads the
column with its name. Fields are `str`, `i32`, `i64`, or `bool`, or a pointer to
one of these, which is `nil` for NULL.

Tasks can share a `Database`. Their statements run one after the other. While a
transaction is open, statements that do not use its database wait. After about 5
seconds they return `sql.Busy`. More than one process can open the same file.

**Statements**

- `select` with `distinct`, `join`, `left join`, `cross join`, `where`,
  `group by`, `having`, `order by`, `limit`, `offset`, `union`, `union all`,
  `with`, and `with recursive`.
- `insert` with rows or a query, `on conflict (columns) do nothing` or
  `do update set`, where `excluded` is the new row. `update` and `delete`. All
  three can have `returning`.
- `create table`, `drop table`, `create index`, `create unique index`,
  `drop index`, and `alter table` with `add column` or `drop column`.

**Columns** have the type `integer`, `decimal`, `text`, `boolean`, or `blob`. The
rules are `primary key`, `unique`, `not null`, `default`, `check`, and
`references` with `on delete restrict`, `cascade`, or `set null`. An `integer`
primary key without a value gets the next number.

**Expressions** have `and`, `or`, `not`, comparisons, `is null`,
`is distinct from`, `in`, `between`, `like`, `exists`, `case`, `cast`, `||`,
arithmetic, and queries in parentheses. The functions are `abs`, `coalesce`,
`instr`, `length`, `lower`, `max`, `min`, `now`, `nullif`, `replace`, `round`,
`substr`, `trim`, `typeof`, and `upper`. The aggregates are `avg`, `count`,
`max`, `min`, `string_agg`, and `sum`. `like` and names in SQL do not depend on
the case of ASCII letters. A name in double quotes keeps its case.

**Values are strict.** A comparison between two types, or a value of the wrong
type for a column, is `sql.TypeMismatch`. A condition must be a boolean. Decimals
are exact and have at most 18 digits. `1 / 3.0` keeps 17 digits. An arithmetic
result that does not fit is `sql.OutOfRange`.

All rows are in memory, so a database must fit into it. A statement that changes
rows returns when they are on the disk. A crash loses only a transaction that had
not returned. A file with damage is `sql.Corrupt`.

The other errors are `CannotOpen`, `Constraint`, `InvalidArgument`,
`InvalidSQL`, and `IO`. A closed database gives `error.Closed`, and so does a
query in a canceled task.

### `verify`

```
import "std/verify"
```

Checks every state that a small model of a system can reach. A property test
tries some inputs; a model check leaves out none.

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

```
left:  the condition is false after:
  start: 00
  0 waits: 10
  0 enters: 20
  1 waits: 21
  1 enters: 22
```

- `verify.Model[S]` has `start []S`, `next fn(S) []verify.Step[S]`,
  `key fn(S) str`, and `max_states i32`. Equal keys must mean equal states.
- `verify.Step[S]` has `action str` and `state S`.
- `verify.always[S](model, holds fn(S) bool) str` — the condition holds in every
  state.
- `verify.never_stuck[S](model, is_end fn(S) bool) str` — every state has a next
  step or is a wanted end.
- `verify.can_reach[S](model, goal fn(S) bool) str` — some steps lead to the goal
  from every state.
- `verify.eventually[S](model, goal fn(S) bool) str` — every sequence of steps
  leads to the goal. A step that stays possible can be put off for ever, so a
  model without fairness often fails this.

Each function returns an empty string when the property holds, and otherwise a
report with the shortest steps to the state. A search stops at `max_states`,
which is 100000 when it is 0 or omitted. A search that stopped without a
counterexample returns a report too, because the result is unknown.

The model is separate code. A pass says nothing about a program that does not
follow it. `testdata/verify` has a complete example.

## Testing

The `yar test` command discovers, compiles, and runs test blocks and test
functions.

### Test Blocks

A `test` block sits in any file of the entry package, next to the code that it
tests:

```yar
test "greets by name" {
    assert greet("yar") == "hello, yar"
}
```

- `yar test` runs test blocks. `yar check` type-checks them, including those in
  `*_test.yar` files. `build`, `run`, and `emit-ir` omit them.
- Test names must be unique in the package. Test blocks in imported packages
  are ignored.
- `assert condition` ends the test when the condition is false. The report shows
  the file, the line, the source of the condition, and the values of both sides
  of a comparison. Each operand is evaluated once.
- `?` works in a test block. An error that reaches the end of the block fails
  the test.
- A bare `return` passes the test. `return value` is rejected.
- `test` and `assert` are ordinary identifiers everywhere else. A function
  literal inside a test block cannot use `assert`.

### Property Tests

A test block with parameters runs against generated inputs:

```yar
test "sorted" (items []i32) {
    assert is_sorted(items)
}
```

```
FAIL: sorted
    failed on case 3, shrunk to:
      items = [0, -1]
    main.yar:12: assertion failed: is_sorted(items)
```

- Input types are `bool`, `i32`, `i64`, `str`, `[]i32`, `[]i64`, `[]str`, and
  `*testing.Gen`. Use `*testing.Gen` to choose ranges in the block.
- Each test runs 200 cases. A failing input is shrunk to a smaller input that
  still fails, and the report shows it as Yar values.
- Inputs are deterministic, so the same program fails on the same case.

### Test Files

Test files use the `_test.yar` suffix (e.g., `math_test.yar`). They belong to the
same package as the code under test. During normal compilation (`check`,
`emit-ir`, `build`, `run`), test files are excluded. `yar test` includes test
files only from the selected entry package. Imported packages and dependencies
are always loaded without their test files.

### Test Functions

Every function in an entry-package test file whose name starts with `test_`
must take one `*testing.T` parameter, return non-errorable `void`, and have no
receiver or type parameters. Invalid declarations produce source diagnostics
instead of being skipped.

```
import "std/testing"

fn test_addition(t *testing.T) void {
    testing.equal[i32](t, add(2, 3), 5)
}

fn test_greeting(t *testing.T) void {
    testing.equal[str](t, greet("world"), "hello world")
}
```

### Error Testing

Error values support `==` and `!=`, so tests can assert on specific errors:

```
error DivideByZero

fn test_divide_by_zero(t *testing.T) void {
    result := divide(10, 0) or |err| {
        testing.equal[error](t, err, error.DivideByZero)
        return
    }
    testing.fail(t, "expected error")
}
```

### Running Tests

```
yar test [--fresh] [path]
```

Output:

```
PASS: test_addition
FAIL: test_wrong_result
    got 4, want 5
PASS: test_greeting

2 passed, 1 failed
```

Exit code is `0` when all tests pass, `1` when any test fails.

### Saved Results

`yar test` skips a test that passed before when no code that it can reach has
changed. The report shows it as `PASS: name (cached)`.

- An edit reruns only the tests that can reach the edited code. Moving code to
  another line reruns nothing.
- A failed test always runs again.
- A test always runs when it can reach output, files, the network, the clock,
  the environment, a process, a taskgroup, a `race`, or a channel operation. A
  test that replaces such a service with an in-memory one can be skipped.
- A new compiler runtime, C compiler, or target reruns every test.
- `--fresh` runs every test. A run with `YAR_MEMORY_CHECK` set does the same and
  saves nothing.

Results are in the `tests` directory of the [cache](#cache). Deleting them is
safe.

## Compiler CLI

`yar --help` and `yar --version` report root information, and
`yar <command> --help` reports command-specific usage without resolving a
project, target, or external tool.

The host execution form is:

```bash
yar run [file-or-directory] [-- <argument>...]
```

`check`, `emit-ir`, `build`, `run`, and `test` use the current directory when no
path is given.

`yar new <directory>` creates a directory with `yar.toml` and a `main.yar` that
has a program and two tests. It refuses a directory that already exists.

`yar lsp` serves an editor through the Language Server Protocol on stdin and
stdout. See [Editor Support](#editor-support).

When arguments are present, the `--` delimiter is required. Every value after
it is forwarded unchanged after the temporary executable's argv element zero.
The program inherits the invocation directory, environment, and standard
streams, and its numeric exit status becomes the `yar run` exit status.

External native-build, test-binary, and Git subprocesses use positive-integer
second limits from `YAR_BUILD_TIMEOUT_SECS`, `YAR_TEST_TIMEOUT_SECS`, and
`YAR_GIT_TIMEOUT_SECS`; their defaults are 30, 30, and 300 seconds. One build
deadline is shared by LLVM and by its Cargo and clang subprocesses, and one Git deadline is
shared by all Git subprocesses in a dependency command. The program launched by
`yar run` has no default deadline. Timed subprocesses use Unix process-group or
Windows Job Object containment so timeouts terminate ordinary descendants; a
Unix descendant that deliberately creates a new session is outside that
containment boundary.

These settings belong to the Rust CLI. Source-level `std/process` timeouts,
capture caps, and cancellation are explicit function arguments and are not
configured or overridden by the CLI environment variables.

## Editor Support

An editor starts `yar lsp` for `.yar` files. No option is needed. For example,
in Neovim 0.11 or later, which otherwise takes `.yar` files for YARA rules:

```lua
vim.filetype.add({ extension = { yar = "yar" } })
vim.lsp.config.yar = { cmd = { "yar", "lsp" }, filetypes = { "yar" } }
vim.lsp.enable("yar")
```

The server provides:

- the errors of `yar check`, for unsaved text, in every package with an open file
- hover text with the declaration and the comment above it
- go to definition and find references across the loaded packages
- document symbols
- completion of names, types, and members

All of this works while the code has errors, but a type can be unknown until the
error is fixed. The server does not format or rename. It cannot open the source
of the standard library. It finds references only in the packages that the
current package loads, not in packages that import it.

## Dependencies

Yar supports external dependencies through `yar.toml` and `yar.lock` files.
Dependencies are git repositories, with no central registry.

### Project Selection

Use the optional global prefix before a command to select a project explicitly:

```bash
yar --manifest-path <path/to/yar.toml> <command> ...
```

The prefix may appear only once, must name `yar.toml`, and never falls back to
automatic discovery. Relative manifest paths are resolved from the invocation
directory. `init` and `add` may create an absent explicitly selected manifest
in an existing target directory; every other explicitly selected command
requires it to exist. A created manifest uses the selected directory's name
when it is a valid package alias and otherwise uses `myproject`.

Without the prefix, `check`, `emit-ir`, `build`, `run`, and `test` search from
the named entry file's parent or entry directory toward the filesystem root and
select the nearest `yar.toml`. If none exists, the entry directory is a
manifestless project root. An explicitly selected project root must contain the
entry package.

`add`, `remove`, `fetch`, `lock`, and `update` instead search from the
invocation directory. If no ancestor manifest exists, `add` creates one in that
directory while the other dependency commands fail. `init` deliberately does
not search ancestors; it creates a project in the invocation directory unless
an explicit manifest path selects another target.

A manifest candidate must be a valid regular file. An invalid nearest candidate
is an error rather than a reason to continue to a parent project. The selected
manifest's directory is the project root and owns its sibling `yar.lock`,
dependency-metadata recovery state, and root package tree. Manifest-declared
relative dependency paths use that directory. Relative manifest, source, and
output arguments still use the invocation directory, and project selection does
not change the working directory inherited by `yar run` or `yar test` programs.

### Manifest (`yar.toml`)

```toml
[package]
name = "myapp"
version = "0.1.0"

[dependencies]
http = { git = "https://github.com/user/yar-http.git", tag = "v0.3.1" }
json = { git = "https://github.com/user/yar-json.git", rev = "a1b2c3d" }
local_lib = { path = "../my-local-lib" }
```

Each dependency alias becomes the top-level import path segment. The alias
`std` is reserved for the compiler-owned standard library and is rejected:

```yar
import "http"
import "http/router"
```

Version specifiers (exactly one required for git dependencies):

- `tag` — a git tag (recommended)
- `rev` — an exact commit SHA
- `branch` — a branch name (development only)

### Lock File (`yar.lock`)

Auto-generated by `yar lock`. The file has explicit format `version = 1` and
records the complete reachable git dependency graph. Each package node pins an
exact commit and SHA-256 content hash. Its child edges repeat each child's
alias, git URL, and exact `tag`, `rev`, or `branch`; the target node records the
child's resolved commit and hash.

```toml
version = 1

[[package]]
name = "http"
git = "https://github.com/user/yar-http.git"
tag = "v0.3.1"
commit = "0123456789abcdef0123456789abcdef01234567"
hash = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"

[[package.dependencies]]
name = "tls"
git = "https://github.com/user/yar-tls.git"
tag = "v0.2.0"

[[package]]
name = "tls"
git = "https://github.com/user/yar-tls.git"
tag = "v0.2.0"
commit = "89abcdef0123456789abcdef0123456789abcdef"
hash = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
```

Commit `yar.lock` to version control. Full commit values are 40 lowercase
hexadecimal characters and identify cache entries. Package nodes and child
edges are emitted in alias order. A missing or unsupported lock version is
rejected; run `yar lock` to regenerate it. Regeneration performs normal full
resolution, so review the lock diff when a tag or branch may have moved.
`yar fetch` does not perform that resolution: it verifies valid cached entries
offline and requests the locked commit object directly from the recorded Git
URL only when an entry is missing.

Before compilation opens a dependency cache, and before `yar fetch` accesses
the cache or network, Yar reconciles the manifest-derived roots and the lock
graph. Alias, git URL, ref kind, and ref value must match exactly. Duplicate
package aliases or child edges, missing targets, dependency cycles, and
unreachable package nodes are errors. There is no root override for source/ref
conflicts.

When an import selects a locked git dependency, the compiler verifies its cache
tree against the lock hash before reading its manifest or source, then checks
that the manifest's git dependencies exactly match the node's recorded child
edges. A missing, unreadable, symlinked, hash-mismatched, or edge-mismatched
selected tree is a hard package-loading error with repair guidance;
compilation does not repair the cache or substitute a same-named stdlib
package. Unused dependencies and dependencies shadowed by local packages do
not require a cache.

Local `path` dependencies remain live, unhashed filesystem inputs and may be
declared only in the root `yar.toml`. Relative values are resolved from the
directory containing that manifest, not from the invocation directory. A root
path dependency's manifest may contribute git roots to reconciliation, but may
not declare another path dependency. A locked git package may not declare a
path dependency. Selecting a declared path alias requires its directory to
exist; it does not fall back to a same-named standard-library package.

Alias visibility is scoped to the importing source origin. The entry origin
uses aliases from the root manifest, a root path dependency uses aliases from
its own manifest, and a locked git origin uses its recorded child edges. Lock
reachability alone does not make an alias importable. Source that previously
imported a reachable transitive alias must declare that alias directly in its
own manifest.

Lock v1 and the cache format are unchanged. Lock v1 still requires one global
source/ref tuple per alias, even across different owner scopes; allowing two
owners to reuse the same alias for different targets requires a future lock v2.

### Commands

Every command accepts the optional prefix
`yar --manifest-path <path/to/yar.toml> <command> ...`; it must appear before
the command rather than among command arguments.

| Command                            | Description                      |
| ---------------------------------- | -------------------------------- |
| `yar new <directory>`              | Create a project with tests      |
| `yar init`                         | Create `yar.toml`                |
| `yar add <alias> <url> --tag=v1.0` | Add dependency                   |
| `yar remove <alias>`               | Remove dependency                |
| `yar fetch`                        | Download dependencies to cache   |
| `yar lock`                         | Regenerate `yar.lock`            |
| `yar update [alias]`               | Re-resolve and update `yar.lock` |

`yar update <git-alias>` replaces the selected dependency's graph, preserves
unrelated nodes required by other roots, merges compatible shared aliases using
the updated resolution, and prunes nodes that are no longer reachable. It
refuses to write when an unselected root is stale or a shared alias would
resolve to a different source/ref tuple. A path dependency has no independent
locked revision, so `yar update <path-alias>` is rejected with guidance to run
`yar lock`.

### Metadata Publication

`yar add` and `yar remove` resolve, reconcile, and serialize the complete
target manifest and lock state before changing project metadata. They publish
`yar.toml` together with the target `yar.lock`, including deletion of the lock
when no git roots remain. `yar lock` and `yar update` publish only the lock
state and preserve the manifest byte-for-byte.

A journal beside the selected manifest records the prior contents or absence of
both files. A failure before commit restores that prior pair. Explicit selection
recovers only its fixed manifest directory and never falls back. Automatic
discovery recognizes a prepared journal or completion marker even when the live
manifest is absent, recovers that candidate, and restarts its ancestor search
before reading metadata. A prepared interrupted transaction is rolled back; a
transaction that reached its commit phase keeps the target pair while cleanup
finishes. Success messages are printed only after commit and cleanup.
Resolution may warm verified content-addressed global dependency-cache entries
before publication; those cache entries are outside the project-metadata
transaction and are not rolled back. Existing metadata-file permissions are
preserved. Do not run another Yar CLI command against the same selected project
while dependency metadata publication or recovery is in progress, even from
another invocation directory.

### Resolution Order

For each import:

1. A `std/<package>` path resolves only within the embedded stdlib origin.
2. Otherwise, check the importer's same-origin package tree, including its self
   alias.
3. Check an alias declared directly by that origin.
4. Report an error. If the unresolved bare path is a known stdlib package, the
   diagnostic names the required `std/<package>` spelling.

Imports originating in embedded stdlib also use `std/<package>` and cannot
consult project or dependency sources.

### Cache

Dependencies are cached globally under `$HOME/Library/Caches/yar/deps/` on
macOS and `$HOME/.cache/yar/deps/` on other supported hosts. Override the root
with `YAR_CACHE`. The `tests` directory under this root holds saved test
results.

`yar fetch` verifies existing entries before reporting success. For a missing
entry it fetches the locked commit directly, checks the checkout's HEAD, lock
hash, and manifest edges in temporary storage, and only then publishes the
cache entry. If the remote cannot provide that object, fetch fails without
falling back to the recorded tag, branch, or revision; `yar lock` or
`yar update` is required to select a different commit. Cached git trees may
contain only real directories and regular files; symlinks and special
filesystem entries are rejected. A corrupt cache fails closed and is not
deleted automatically. A graph with no effective git roots needs no
`yar.lock`; `yar fetch` succeeds without creating a dependency cache.

## Not Implemented

The compiler does not currently implement:

- import aliases
- exceptions
- general application/runtime recovery beyond dependency-metadata recovery
