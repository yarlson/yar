package main

struct Counter {
    value i32
}

fn (c *Counter) next() i32 {
    c.value += 1
    return c.value
}

struct Box {
    entries map[str]i32
}

fn scores(calls *Counter) map[str]i32 {
    calls.next()
    return map[str]i32{"a": 5}
}

fn boxed(calls *Counter) Box {
    return Box{entries: scores(calls)}
}

fn text(calls *Counter) str {
    calls.next()
    return "abc"
}

fn work(done chan[i32]) str {
    chan_send(done, 1) or |err| {
        return "closed"
    }
    return "xyz"
}

fn main() !i32 {
    calls := &Counter{value: 0}
    if scores(calls)["a"]? != 5 || calls.value != 1 {
        return 1
    }
    if boxed(calls).entries["a"]? != 5 || calls.value != 2 {
        return 2
    }
    if text(calls)[1] != 'b' || calls.value != 3 {
        return 3
    }

    index := &Counter{value: 0}
    if "abcdef"[index.next()] != 'b' || index.value != 1 {
        return 4
    }
    tables := []map[str]i32{map[str]i32{"a": 1}, map[str]i32{"a": 2}, map[str]i32{"a": 3}}
    if tables[index.next()]["a"]? != 3 || index.value != 2 {
        return 5
    }

    done := chan_new[i32](4)
    first := taskgroup []str {
        spawn work(done)
    }[0]
    if first != "xyz" || chan_recv(done)? != 1 {
        return 6
    }
    chan_close(done)
    chan_recv(done) or |err| {
        return 0
    }
    return 7
}
