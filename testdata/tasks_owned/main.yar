package main

import "std/time"

error Broken

struct Worker {
    name str
    events chan[str]
    running task
}

interface Named {
    title() str
}

fn (w Worker) title() str {
    return w.name
}

fn hold(name str, events chan[str]) void {
    chan_send(events, "${name} started") or |err| {}
    chan_recv(chan_new[bool](1)) or |err| {
        chan_send(events, "${name} canceled") or |err| {}
        return
    }
}

fn start(name str, events chan[str]) Worker {
    worker := Worker{name: name, events: events, running: spawn hold(name, events)}
    show(events)
    return worker
}

fn show(events chan[str]) void {
    print(chan_recv(events) or |err| {
        return
    })
    print("\n")
}

fn early(events chan[str], fail bool) !void {
    worker := start("early", events)
    if fail {
        return error.Broken
    }
    print("${worker.name} succeeded\n")
    return
}

fn write_all(lines chan[str], events chan[str]) void {
    count := 0
    for {
        chan_recv(lines) or |err| {
            break
        }
        count += 1
    }
    chan_send(events, "wrote ${count} lines") or |err| {}
}

fn tick(events chan[str]) void needs { time.Clock } {
    time.Clock.sleep(time.nanoseconds(1000)) or |err| {
        return
    }
    chan_send(events, "ticked") or |err| {}
}

fn start_tick(events chan[str]) task {
    provide { time.Clock = time.system_clock() } {
        return spawn tick(events)
    }
}

fn main() !i32 {
    events := chan_new[str](16)

    print("-- scope\n")
    if true {
        first := start("first", events)
        second := start("second", events)
        print("${first.title()} and ${second.title()}\n")
    }
    show(events)
    show(events)

    print("-- error\n")
    early(events, true) or |err| {
        print("failed\n")
    }
    show(events)

    print("-- assignment\n")
    worker := start("old", events)
    worker = start("new", events)
    show(events)

    print("-- clone\n")
    if true {
        copy := clone(worker)
        print("${copy.title()} copied\n")
    }
    replaced := chan_new[str](1)
    worker.running = spawn fn() void {
        chan_send(replaced, "replaced") or |err| {}
    }()
    show(events)
    show(replaced)

    print("-- collection\n")
    if true {
        tasks := []task{}
        for i := 0; i < 3; i += 1 {
            tasks = append(tasks, spawn hold("same", events))
            show(events)
        }
    }
    show(events)
    show(events)
    show(events)

    print("-- interface and closure\n")
    if true {
        named := start("named", events)
        var value Named = named
        print("${value.title()}\n")
        other := start("captured", events)
        get := fn() str {
            return other.name
        }
        print("${get()}\n")
    }
    show(events)
    show(events)

    print("-- buffered values\n")
    if true {
        lines := chan_new[str](8)
        writer := spawn write_all(lines, events)
        for i := 0; i < 5; i += 1 {
            chan_send(lines, "line")?
        }
    }
    show(events)

    print("-- service\n")
    ticking := start_tick(events)
    show(events)

    print("-- other tasks\n")
    shared := start("shared", events)
    taskgroup []void {
        spawn fn() void {
            shared.title()
        }()
    }
    show(events)
    var none task
    return 0
}
