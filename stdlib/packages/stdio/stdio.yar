package stdio

pub fn eprint(msg str) void {
    panic("stdio.eprint intrinsic")
}

pub error IO

// write is print with a result. It writes at once, also without a line end.
pub fn write(msg str) !void {
    panic("stdio.write intrinsic")
}

// is_terminal tells if a person uses standard input, 0, standard output, 1, or
// standard error, 2.
pub fn is_terminal(stream i32) bool {
    panic("stdio.is_terminal intrinsic")
}
