# YAR Decisions

This file records accepted, rejected, deferred, and withdrawn design decisions
so the same questions do not need to be re-litigated repeatedly.

Entries should be short and clear.

---

## Accepted

### Checking and code generation are separate stages

Status: accepted

Package loading, lowering, monomorphization, and semantic checking produce a
`CheckedProgram` that owns the program and its matching checker metadata. LLVM
generation accepts that paired value explicitly. The `check` command stops at
the checked-program boundary; commands that need IR or native code continue
through code generation.

### Errors are values

Status: accepted

YAR uses explicit error values and error-aware return types as its primary error
model.

### Named errors are package-owned declarations

Status: accepted

Packages declare errors with `error Name` or `pub error Name`. Code in the
declaring package uses `error.Name`; callers use `pkg.Name` for public errors.
An error's identity includes its origin-safe declaring package, so equal leaf
names from different packages remain distinct. Numeric codes are deterministic
within one compiled program but are not a stable cross-program ABI.

Private errors may cross an exported errorable API, but callers cannot name or
construct them. They can still propagate them, bind them in a handler, compare
obtained values, or stringify them. Stringification deliberately preserves the
legacy `"error.Name"` display and therefore is not an identity operation.

`error.MissingKey` and `error.Closed` are compiler-owned shared declarations
for maps, channels, and closed resources. Other host-backed errors belong to
the `fs`, `net`, `process`, or `env` package that exposes the operation.

### Propagation sugar with `?`

Status: accepted

`expr?` is allowed on `!T` and `error` expressions and propagates failure from
the current function. It is rejected inside a taskgroup body because every
accepted taskgroup path must reach the join; nested function literals are
separate propagation scopes.

### Local error handling with `or |err| { ... }`

Status: accepted

Local handling is supported as front-end sugar over explicit error checks and
control flow.

### Tasks own their inputs

Status: accepted

Each `spawn` starts a native thread, and its arguments and captures move into
that task. The ownership check therefore prevents two tasks from sharing a slice,
map, or pointer. Strings and channels are shared by atomic count. Function
values and file resources stay out, because they can hide a handle that two tasks
would use. An interface value crosses only when each type behind it has plain
values, channels, and other such interfaces, so that the copy for the task acts like the original. Results are exempt because the parent observes them
only after the join.

Spawn targets are limited to named functions and immediately called inline
function literals so the checker can validate the complete boundary. Bare
`i64` handles remain indistinguishable from ordinary integer values.

### Every task has an owner

Status: accepted

A task belongs to a taskgroup, a race, or a value of the type `task`. There is no
detached task, because nothing would stop it, and its errors would be lost. Without
owned tasks, a library that works in the background had to take the work of its caller
as a function, which could not use `return` and `?` of that caller. A drop already runs
at each exit from a scope, so it is the place to cancel and join. A clone does not own
the task: two owners would make the end of the task depend on the last of them.

### Runtime handles are validated registry IDs

Status: accepted

User-visible file handles and compiler-internal network handles are positive
process-local opaque `i64` tokens rather than native addresses. Tokens identify
a kind-checked registry slot and generation and resolve to synchronized mutable
state. Vacant slots may be reused only after advancing the generation, which
changes the full token; stale generations remain invalid, and exhausted
generations retire their slots rather than wrapping.
`net.Conn` and `net.Listener` are typed, opaque, share-safe references; raw
network IDs are not public stdlib surface.

Network close linearizes when it removes the ID from the registry. It wakes
blocked accept, read, and write operations with `error.Closed`, then waits for
those operations and the host resource to finish releasing. A connection
permits one reader and one writer concurrently while serializing operations in
the same direction. Write shutdown serializes after earlier writes, sends EOF,
and leaves the read half available until close. File close remains
non-interrupting and releases the host
file without an implicit durability sync.

Unknown, stale, and wrong-kind file or internal network IDs produce
`error.Closed`.
Invalid string-builder IDs terminate with the deterministic string-builder
runtime failure. This registry is a runtime safety boundary only: raw `i64`
values still have no compiler-visible nominal handle type or provenance.
`sb_string` deliberately retains a builder for reuse. One-shot builders use
`sb_finish` to extract and consume the handle or `sb_discard` to consume partial
state, preventing registry and retained-capacity growth in long-lived code.

