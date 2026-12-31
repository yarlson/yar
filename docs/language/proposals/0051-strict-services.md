# Proposal: Strict Services

Status: accepted

Implementation: implemented

## 1. Summary

Code reaches the world outside the program only through services. `pub` functions, `main`,
and tests list the services that they use, and the compiler checks that the list is
complete.

## 2. Motivation

`needs` was optional. `fs.read_file` and `time.sleep` were free functions, so a function
without `needs` could still read files, and its signature promised nothing.

## 3. User-Facing Examples

```yar
fn load(path str) !str {
    return fs.Read.read_file(path)
}

pub fn title(path str) !str needs { fs.Read } {
    return first_line(load(path)?)
}

fn main() !i32 needs { fs.Read } {
    print(title("notes.txt")? + "\n")
    return 0
}

test "reads the title" {
    files := fs.memory()
    provide { fs.Read = files, fs.Write = files } {
        fs.Write.write_file("notes.txt", "Plan")?
        assert title("notes.txt")? == "Plan"
    }
}
```

## 4. Semantics

- The services are `fs.Read`, `fs.Write`, `time.Clock`, `net.Connect`, `net.Listen`,
  `process.Run`, `env.Read`, `stdio.Out`, and `crypto.Random`.
- A function uses a service when its body names it outside a matching `provide`, or
  calls or names a function that uses it.
- A `pub` function, `main`, and a test must list each used service. A private function
  can leave the list out. A list that is there must be complete, and it can name a
  service that the function does not use.
- `main` and tests get the real library services that they list. Other interfaces need
  `provide`.
- `main` and tests cannot be called, because a caller would reach the real services
  without a sign in its own signature.
- `print` uses `stdio.Out`. `main` and tests can always use it.
- Methods cannot use a service by name, call a function that needs one, or print.
- The functions that make the real services are only for the compiler and the library.
- A closure that outlives its scope, and a task, get a copy of each service.

## 5. Implementation

Lowering collects the services and the calls of each function, passes the services from
callees to callers until nothing changes, and then lowers the functions once more. So
recursion and generic functions need no special case. Each service becomes a trailing interface parameter.
`main` and tests bind the real services at the start of their body, so their callers pass
nothing. A test of the library checks that no `pub` function there uses a host function
without a service.

## 6. Alternatives

- Keep the free functions and warn. A signature would still promise nothing.
- Write `needs` on every function. Each helper would repeat the list of its callees.
- One service for all files. A function that only reads could not say so.
- Put services in function types. Every function that takes a function would need a
  parameter for the services of its argument.

## 7. Limits

- An interface or function value, an open file, a connection, and a database can reach the
  outside without a sign in the signature of the function that receives them.
- `needs` does not cover running forever, memory use, or a stop of the program.
- TLS reads the root certificates, the time, and random bytes as a part of `net.Connect`
  and `net.Listen`.
