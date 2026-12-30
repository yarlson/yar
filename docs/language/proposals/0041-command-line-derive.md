# Proposal: Command-Line Derive

Status: accepted

Implementation: implemented

## 1. Summary

`@derive(cli)` generates a command-line parser and its help text from a struct.

## 2. Motivation

A program got its arguments as a list of strings. Each tool then needed its own
loop, number checks, error messages, and a help text that could become wrong.

## 3. User-Facing Examples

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

## 4. Semantics

The type of a field selects its form:

| Field type          | On the command line                               |
| ------------------- | ------------------------------------------------- |
| `str`, `i32`, `i64` | a required argument, in the order of the fields   |
| `*str`, `*i32`, `*i64` | `--name VALUE` or `--name=VALUE`; `nil` if absent |
| `bool`              | `--name`; `false` if absent                       |
| `[]str`, `[]i32`, `[]i64` | all arguments that are left; must come last |

The parser returns `cli.Help` or `cli.Usage`. `args.report()` prints the matching
text and returns the exit code, so the program decides when to stop.

## 5. Implementation

The derive generates Yar source, as `@derive(json)` does. The rules are in
`std/cli`, which also works without the derive.

## 6. Alternatives

- Print and exit inside the parser. A test could not then check wrong arguments.
- An attribute for each field. The type and the comment already give the
  information.

## 7. Limits

There are no subcommands, short option names, repeated options, or default
values in the help. A program sets a default when a pointer is `nil`.
