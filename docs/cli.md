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
[releases page](https://github.com/yarlson/yar/releases) and unpack it. Keep the
`runtimes` directory next to the `yar` program, because Yar links it into your
programs. Then add the directory to your `PATH`.

**From source.** You need a stable Rust toolchain.

```bash
git clone https://github.com/yarlson/yar.git
cd yar
cargo build --release -p yar-cli
./target/release/yar --version
```

A program built this way finds its runtime in the source directory, so do not
move or delete that directory.

**On Windows**, Yar makes programs for `x86_64-pc-windows-gnu`. It needs a `clang`
that can link for that target, with the MinGW-w64 libraries.

### LLVM

If Yar finds an LLVM library of version 18 or newer, it makes the machine code
itself, and `clang` only links. This is a little faster and gives the same
program. On macOS it is the `llvm` package of Homebrew. On Linux it usually comes
with `clang`. Without the library, and on Windows, `clang` does all the work.

## Agents

Yar expects that a coding agent writes the code. The docs for one version of Yar
are inside that version of `yar`, so an agent always reads the ones that fit the
compiler:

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

They contain no language rules, so they stay correct when you install another
version of Yar. Commit them. Yar never changes a file that exists. If a project
has its own `AGENTS.md`, add this line to it:

```text
Before you read or write a .yar file, run `yar docs`.
```

To add only the skill to a project that has a `yar.toml`, run
`npx skills add yarlson/yar`. An agent without the `yar` program can read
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

`path` is a file or a directory, and the current directory when you omit it.
`yar <command> --help` shows the details.

- `yar run` gives your program its own arguments after `--`, and exits with the
  status of your program.
- `yar build` writes `a.out` when you give no `-o`. On Windows this is `a.exe`, and
  for WebAssembly it is `a.wasm`.
- `yar test` exits with 0 when every test passes, and with 1 otherwise.

## Tests that run again

`yar test` remembers which tests passed. It skips a test when nothing that the
test can reach has changed, and shows `PASS: name (cached)`.

- A failed test always runs again.
- A test always runs when it can reach the output, files, the network, the clock,
  the environment, a process, or a task. If it replaces that part with one in
  memory, such as `fs.memory()`, it can be skipped.
- A different runtime, C compiler, LLVM, or target runs every test again.
- `yar test --fresh` runs every test.

## Editors

`yar lsp` is a language server. It shows errors while you type, and gives hover
text, definitions, references, symbols, and completion. It does not format or
rename, and it does not open the source of the standard library.

Any editor that supports language servers can start it.

### Neovim

In Neovim 0.11 or later:

```lua
vim.filetype.add({ extension = { yar = "yar" } })
vim.lsp.config.yar = { cmd = { "yar", "lsp" }, filetypes = { "yar" } }
vim.lsp.enable("yar")
```

For highlighting, folding, and indentation, add the
[Tree-sitter grammar](https://github.com/yarlson/tree-sitter-yar). Its README has
the setup for `lazy.nvim`.

### JetBrains

The [JetBrains plugin](https://github.com/yarlson/yar-jetbrains) works in IntelliJ
IDEA 2024.3 or later. It is not in the Marketplace yet. Build it with JDK 25:

```bash
git clone https://github.com/yarlson/yar-jetbrains.git
cd yar-jetbrains
./gradlew buildPlugin
```

Then open Settings > Plugins, choose Install Plugin from Disk, and select the
file in `build/distributions`. The plugin finds errors with `yar check`, so `yar`
must be on your `PATH`, or `YAR_PATH` must point to it.

## Projects and dependencies

A project is a directory with a `yar.toml`. A program without dependencies does
not need one.

A dependency is a Git repository or a local directory. There is no central
registry.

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

The name on the left is the start of the import path: `import "router"`, or
`import "router/middleware"` for a directory in it. The name `std` is taken.

| Command | What it does |
| --- | --- |
| `yar add <name> <url> --tag=<tag>` | Add a Git dependency. `--rev` and `--branch` work too. |
| `yar add <name> --path=<directory>` | Add a local dependency. |
| `yar remove <name>` | Remove a dependency. |
| `yar fetch` | Download what `yar.lock` lists. |
| `yar update [name]` | Look for new commits, and write `yar.lock`. |
| `yar lock` | Write `yar.lock` again from `yar.toml`. |

### The lock file

`yar.lock` records the exact commit and a hash of every Git dependency, including
those that your dependencies use. Commit it. After a fresh clone, run `yar fetch`.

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

Yar uses the nearest `yar.toml`, from the program upward. Commands for
dependencies start from the current directory instead. `yar init` always creates
the file in the current directory.

To choose a project yourself, put the option before the command:

```bash
yar --manifest-path ../app/yar.toml test
```

Paths on the command line stay relative to the current directory, and your program
runs there.

## Build for another platform

Set `YAR_OS` and `YAR_ARCH` together:

```bash
YAR_OS=linux YAR_ARCH=arm64 yar build -o app
```

| `YAR_OS` | `YAR_ARCH` |
| --- | --- |
| `darwin` | `amd64`, `arm64` |
| `linux` | `amd64`, `arm64` |
| `windows` | `amd64` |
| `wasi` | `wasm` |

You need two things:

1. A `clang` that can link for that platform, with the libraries of its system.
2. The Yar runtime for that platform. It is in the release archive for the
   platform, under `runtimes`. Set `YAR_RUNTIME_BUNDLE` to the directory that
   contains `yar-runtime.toml`.

`yar run` and `yar test` work only for the platform that you are on.

### WebAssembly

The target is WASI preview 1. It needs `wasm-ld`, which is part of LLD. The
releases do not contain its runtime yet, so build it from a source checkout:

```bash
rustup target add wasm32-wasip1
./scripts/build-release-runtime.sh wasm32-wasip1
export YAR_RUNTIME_BUNDLE=$PWD/dist/runtime/wasm32-wasip1

YAR_OS=wasi YAR_ARCH=wasm yar build main.yar -o main.wasm
node scripts/run-wasi.mjs main.wasm .
```

A WebAssembly program has no threads, sockets, child processes, or file locks.
Calls that need them return errors, and `std/sql` opens only `:memory:`. For tasks,
see [WebAssembly](YAR.md#webassembly) in the language reference.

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

The default cache is `~/Library/Caches/yar` on macOS and `~/.cache/yar` elsewhere.
You can delete it at any time.

`yar run` has no time limit for your program, only for the build.
