# Context Map

This map indexes current contributor-facing internal context. For public
implemented behavior, use [the language](../YAR.md), [the standard
library](../stdlib.md), and [the yar tool](../cli.md). For design process,
decisions, future planning, and the proposal registry, use the
[language-design index](../language/README.md).

## Core

- [summary.md](summary.md) — Project-wide view of the compiler, package model,
  runtime boundary, and implemented capabilities.
- [terminology.md](terminology.md) — Stable terms used by the compiler, lowered
  program, stdlib, and runtime contract.
- [practices.md](practices.md) — Enforced invariants and recurring
  compiler/runtime rules.

## Domains

- [domains/compiler-pipeline.md](domains/compiler-pipeline.md) — Internal stage
  boundaries, package loading, lowering, and code-generation responsibilities.
- [domains/concurrency.md](domains/concurrency.md) — Taskgroup semantics,
  channel operations, runtime behavior, and current platform limits.
- [domains/language-slice.md](domains/language-slice.md) — Supported
  source-level constructs, types, and semantic limits.
- [domains/error-model.md](domains/error-model.md) — Package-owned error
  declarations and identity, propagation sugar, host mappings, and
  unhandled-error behavior.
- [domains/stdlib.md](domains/stdlib.md) — Embedded standard library design,
  package surfaces, and host-intrinsic boundary.
- [domains/dependency-management.md](domains/dependency-management.md) —
  Git-based dependency management via `yar.toml` and `yar.lock`, resolution
  order, fetching, caching, and CLI commands.
- [domains/tooling.md](domains/tooling.md) — Language authority and external
  tooling projection boundaries.

## Flows

- [flows/source-to-native.md](flows/source-to-native.md) — Command-level path
  from source file to diagnostics, IR, binary, and execution.

## Platform

- [platform/toolchain-runtime.md](platform/toolchain-runtime.md) — External
  toolchain dependency and embedded runtime boundary.
- [platform/ci-cd.md](platform/ci-cd.md) — GitHub Actions CI gates, tag-based
  release CD, GoReleaser artifacts, and release operator path.
