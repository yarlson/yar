package stdio

pub error IO

// Out is the output of the program. `main` and tests always have the real one, and
// `print(msg)` in any function is `stdio.Out.print(msg)`.
pub interface Out {
    print(msg str) void
    // eprint writes to standard error.
    eprint(msg str) void
    // write is print with a result. It writes at once, also without a line end.
    write(msg str) !void
}

struct SystemOut {}

pub fn system_out() Out {
    return SystemOut{}
}

fn (o SystemOut) print(msg str) void {
    print(msg)
}

fn (o SystemOut) eprint(msg str) void {
    eprint(msg)
}

fn (o SystemOut) write(msg str) !void {
    return write(msg)
}

struct Captured {
    out str
    err str
}

// Capture is an Out for tests that keeps the text.
pub struct Capture {
    captured chan[Captured]
}

pub fn capture() Capture {
    captured := chan_new[Captured](1)
    chan_send(captured, Captured{}) or |err| {
        panic("a new channel is full")
    }
    return Capture{captured: captured}
}

fn (c Capture) add(out str, err str) !void {
    captured := chan_recv(c.captured)?
    captured.out += out
    captured.err += err
    chan_send(c.captured, captured)?
}

pub fn (c Capture) print(msg str) void {
    c.add(msg, "") or |err| {
        return
    }
}

pub fn (c Capture) eprint(msg str) void {
    c.add("", msg) or |err| {
        return
    }
}

pub fn (c Capture) write(msg str) !void {
    c.add(msg, "") or |err| {
        return error.IO
    }
}

// out returns what print and write wrote.
pub fn (c Capture) out() !str {
    captured := chan_recv(c.captured)?
    text := captured.out
    chan_send(c.captured, captured)?
    return text
}

// err returns what eprint wrote.
pub fn (c Capture) err() !str {
    captured := chan_recv(c.captured)?
    text := captured.err
    chan_send(c.captured, captured)?
    return text
}

fn eprint(msg str) void {
    panic("stdio.eprint intrinsic")
}

fn write(msg str) !void {
    panic("stdio.write intrinsic")
}

pub fn is_terminal(stream i32) bool {
    panic("stdio.is_terminal intrinsic")
}
