# How Yar is designed

These pages are for people who want to change the language. To learn what Yar does
today, read [the language reference](../YAR.md).

- [Vision](vision.md): what Yar wants to be, and what it does not
- [Process](process.md): how a change becomes part of the language
- [Roadmap](roadmap.md): ideas for the future, without a promise
- [Decisions](decisions.md): why things are the way they are
- [Proposal template](proposal-template.md): where a new feature starts
- [Architecture](../context/context-map.md): how the compiler and the runtime work

A proposal records a design and the reasons behind it at the time it was written, so it
can be out of date. What Yar really does is decided by the code and its tests.

## Proposal states

`Status` is design-only: `exploring`, `proposed`, `accepted`, `rejected`,
`deferred`, or `withdrawn`.

`Implementation` is delivery-only: `not started`, `partial`, `implemented`, or
`removed`.

## Proposal registry

| ID | Proposal | Status | Implementation |
| --- | --- | --- | --- |
| 0000 | [Minimal Runtime-Managed Memory](proposals/0000-minimal-memory-management.md) | withdrawn | removed |
| 0001 | [Boolean Operators](proposals/0001-bool-operators.md) | accepted | implemented |
| 0002 | [Imports and Multi-File Packages](proposals/0002-imports-and-multi-file-packages.md) | accepted | implemented |
| 0003 | [Slices](proposals/0003-slices.md) | accepted | implemented |
| 0004 | [Enums / Tagged Unions](proposals/0004-enums-and-tagged-unions.md) | accepted | implemented |
| 0005 | [Pointers and Recursive Data](proposals/0005-pointers-and-recursive-data.md) | accepted | implemented |
| 0006 | [Basic String Operations](proposals/0006-basic-string-operations.md) | accepted | implemented |
| 0007 | [Maps](proposals/0007-maps.md) | accepted | implemented |
| 0008 | [Text and UTF-8 Helpers](proposals/0008-text-and-utf8-helpers.md) | accepted | implemented |
| 0009 | [Host Filesystem and Path Utilities](proposals/0009-host-filesystem-and-path-utilities.md) | accepted | implemented |
| 0010 | [Host Process and Environment](proposals/0010-host-process-and-environment.md) | accepted | implemented |
| 0011 | [Map Key Enumeration](proposals/0011-map-key-enumeration.md) | accepted | implemented |
| 0012 | [Sorting Helpers](proposals/0012-sorting-helpers.md) | accepted | implemented |
| 0013 | [Methods](proposals/0013-methods.md) | accepted | implemented |
| 0014 | [Generics](proposals/0014-generics.md) | accepted | implemented |
| 0015 | [Closures](proposals/0015-closures.md) | accepted | implemented |
| 0016 | [Interfaces](proposals/0016-interfaces.md) | accepted | implemented |
| 0017 | [Garbage Collection](proposals/0017-garbage-collection.md) | withdrawn | removed |
| 0018 | [Error Comparison and Error Expressions](proposals/0018-error-comparison.md) | accepted | implemented |
| 0019 | [`to_str` Builtin](proposals/0019-to-str-builtin.md) | accepted | implemented |
| 0020 | [Testing Framework](proposals/0020-testing-framework.md) | accepted | implemented |
| 0021 | [Cross-Platform Build and Runtime](proposals/0021-cross-platform-build.md) | accepted | implemented |
| 0022 | [Dependency Management](proposals/0022-dependency-management.md) | accepted | implemented |
| 0023 | [TCP Networking](proposals/0023-tcp-networking.md) | accepted | implemented |
| 0024 | [Time Values and UTC](proposals/0024-time.md) | accepted | implemented |
| 0025 | [Structured Concurrency](proposals/0025-concurrency.md) | accepted | implemented |
| 0026 | [Bounded HTTP/1.1 Server](proposals/0026-http-server.md) | accepted | implemented |
| 0027 | [HTTP Routing](proposals/0027-http-routing.md) | withdrawn | removed |
| 0028 | [Streaming Resource Model](proposals/0028-streaming-resource-model.md) | accepted | implemented |
| 0029 | [Struct Field Visibility and Package-Owned Construction](proposals/0029-struct-field-visibility.md) | accepted | implemented |
| 0030 | [Package-Owned Error Declarations and Identity](proposals/0030-package-owned-errors.md) | accepted | implemented |
| 0031 | [Package-Relative Implicit Zero Initialization](proposals/0031-implicit-zero-initialization.md) | accepted | implemented |
| 0032 | [Named Functions as Values](proposals/0032-named-function-values.md) | accepted | implemented |
| 0033 | [URL Encoding and Query Parsing](proposals/0033-url-package.md) | accepted | implemented |
| 0034 | [HTTP Routing on the Bounded Server](proposals/0034-http-routing.md) | accepted | implemented |
| 0035 | [JSON Values](proposals/0035-json-package.md) | accepted | implemented |
| 0036 | [Test Blocks, Services, Race, and Derives](proposals/0036-tests-services-race-derive.md) | accepted | implemented |
| 0037 | [Ownership](proposals/0037-ownership.md) | accepted | implemented |
| 0038 | [Saved Test Results](proposals/0038-saved-test-results.md) | accepted | implemented |
| 0039 | [Language Server](proposals/0039-language-server.md) | accepted | implemented |
| 0040 | [Model Checking](proposals/0040-model-checking.md) | accepted | implemented |
| 0041 | [Command-Line Derive](proposals/0041-command-line-derive.md) | accepted | implemented |
| 0042 | [HTTP Client](proposals/0042-http-client.md) | accepted | implemented |
| 0043 | [TLS Client](proposals/0043-tls-client.md) | accepted | implemented |
| 0044 | [Simulated Clock](proposals/0044-simulated-clock.md) | accepted | implemented |
| 0045 | [SQL Database](proposals/0045-sql.md) | accepted | implemented |
| 0046 | [TLS Server](proposals/0046-tls-server.md) | accepted | implemented |
| 0047 | [HTTP Derive](proposals/0047-http-derive.md) | accepted | implemented |
| 0048 | [Bit Operators](proposals/0048-bit-operators.md) | accepted | implemented |
| 0049 | [WebAssembly Target](proposals/0049-webassembly-target.md) | accepted | implemented |
| 0050 | [Owned Tasks](proposals/0050-owned-tasks.md) | accepted | implemented |
| 0051 | [Strict Services](proposals/0051-strict-services.md) | accepted | implemented |
