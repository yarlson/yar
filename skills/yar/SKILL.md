---
name: yar
description: Write, change, test, and debug programs in Yar, a small compiled language that is not in your training data. Use whenever a task touches a .yar file, a yar.toml, the yar command, or Yar compiler errors, or when the user asks for a program, server, command-line tool, or test in Yar, even for a small change.
license: MIT
compatibility: Needs the yar program, and clang to build, run, and test.
---

# Write Yar

You do not know this language. It looks like Go, but code from memory of Go,
Rust, or TypeScript usually does not compile. The installed `yar` program
contains the docs for its own version, so read them from there:

1. Run `yar docs`. It prints a guide with a complete program, the mistakes that
   agents make, the rules of the compiler, a workflow, and the list of topics.
2. Run `yar docs <topic>...` for what the task needs, for example
   `yar docs errors ownership std/http`. Do this before you use a feature or a
   library package. Do not guess names.
3. Follow the workflow in the guide. Run `yar check` after each change, and
   finish only when `yar check` and `yar test` pass.

If `yar docs` is an unknown command, the installed Yar is too old for it. Read
https://raw.githubusercontent.com/yarlson/yar/main/docs/llms.txt instead, and
believe the compiler where the two disagree.
