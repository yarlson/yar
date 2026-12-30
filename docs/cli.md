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

A `yar` built this way looks for its runtime in the source directory, so don't move or
delete that directory afterwards.

**On Windows**, Yar builds programs for `x86_64-pc-windows-gnu`, so it needs a `clang`
that can link for that target, along with the MinGW-w64 libraries.

### LLVM

If Yar finds an LLVM library, version 18 or newer, it generates the machine code itself
and uses `clang` only to link, which makes builds a little faster. On macOS, the library
comes with Homebrew's `llvm` package, and on Linux it's usually installed along with
`clang`. You don't have to have it: without the library, and always on Windows, `clang`
does all the work.

## Agents

Yar assumes that a coding agent will write most of the code. Since no model has learned
Yar, each version of `yar` contains its own documentation, so what an agent reads always
matches the compiler it's using:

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
`yar docs`, so they stay correct when you upgrade Yar. Yar never changes a file that
already exists, so if your project has its own `AGENTS.md`, add this line to it
yourself:

```text
Before you read or write a .yar file, run `yar docs`.
```

`yar init` doesn't run in a project that already has a `yar.toml`, but you can still add
the skill there with `npx skills add yarlson/yar`. An agent that doesn't have the `yar`
program can read [`llms.txt`](llms.txt) instead.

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

`yar lsp` is a language server that works with any editor that supports the protocol. It
shows errors while you type and provides hover text, definitions, references, symbols,
and completion. It can't format or rename yet, and go to definition doesn't open the
source of the standard library.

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
IDEA 2024.3 or later. It isn't in the Marketplace yet, so you have to build it, and for
that you need JDK 25:

```bash
git clone https://github.com/yarlson/yar-jetbrains.git
cd yar-jetbrains
./gradlew buildPlugin
```

Then open **Settings > Plugins**, choose **Install Plugin from Disk**, and select the
zip file in `build/distributions`. The plugin gets its errors from `yar check`, so
either have `yar` on your `PATH` or point `YAR_PATH` to it.

## Projects and dependencies

A project is a directory with a `yar.toml`, though a program without dependencies can do
without one. There's no central package registry: a dependency is either a Git repository
or a local directory.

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

The name on the left is what you import, so here it's `import "router"`, or
`import "router/middleware"` for a directory inside that repository. You can use any
name except `std`.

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
ones your dependencies bring in. Commit it, so that everyone builds the same code, and
run `yar fetch` after a fresh clone.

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

Yar starts at the program you give it and goes up through the parent directories until it
finds a `yar.toml`. The dependency commands do the same but start from the current
directory, and `yar init` always creates the file right where you are.

To pick a project yourself, put this option before the command:

```bash
yar --manifest-path ../app/yar.toml test
```

Other paths on the command line are still relative to the current directory, and that's
also where your program runs.

## Build for another platform

To build for a platform other than your own, set `YAR_OS` and `YAR_ARCH` together:

```bash
YAR_OS=linux YAR_ARCH=arm64 yar build -o app
```

| `YAR_OS` | `YAR_ARCH` |
| --- | --- |
| `darwin` | `amd64`, `arm64` |
| `linux` | `amd64`, `arm64` |
| `windows` | `amd64` |
| `wasi` | `wasm` |

This takes two things that a normal build doesn't:

1. A `clang` that can link for that platform, with the libraries of its system.
2. The Yar runtime for that platform. It is in the release archive for the
   platform, under `runtimes`. Set `YAR_RUNTIME_BUNDLE` to the directory that
   contains `yar-runtime.toml`.

You can only build for another platform. `yar run` and `yar test` always need the one
you're on.

### WebAssembly

Yar targets WASI preview 1 and links with `wasm-ld`, which is part of LLD. The releases
don't include the WebAssembly runtime yet, so you have to build it from a source
checkout first:

```bash
rustup target add wasm32-wasip1
./scripts/build-release-runtime.sh wasm32-wasip1
export YAR_RUNTIME_BUNDLE=$PWD/dist/runtime/wasm32-wasip1

YAR_OS=wasi YAR_ARCH=wasm yar build main.yar -o main.wasm
node scripts/run-wasi.mjs main.wasm .
```

WebAssembly programs have no threads, sockets, child processes, or file locks, so calls
that need them return errors, and `std/sql` can open only `:memory:`. Tasks do work, but
they take turns, as [WebAssembly](YAR.md#webassembly) in the language reference
explains.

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

By default, the cache is in `~/Library/Caches/yar` on macOS and `~/.cache/yar`
elsewhere, and it's safe to delete at any time.

The build limit also applies to the build that `yar run` does, but your program can then
run for as long as it needs.
