# The yar tool

- [Install](#install)
- [Agents](#agents)
- [Commands](#commands)
- [Tests that run again](#tests-that-run-again)
- [Editors](#editors)
- [Projects and dependencies](#projects-and-dependencies)
- [Build for another platform](#build-for-another-platform)
- [Environment variables](#environment-variables)

## Install

Yar needs `clang` to link programs:

| Platform | Command |
| --- | --- |
| macOS | `xcode-select --install` |
| Debian, Ubuntu | `sudo apt install clang` |
| Fedora | `sudo dnf install clang` |

**From a release.** Download the archive for your platform from the
[releases page](https://github.com/yarlson/yar/releases), unpack it, and add the
directory to your `PATH`. Keep the `runtimes` directory next to the `yar` program,
because Yar links the runtime from there into the programs you build.

**From source.** With a stable Rust toolchain installed:

```bash
git clone https://github.com/yarlson/yar.git
cd yar
cargo build --release -p yar-cli
./target/release/yar --version
```

A `yar` built this way loads its runtime from the source directory, which must stay in
place.

**On Windows**, Yar builds programs for `x86_64-pc-windows-gnu`, so it needs a `clang`
that can link for that target, along with the MinGW-w64 libraries.

### LLVM

If an LLVM library of version 18 or newer is installed, Yar generates machine code
in-process and uses `clang` only for linking, which makes builds slightly faster. The
library is part of Homebrew's `llvm` package on macOS and is usually installed with
`clang` on Linux. Without it, and always on Windows, `clang` also generates the machine
code.

## Agents

Language models have no training data for Yar, so each version of `yar` contains its own
documentation, which always matches the compiler:

```bash
yar docs                              # the guide, and the list of topics
yar docs errors ownership std/http    # the reference for these topics
yar docs stdlib                       # a complete page
```

The complete pages are `language`, `stdlib`, `tool`, and `style`. An unknown topic
prints the list and exits with status 2.

`yar new` and `yar init` write files that send an agent to `yar docs`:

| File | Who reads it |
| --- | --- |
| `AGENTS.md` | most agents, at the start of each session |
| `CLAUDE.md` | Claude Code; it includes `AGENTS.md` |
| `.agents/skills/yar/SKILL.md` | Codex and other agents that use this directory |
| `.claude/skills/yar/SKILL.md` | Claude Code |

Commit these files. They contain no language rules, only the instruction to run
`yar docs`, so they remain valid after an upgrade. Yar never modifies existing files. If
the project already has an `AGENTS.md`, add this line to it:

```text
Before you read or write a .yar file, run `yar docs`.
```

`yar init` fails if a `yar.toml` exists. To add the skill to such a project, run
`npx skills add yarlson/yar`. Agents without access to the `yar` program can read
[`llms.txt`](llms.txt).

## Commands

| Command | What it does |
| --- | --- |
| `yar new <directory>` | Create a project with a program, tests, and [files for agents](#agents). |
| `yar docs [topic...]` | Print the guide or the reference for this version. |
| `yar run [path] [-- <arguments>]` | Build and run a program. |
| `yar test [--fresh] [path]` | Run the tests. |
| `yar check [path]` | Report errors without a build. |
| `yar build [path] [-o <output>]` | Make an executable. |
| `yar emit-ir [path]` | Print the LLVM IR. |
| `yar lsp` | Serve an editor. |
| `yar init` | Create a `yar.toml` and [files for agents](#agents) in this directory. |
| `yar add`, `remove`, `fetch`, `lock`, `update` | Manage [dependencies](#projects-and-dependencies). |

`path` can be a file or a directory, and defaults to the current directory. Run
`yar <command> --help` for the details of a command.

- `yar run` gives your program its own arguments after `--`, and exits with the
  status of your program.
- `yar check` includes the tests of the package that you name, which can be a library.
- The executable has no debug information and no names of your functions, which keeps
  it small.
- `yar build` writes `a.out` when you give no `-o`. On Windows this is `a.exe`, and
  for WebAssembly it is `a.wasm`.
- `yar test` exits with 0 when every test passes, and with 1 otherwise.

## Tests that run again

`yar test` remembers which tests passed. If nothing that a test can reach has changed
since then, it skips the test and shows `PASS: name (cached)`.

- A failed test always runs again.
- A test always runs when it can reach the output, files, the network, the clock,
  the environment, a process, or a task. If it replaces that part with one in
  memory, such as `fs.memory()`, it can be skipped.
- A different runtime, C compiler, LLVM, or target runs every test again.
- `yar test --fresh` runs every test.

## Editors

`yar lsp` is a language server for any editor with LSP support. It provides diagnostics,
hover text, definitions, references, symbols, and completion. It does not support
formatting or renaming, and go to definition does not open standard library sources.

### Neovim

In Neovim 0.11 or later:

```lua
vim.filetype.add({ extension = { yar = "yar" } })
vim.lsp.config.yar = { cmd = { "yar", "lsp" }, filetypes = { "yar" } }
vim.lsp.enable("yar")
```

Highlighting, folding, and indentation come from the
[Tree-sitter grammar](https://github.com/yarlson/tree-sitter-yar), and its README
explains how to set it up with `lazy.nvim`.

### JetBrains

The [JetBrains plugin](https://github.com/yarlson/yar-jetbrains) works in IntelliJ
IDEA 2024.3 or later. It is not in the Marketplace yet and must be built from source with
JDK 25:

```bash
git clone https://github.com/yarlson/yar-jetbrains.git
cd yar-jetbrains
./gradlew buildPlugin
```

Then open **Settings > Plugins**, choose **Install Plugin from Disk**, and select the
zip file in `build/distributions`. The plugin runs `yar check` for diagnostics, so
`yar` must be on your `PATH` or set in `YAR_PATH`.

## Projects and dependencies

A project is a directory with a `yar.toml`, which is optional for programs without
dependencies. There is no central package registry: a dependency is a Git repository or a
local directory.

```bash
yar add router https://github.com/user/router.git --tag=v1.0.0
yar add shared --path=../shared
```

```toml
[package]
name = "myapp"

[dependencies]
router = { git = "https://github.com/user/router.git", tag = "v1.0.0" }
shared = { path = "../shared" }
```

The key is the import name: `import "router"`, or `import "router/middleware"` for a
directory inside the repository. The name `std` is reserved.

| Command | What it does |
| --- | --- |
| `yar add <name> <url> --tag=<tag>` | Add a Git dependency. `--rev` and `--branch` work too. |
| `yar add <name> --path=<directory>` | Add a local dependency. |
| `yar remove <name>` | Remove a dependency. |
| `yar fetch` | Download what `yar.lock` lists. |
| `yar update [name]` | Look for new commits, and write `yar.lock`. |
| `yar lock` | Write `yar.lock` again from `yar.toml`. |

### The lock file

`yar.lock` records the exact commit and a hash of every Git dependency, including the
transitive ones. Commit it to make builds reproducible, and run `yar fetch` after a fresh
clone.

- `yar.toml` and `yar.lock` must agree. If they do not, the build stops, and
  `yar lock` repairs it. Look at the changes, because a tag or a branch can point
  to a new commit.
- Yar checks the hash before it uses a dependency. It never replaces a damaged or
  missing one with something else.
- `yar fetch` downloads the recorded commit. If the commit is gone, it fails.
- `yar add` and `yar remove` change both files together, or neither.
- Do not run two of these commands in one project at the same time.

### Rules for dependencies

- You can import only what your own `yar.toml` lists. If a dependency uses
  `router` and you want it too, add it.
- In one build, a name means one repository and one version. If two dependencies
  use the same name for different things, the build fails, and you cannot
  override this.
- Only your own project can have local dependencies. Their files are read as they
  are, without a hash. A path is relative to the `yar.toml`.
- Dependencies cannot form a cycle.

### Which project

Yar uses the nearest `yar.toml` in the directory of the program or its parents. Dependency
commands search from the current directory instead, and `yar init` always creates the file
in the current directory.

To select a project explicitly, put this option before the command:

```bash
yar --manifest-path ../app/yar.toml test
```

Other paths on the command line remain relative to the current directory, which is also
the working directory of the program.

## Build for another platform

To cross-compile, set both `YAR_OS` and `YAR_ARCH`:

```bash
YAR_OS=linux YAR_ARCH=arm64 yar build -o app
```

| `YAR_OS` | `YAR_ARCH` |
| --- | --- |
| `darwin` | `amd64`, `arm64` |
| `linux` | `amd64`, `arm64` |
| `windows` | `amd64` |
| `wasi` | `wasm` |

Cross-compiling requires:

1. A `clang` that can link for that platform, with the libraries of its system.
2. The Yar runtime for that platform. It is in the release archive for the
   platform, under `runtimes`. Set `YAR_RUNTIME_BUNDLE` to the directory that
   contains `yar-runtime.toml`.

`yar run` and `yar test` support only the host platform.

### WebAssembly

Yar targets WASI preview 1 and links with `wasm-ld`, which is part of LLD. The releases
do not include the WebAssembly runtime yet, so it must be built from a source checkout:

```bash
rustup target add wasm32-wasip1
./scripts/build-release-runtime.sh wasm32-wasip1
export YAR_RUNTIME_BUNDLE=$PWD/dist/runtime/wasm32-wasip1

YAR_OS=wasi YAR_ARCH=wasm yar build main.yar -o main.wasm
node scripts/run-wasi.mjs main.wasm .
```

WebAssembly programs have no threads, sockets, child processes, or file locks, so calls
that need them return errors, and `std/sql` can open only `:memory:`. Tasks run
cooperatively, as described in [WebAssembly](YAR.md#webassembly).

## Environment variables

| Variable | Meaning |
| --- | --- |
| `CC` | The C compiler to use instead of `clang`. It then makes the machine code too. |
| `YAR_OS`, `YAR_ARCH` | The platform to build for. |
| `YAR_RUNTIME_BUNDLE` | The directory with the runtime for that platform. |
| `YAR_BUILD_TIMEOUT_SECS` | The limit for a build. The default is 30 seconds. |
| `YAR_TEST_TIMEOUT_SECS` | The limit for a test program. The default is 30 seconds. |
| `YAR_GIT_TIMEOUT_SECS` | The limit for the Git work of one command. The default is 300 seconds. |
| `YAR_CACHE` | The directory for dependencies and saved test results. |
| `YAR_MEMORY_CHECK` | Set to `1`, it makes a Yar program stop on a leak or a double free. Only for tests. |

The cache defaults to `~/Library/Caches/yar` on macOS and `~/.cache/yar` elsewhere, and
can be deleted at any time.

For `yar run`, the build limit covers only the build, not the program.
