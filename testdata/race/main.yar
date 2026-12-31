package main

import "std/net"
import "std/time"

error Timeout

fn replica(name str, delay i64) !str {
    time.Clock.sleep(time.milliseconds(delay)?) or |err| {
        print("${name} ${err}\n")
        return err
    }
    return name
}

fn limit(delay i64) !str {
    time.Clock.sleep(time.milliseconds(delay)?)?
    return error.Timeout
}

fn stuck(input chan[i32]) !str {
    value := chan_recv(input) or |err| {
        print("stuck ${err}\n")
        return err
    }
    return to_str(value)
}

fn nested(delay i64) !str {
    names := taskgroup []!str {
        spawn replica("inner", delay)
    }
    return names[0]
}

fn accept_one(listener net.Listener) !str {
    listener.accept()?
    return "accepted"
}

fn limited_accept(listener net.Listener) !str {
    time.Clock.sleep(time.milliseconds(50)?)?
    result := race !str {
        spawn accept_one(listener)
        spawn limit(50)
    } or |err| {
        print("accept ${err}\n")
        listener.close()?
        return err
    }
    return result
}

fn main() !i32 needs { net.Listen, time.Clock } {
    listener := net.Listen.listen_stream("127.0.0.1", 0)?
    taskgroup []!str {
        spawn accept_one(listener)
        spawn limited_accept(listener)
    }
    start := time.Clock.instant()
    winner := race !str {
        spawn replica("primary", 5000)
        spawn replica("replica", 10)
    }?
    print("winner ${winner}\n")

    never := chan_new[i32](1)
    late := race !str {
        spawn stuck(never)
        spawn nested(6000)
        spawn limit(20)
    } or |err| {
        spent := time.duration_nanoseconds(time.instant_difference(time.Clock.instant(), start)?)
        print("late ${err} fast ${spent < 1000000000}\n")
        race := 3
        race = race * 2
        print("${race}\n")
        return 0
    }
    print(late)
    return 1
}