### Sugar must lower to explicit semantics

Status: accepted

Language sugar is acceptable only when it maps cleanly onto simpler existing
semantics.

### Struct fields are package-private by default

Status: accepted

`pub field Type` explicitly exports a struct field. Same-package code may use
all fields, while external selector operations require public fields. If any
field is private, struct-literal construction belongs to the declaring package;
an all-private public struct is therefore opaque without an `opaque` keyword.
Private fields may use private types, public fields may not expose them, and
generic instantiations preserve declaration visibility and ownership. Enum
payload fields remain inherently public.

### Implicit zero initialization is package-relative

Status: accepted

Every value synthesized by an initializer-free local, omitted struct field, or
omitted fixed-array tail must have an implicit zero value accessible in the
package where synthesis occurs. Scalars, strings, pointers, slices, interfaces,
and channels have implicit zero values. Maps, function values, errors, and enums
require explicit values. Errorable `!T` values have no implicit zero and must
be handled before ordinary local binding.

Arrays recurse through their element type. Structs recurse through their field
types and may synthesize private fields only in the declaring package. The
owner may still zero its own private and resource structs; field visibility is
a package boundary, not a constructor-only invariant inside the owner. Generic
structs retain the generic declaration package as their private-field owner.

Zero interfaces remain valid nil interfaces with a deterministic method-call
trap. Zero channels behave as closed channels. Explicit initializers, fully
populated arrays, and explicit struct fields do not require their value type to
be implicitly zeroable.

### Documentation authority is explicit

Status: accepted

`docs/YAR.md`, `docs/stdlib.md`, and `docs/cli.md` are the public references for
the implemented language, standard library, and tool. `docs/context/`
is the contributor-facing description of the current architecture and its
operational boundaries. This file records locked decisions. Proposals preserve
design history and may contain explicitly labeled deferred or superseded work;
they do not override the implemented reference or current architecture.

### Memory has one owner and no collector

Status: accepted

Every value has one owner, and the compiler emits the code that frees it. User
code never frees storage, and allocation failure is an unrecoverable runtime
failure rather than part of the ordinary `error` model. This replaces the
runtime collector: programs have no collection pauses and free memory at
known points. The cost is that programs state when they keep or copy a value.

### Parameters borrow unless they say `move`

Status: accepted

Most functions only read their arguments, so the common case needs no syntax.
Results are always owned, so no signature needs a lifetime.

### Views are checked by use, not by scope

Status: accepted

A change to an owner makes its views stale, and only a later use of a stale view
is an error. This accepts more programs than a rule that locks the owner while a
view exists, and the message can name both lines.

### Strings and channels count their owners

Status: accepted

Text is immutable and channels synchronize their contents, so sharing them is
safe. An atomic count lets both copy freely between locals and tasks.

### Boolean operators are short-circuiting

Status: accepted

`&&` and `||` are supported for `bool` operands and lower to explicit
short-circuit control flow rather than eager evaluation.

### Integer arithmetic is wrapping with explicit division traps

Status: accepted

For `i32` and `i64`, addition, subtraction, multiplication, and unary negation
wrap to the operand width. Division and remainder terminate deterministically
for a zero divisor and for the signed overflow pair `MIN` and `-1`.

### Bare `for` loops

Status: accepted

`for { ... }` is an unconditional loop form equivalent to a true condition.
It reuses existing `break` and `continue` semantics and does not introduce a
separate `while` keyword.

### Imports and multi-file packages

Status: accepted

