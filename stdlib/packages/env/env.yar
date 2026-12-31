package env

import "std/process"
import "std/stdio"

pub error IO
pub error InvalidArgument
pub error NotFound
pub error PermissionDenied

// Read tells how this program was started. `main` and tests that list it get the
// real one.
pub interface Read {
    // lookup returns the value of an environment variable, or NotFound.
    lookup(name str) !str
    // args returns the name of the program and then its arguments.
    args() []str
    // is_terminal tells if a person uses standard input, 0, standard output, 1, or
    // standard error, 2.
    is_terminal(stream i32) bool
}

struct SystemRead {}

pub fn system_read() Read {
    return SystemRead{}
}

fn (r SystemRead) lookup(name str) !str {
    return lookup(name)
}

fn (r SystemRead) args() []str {
    return process.args()
}

fn (r SystemRead) is_terminal(stream i32) bool {
    return stdio.is_terminal(stream)
}

fn lookup(name str) !str {
    panic("env.lookup intrinsic")
}
