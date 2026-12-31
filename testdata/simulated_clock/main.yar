package main

import "std/time"

error TooSlow

fn seconds(value i64) !void needs { time.Clock } {
    time.Clock.sleep(time.seconds(value)?)?
}

// Gives up after an hour.
fn fetch(work i64) !str needs { time.Clock } {
    return race !str {
        spawn answer(work)
        spawn give_up(3600)
    }
}

fn answer(work i64) !str needs { time.Clock } {
    seconds(work)?
    return "done"
}

fn give_up(limit i64) !str needs { time.Clock } {
    seconds(limit)?
    return error.TooSlow
}

fn elapsed(start time.Timestamp) !i64 needs { time.Clock } {
    span := time.timestamp_difference(time.Clock.now()?, start)?
    return time.duration_nanoseconds(span) / 1000000000
}

fn epoch() time.Timestamp {
    return time.timestamp_from_unix_nanoseconds(0)
}

fn producer(out chan[str], name str, period i64, count i32) !void needs { time.Clock } {
    for i := 0; i < count; i += 1 {
        seconds(period)?
        chan_send(out, "${name}${i} ")?
    }
}

fn collect(values chan[str], count i32) !str {
    text := ""
    for i := 0; i < count; i += 1 {
        text += chan_recv(values)?
    }
    return text
}

fn collector(values chan[str], count i32, result chan[str]) !void {
    chan_send(result, collect(values, count)?)?
}

fn main() i32 {
    return 0
}

test "a timeout takes no real time" {
    provide { time.Clock = time.simulated_clock(epoch()) } {
        assert fetch(3599)? == "done"
        assert elapsed(epoch())? == 3599
        fetch(86400) or |err| {
            assert err == error.TooSlow
            assert elapsed(epoch())? == 7199
            return
        }
        assert false
    }
}

test "tasks sleep at the same time" {
    provide { time.Clock = time.simulated_clock(epoch()) } {
        results := taskgroup []!void {
            spawn seconds(10)
            spawn seconds(30)
            spawn seconds(20)
        }
        results[0]?
        assert elapsed(epoch())? == 30
    }
}

test "equal wake times follow the order of the spawns" {
    provide { time.Clock = time.simulated_clock(epoch()) } {
        for round := 0; round < 50; round += 1 {
            values := chan_new[str](1)
            result := chan_new[str](1)
            taskgroup []!void {
                spawn producer(values, "a", 2, 3)
                spawn producer(values, "b", 3, 2)
                spawn producer(values, "c", 2, 3)
                spawn collector(values, 8, result)
            }
            assert chan_recv(result)? == "a0 c0 b0 a1 c1 a2 b1 c2 "
        }
    }
}

test "a full channel holds the sender, not the clock" {
    provide { time.Clock = time.simulated_clock(epoch()) } {
        values := chan_new[str](1)
        taskgroup []!void {
            spawn producer(values, "x", 1, 5)
            spawn slow_reader(values)
        }
        assert elapsed(epoch())? == 50
    }
}

fn slow_reader(values chan[str]) !void needs { time.Clock } {
    for i := 0; i < 5; i += 1 {
        seconds(10)?
        chan_recv(values)?
    }
}

test "real work holds the clock" {
    provide { time.Clock = time.simulated_clock(epoch()) } {
        result := race !str {
            spawn real_work()
            spawn give_up(1)
        }
        assert result? == "worked"
        assert elapsed(epoch())? == 0
    }
}

fn real_work() !str {
    time.Clock.sleep(time.milliseconds(30)?)?
    return "worked"
}

test "nested groups and races" {
    provide { time.Clock = time.simulated_clock(epoch()) } {
        results := taskgroup []!void {
            spawn nested(5)
            spawn nested(7)
        }
        results[0]?
        results[1]?
        assert elapsed(epoch())? == 14
    }
}

fn nested(unit i64) !void needs { time.Clock } {
    results := taskgroup []!void {
        spawn seconds(unit)
        spawn seconds(unit * 2)
    }
    results[1]?
    assert_text := race !str {
        spawn answer(0)
        spawn answer(100)
    }
    if assert_text? != "done" {
        return error.TooSlow
    }
}

test "each clock starts at its own time" {
    provide { time.Clock = time.simulated_clock(time.timestamp_from_unix_nanoseconds(5)) } {
        assert time.timestamp_unix_nanoseconds(time.Clock.now()?) == 5
        time.Clock.sleep(time.nanoseconds(3))?
        assert time.timestamp_unix_nanoseconds(time.Clock.now()?) == 8
    }
}

test "a span below zero is an error" {
    provide { time.Clock = time.simulated_clock(epoch()) } {
        time.Clock.sleep(time.nanoseconds(-1)) or |err| {
            assert err == time.InvalidArgument
            return
        }
        assert false
    }
}