Packages may span multiple files, imports are explicit, cross-package references
stay qualified, and top-level declarations are package-local unless marked
`pub`. A package's compiler identity is `PackageId = (source origin,
source-relative subpath)`; import text is only a binding. The compiler-owned
`std/<package>` namespace resolves exclusively to embedded stdlib before any
project or dependency lookup. Other imports are scoped to the importer origin:
same-origin packages, then aliases declared by that origin, then error.
Dependency aliases cannot be named `std`, and unresolved bare names of known
stdlib packages receive a migration diagnostic. Package graphs, lowering, and
cycle checks retain typed `PackageId` values, and lowering emits origin-safe
canonical symbols. Distinct imports with the same final qualifier segment are
rejected as ambiguous.

### Slices

Status: accepted

YAR supports `[]T`, slice literals, `s[i:j]`, indexing, `len(slice)`, and
explicit `append(slice, value)` reassignment with runtime bounds checks.

### Typed pointers and recursive data

Status: accepted

YAR supports explicit `*T` pointers, `&expr`, `*expr`, `nil`, and recursive
data through pointer indirection rather than direct inline containment.
Dereferencing `nil` terminates with a deterministic runtime error.

### Enums and exhaustive `match`

Status: accepted

YAR supports closed enums with plain and payload cases plus statement-form,
exhaustive `match` over enum values.

### Host filesystem and path stdlib

Status: accepted

YAR exposes host filesystem access through stdlib packages rather than new
syntax-level builtins. `path` stays pure Yar code, while the small `fs` surface
lowers to runtime shims with stable user-visible error names.

### Sorting helpers

Status: accepted

YAR exposes deterministic in-place sorting through a small stdlib `sort`
package rather than new builtins or syntax. The initial surface is
`sort.strings([]str)`, `sort.i32s([]i32)`, and `sort.i64s([]i64)`.

### Methods

Status: accepted

YAR supports methods on named struct types with explicit value or pointer
receivers. Method calls use `value.method(...)`, exported methods use `pub`,
receiver matching is exact, and methods lower to ordinary functions with an
explicit receiver argument.

### Closures

Status: accepted

YAR supports anonymous function literals and first-class function types.
Closures capture outer locals lexically by value, calls through function
values are explicit, and captured outer bindings are read-only inside closure
bodies in the current implementation.

### Named functions are values

Status: accepted

A non-generic top-level function, or an exported `pkg.name`, can be used as a
value of its declared function type. Lowering turns each reference into a
capture-free forwarding literal, so closures remain the only function-value
representation. Callback-heavy APIs such as route tables name handlers
directly instead of repeating their signatures. Generic and `noreturn`
functions are rejected until the language can express them as values.

### Interfaces

Status: accepted

YAR supports named interfaces with method requirements only. Concrete
satisfaction is implicit, exact receiver matching still applies, interface
values lower to boxed data plus method tables, and interface-to-interface
conversion is limited to the same exact interface type in the current
implementation.

### Testing framework with `yar test`

Status: accepted

YAR provides a `testing` stdlib package and a `yar test` CLI command. Test files
use the `_test.yar` suffix and are excluded from normal builds and imported
packages. `yar test` includes only the selected entry package's test files and
diagnoses every malformed `test_*` declaration. Valid tests follow the
`fn test_*(t *testing.T) void` convention without receivers, type parameters,
or an errorable return. Assertions use generic standalone functions
(`testing.equal[V]`) with rich failure messages via the `to_str` builtin. The
test runner is a generated Yar `main()` injected at compile time.

### `to_str` builtin

Status: accepted

YAR provides a compiler-provided `to_str` builtin that converts primitive values
(`i32`, `i64`, `bool`, `str`, `error`) to their string representation. This is
polymorphic like `len` — the compiler selects the conversion strategy based on
argument type. This eliminated the need for type-specific assertion functions in
the testing package.

### Error comparison and error expressions

Status: accepted

Error values support `==` and `!=` comparison. Declared local `error.Name` and
imported public `pkg.Name` expressions are valid outside return statements,
enabling patterns like `testing.equal[error](t, err, fs.NotFound)`. Errors are
program-local `i32` codes internally, so comparison uses integer `icmp`.

### Dependency management

Status: accepted

Yar supports external dependencies through `yar.toml` manifests and `yar.lock`
lock files. Dependencies are git repositories identified by short alias names.
There is no central registry, no semver range resolution, and no parser changes.
The prefix `yar --manifest-path <path/to/yar.toml> <command> ...` explicitly
selects one project and never falls back. Without it, compilation commands use
the nearest ancestor manifest from the entry directory, while dependency
commands use the nearest ancestor from the invocation directory. `init` always
targets the invocation directory or an explicit new root instead of discovering
ancestors. `add` creates in the invocation directory when discovery finds no
manifest or at an absent explicit target. Other explicit commands and
non-creating dependency commands require a manifest; automatic compilation may
remain manifestless. Invalid nearest candidates fail closed.
The selected manifest directory anchors `yar.lock`, transaction state, the root
package tree, and manifest-relative dependency paths while entry and output
arguments and program working directories remain invocation-relative.
The explicit `version = 1` lock graph records each git package's exact
commit/hash and full alias/git/ref child edges. Git declarations in the root
manifest and manifests of root path dependencies, plus every lock edge, must
match lock nodes exactly before dependency cache or network access. Duplicate
aliases or edges, missing nodes, cycles, source/ref conflicts, and unreachable
nodes are rejected. There is no root override.

Dependency bindings are owner-scoped. The entry origin receives root-manifest
aliases, each root path origin receives aliases from its own manifest, and each
locked git origin receives aliases from its lock node's child edges. A reachable
transitive alias is not visible unless the importing origin declares it. When a
locked dependency is selected, its cache tree is verified before its manifest
or source is read, then its declared git dependencies are checked against the
recorded child edges. Missing, mismatched, or edge-divergent selected trees fail
package loading; unused entries do not require a cache.

Lock v1 and the cache layout remain unchanged and retain global alias/source
uniqueness: the same alias cannot name different targets in different owner
scopes. True owner-local alias reuse requires lock v2. Source that relied on
global visibility of a reachable transitive alias must add a direct declaration
to the importing origin's manifest.

Fetching an existing lock verifies valid cached entries offline. Each missing
entry requests the locked commit object directly rather than re-resolving its
recorded ref; an unavailable object fails without ref fallback. Fresh checkouts
are verified before publication, and lock generation never derives a trusted
hash from cache content that differs from the fresh checkout.
Project dependency metadata is published as one recoverable transition.
`add`/`remove` compute and serialize the target manifest plus lock presence or
contents before publication; `lock`/`update` preserve manifest bytes. A
prepared journal restores the prior pair after pre-commit failure or
interruption, while a completion marker retains the target pair through
idempotent cleanup. Explicit selection recovers only its fixed project and never
falls back. Automatic discovery recognizes transaction state without a live
manifest, recovers that candidate, and restarts its ancestor search before
reading metadata. Success output follows commit and cleanup. Verified global
cache warming is outside this transaction. No other Yar CLI command may target
that selected project concurrently while metadata changes, even from another
invocation directory.
Local path dependencies remain live and unhashed and may be declared only in
the root manifest. Relative values are resolved from that manifest's directory.
Their manifests may contribute git roots but may not declare another path
dependency; locked git packages may not declare path dependencies either. A
selected path alias must exist and cannot fall through to a same-named stdlib
package. A targeted git update replaces its reachable graph, preserves nodes
unrelated to the selected graph, refreshes compatible shared nodes, and prunes
orphans; a targeted path update requires full `yar lock` reconciliation.

### Generics

Status: accepted

YAR supports generic structs and functions with explicit type parameters and
explicit type arguments at every use site. A monomorphization pass rewrites
instantiations before semantic checking and code generation. The current scope
has no inference, constraints, generic enums, generic methods, or methods on
instantiated generic types.

### Basic string operations

Status: accepted

YAR supports byte-oriented string operations: `len(str)`, `==`/`!=` comparison,
`+` concatenation, `s[i]` byte indexing returning `i32`, and `s[i:j]` byte
slicing returning `str`. Out-of-range operations trap at runtime.

### Standard library

Status: accepted

The compiler embeds a standard library written in Yar. Its packages use the
reserved import paths `std/strings`, `std/utf8`, `std/conv`, `std/sort`,
`std/path`, `std/fs`, `std/io`, `std/process`, `std/env`, `std/stdio`,
`std/net`, `std/http`, `std/url`, `std/json`, `std/sql`, `std/crypto`,
`std/time`, and `std/testing`. Direct and stdlib-internal imports
resolve only to the embedded stdlib origin and cannot be shadowed by project or
dependency sources.

### HTTP server control flow and framing stay explicit

Status: accepted

`std/http` exposes typed server and connection resources rather than a hidden
forever-running server loop. Callers own accept loops, concurrency,
cancellation, logging, and error policy. Each served connection incrementally
parses one strict HTTP/1.1 request under explicit byte limits and fixed
deadlines, writes one validated response, and closes. The package supports
bounded `Content-Length` and chunked bodies while rejecting ambiguous framing
and response splitting. The client uses the same limits and parsers, and
for `https` it always verifies the certificate. Keep-alive and streaming bodies
require separate designs.

### HTTP routing is declarative and strict

Status: accepted

Routes are values built by `http.route` and validated together by
`http.router`, which rejects conflicting shapes up front. Patterns use
`{name}` and a final `{name...}`, match percent-decoded segments, keep trailing
slashes significant, and pick the most specific literal-first match. The router
answers `404`, `405` with `Allow`, and bad escapes itself, and `Router.serve`
has the handler shape so it composes with `Connection.serve` without a
framework layer. Middleware and extractors are left to plain functions.

### JSON is an explicit value tree

Status: accepted

Without reflection, `std/json` models documents as a public `json.Value` enum.
Programs convert between their own types and values with ordinary code.
Numbers keep validated text because Yar has no floating-point type and text is
exact. Parsing is strict, rejects duplicate names, and bounds nesting at 128;
encoding validates caller-built values the same way.

### Time values keep domains nominal and UTC-only

Status: accepted

`std/time` separates wall-clock `Timestamp`, process-local `Instant`, and
`Duration` as package-owned structs, so cross-domain arithmetic is a type
error. Arithmetic is checked instead of wrapping. Only the wall clock, the
monotonic clock, and sleep are host intrinsics; calendar conversion and RFC
3339 text are deterministic Yar code. Local and named timezones, timers, and
cancellable sleep need separate designs and never mutate process-global `TZ`.

### URL decoding is shared stdlib policy

Status: accepted

`std/url` owns percent-encoding and ordered form-query parsing so the router,
handlers, and form bodies share one strict decoder.

### Text and UTF-8 helpers

Status: accepted

Helper functions for text-heavy programs live in stdlib packages (`strings`,
`utf8`, `conv`) rather than as builtins. Three new builtins (`chr`, `i32_to_i64`,
`i64_to_i32`) provide the minimal compiler-level support needed. The stdlib
packages provide `utf8.decode`, `utf8.width`, rune classification, integer
parsing, integer-to-string conversion, and single-byte string construction.

### Maps

Status: accepted

Maps are a built-in `map[K]V` associative container. Key types are restricted to
`bool`, `i32`, `i64`, and `str`. Map lookup returns `!V` with `error.MissingKey`
on absent keys, keeping missing-key handling explicit and compatible with YAR's
error model. `has`, `delete`, `keys`, and `len` are provided as builtins.
`keys(m)` returns a snapshot `[]K` with unspecified order. Maps are
heap-allocated opaque handles backed by an open-addressing hash table in the
runtime. The current surface has no live iteration protocol, ordering
guarantees, or set syntax.

### Compound assignment operators

Status: accepted

YAR supports `+=`, `-=`, `*=`, `/=`, and `%=` for integer arithmetic and string
`+` concatenation. The assignment target is evaluated exactly once. Map
elements do not support compound assignment because lookup is errorable.

### Open-ended slice syntax

Status: accepted

YAR supports `s[i:]` (end defaults to `len(s)`) and `s[:j]` (start defaults to
`0`) for both slices and strings. The full `s[i:j]` form remains supported.

### Single-field enum positional constructors

Status: accepted

Payload enum cases with exactly one field accept positional syntax:
`Enum.Case(value)` as sugar for `Enum.Case{field: value}`. Multi-field cases
keep keyed syntax only. The keyed form remains valid for all cases.

### Compiler CLI process contract

Status: accepted

Root and per-command help are side-effect-free information paths, and release
builds report the release version injected by the packaging system. `yar run`
accepts host program arguments only after an explicit `--` delimiter and
forwards them unchanged; the program's numeric exit status is propagated.

External native-build, test-binary, and Git work uses caller-created absolute
deadlines through one shared process-control boundary. Cargo and clang share a
build deadline, a generated test binary has its own deadline, and all Git
subprocesses in one dependency command share a deadline. A `yar run` user
program has no default deadline. Timed subprocesses use Unix process groups or
Windows Job Objects so cleanup follows descendant termination; Unix descendants
that deliberately create a new session remain outside process-group
containment. Missing executables are preserved as typed errors with the named
tool rather than flattened into generic I/O failures.

### Target runtime bundle contract

Status: accepted

Native builds consume one strict target runtime bundle rather than an untyped
archive path. The bundle declares an exact target triple, bundle-format epoch,
runtime-ABI epoch, compiler-compatibility epoch, one relative static archive,
and ordered native-library names. All metadata is validated before `clang`
runs; raw linker arguments are not bundle surface. `YAR_RUNTIME_BUNDLE` selects
an explicit bundle, release installations use `runtimes/<target-triple>/`, and
host source builds reuse the same checked-in manifests with a Cargo-built
archive. `YAR_RUNTIME_ARCHIVE` is rejected with migration guidance.

---

### Tests, services, race, and derives are language features

Status: accepted

Test blocks, `assert`, property inputs, `needs`/`provide`, `race`, string
interpolation, and `@derive(json)` are syntax, not libraries. A library cannot
show the source of a failed assertion, check that a service is bound, or cancel a
losing task without extra code in every program. Each form desugars before type
checking into functions, interfaces, taskgroups, and concatenation, so there is
no second semantic model. The new words are contextual and stay valid names.

The user chose capability over a minimal surface. This narrows the earlier rule
that the language earns new surface slowly. Derives are a closed set owned by the
compiler. User-defined macros stay out.

Cancellation is cooperative. The runtime wakes blocking operations with an
error and never stops a thread. Race losers are always joined.

---

### The outside world is reached only through services

Status: accepted

Files, the clock, the network, processes, the environment, output, and random bytes are
interfaces, and the free functions that reached them are gone. While both ways existed,
a signature without `needs` said nothing, so a reader had to check the whole call tree.

Public functions, `main`, and tests write their services, and the compiler infers them for
private functions. A written list on every function would copy the same names through each
helper, and an inferred list on public functions would let a change deep in a package
change its contract without a diff in the signature.

Only `main` and tests receive the real services. A library therefore cannot reach more
than its caller has, and the list of `main` covers its dependencies too. `print` counts as
a service, except in `main` and tests, where a declaration would be noise in each program.

Methods cannot have `needs`: a method satisfies an interface by its signature, and an
interface value would hide the list. A struct holds its services in fields instead.
Function types do not show services either. A value carries what its creator had, so the
guarantee is about what a function can obtain, and not about what it is handed.

---

### WebAssembly runs tasks one after the other

Status: accepted

The target has no threads. A task runs up to its end when other code waits. A
channel wait that nothing can end, or a `race` that needs a switch between started
tasks, stops with a runtime failure, because a wrong winner or a silent hang is
harder to find. Outside a `race`, sleeps do not order the effects of tasks.

---

### LLVM comes from the computer

Status: accepted

Yar loads an installed LLVM library to make machine code, and uses `clang` when
there is none. A bundled LLVM would give the same code on each computer, but it
makes each release many times larger and still needs a system linker.

---

## Rejected

### `try` / `catch` style default error model

Status: rejected

YAR does not use exception-style primary error handling.

### Hidden exception-like control flow

Status: rejected

The language should not hide non-local control flow behind implicit mechanisms.

### Feature growth without written semantics

Status: rejected

Features should not be added purely from intuition or implementation momentum.

---

## Withdrawn

### The original HTTP server contract

Status: withdrawn

The original `std/http` experiment was removed because single-read request
parsing, ambiguous framing, unvalidated response headers, and an unbounded
connection lifecycle were not a safe server contract. HTTP serving requires a
new accepted design with bounded streaming, deadlines, strict framing, resource
ownership, and adversarial socket tests. The later bounded HTTP/1.1 design does
not revive this withdrawn contract.

### Routing without a safe HTTP server substrate

Status: withdrawn

The routing proposal depended on the removed server contract. Its routing model
was not independently rejected. Proposal 0034 now provides routing on the
bounded server connection API without reviving the withdrawn design.

---

## Decision Update Rule

Any meaningful design decision should be recorded here when it becomes accepted,
rejected, explicitly deferred, or withdrawn.
