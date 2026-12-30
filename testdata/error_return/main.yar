package main

error Boom

interface Named {
    name() str
}

struct Person {}

fn (p Person) name() str {
    return "person"
}

fn fail(bad bool) !str {
    if bad {
        return error.Boom
    }
    return "ok"
}

fn size(bad bool) !i32 {
    text := fail(bad) or |err| {
        return err
    }
    return len(text)
}

fn named(bad bool) !Named {
    if bad {
        problem := error.Boom
        return problem
    }
    return Person{}
}

fn quiet(bad bool) !void {
    fail(bad) or |err| {
        return err
    }
    return
}

fn first(bad bool) !str {
    results := taskgroup []!str {
        spawn fail(bad)
    }
    return results[0]
}

fn size_error(bad bool) str {
    value := size(bad) or |err| {
        return to_str(err)
    }
    return to_str(value)
}

fn named_error(bad bool) str {
    value := named(bad) or |err| {
        return to_str(err)
    }
    return value.name()
}

fn quiet_error(bad bool) str {
    quiet(bad) or |err| {
        return to_str(err)
    }
    return "quiet"
}

fn first_error(bad bool) str {
    value := first(bad) or |err| {
        return to_str(err)
    }
    return value
}

fn main() i32 {
    if size_error(true) != "error.Boom" || size_error(false) != "2" {
        return 1
    }
    if named_error(true) != "error.Boom" || named_error(false) != "person" {
        return 2
    }
    if quiet_error(true) != "error.Boom" || quiet_error(false) != "quiet" {
        return 3
    }
    if first_error(true) != "error.Boom" || first_error(false) != "ok" {
        return 4
    }
    return 0
}
