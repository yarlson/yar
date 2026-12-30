package time

// Clock is time as a service. Functions that declare `needs { time.Clock }`
// run on system_clock() in programs and on simulated_clock() in tests.
pub interface Clock {
    now() !Timestamp
    sleep(duration Duration) !void
}

struct SystemClock {}

pub fn system_clock() Clock {
    return SystemClock{}
}

fn (c SystemClock) now() !Timestamp {
    return now()
}

fn (c SystemClock) sleep(duration Duration) !void {
    return sleep(duration)
}

struct SimulatedClock {
    start Timestamp
    origin i64
}

// Returns a clock for tests. Its time stands still while a task can run. When all
// tasks are blocked, it moves to the earliest sleep and wakes that task.
pub fn simulated_clock(start Timestamp) Clock {
    return SimulatedClock{start: start, origin: simulated_nanoseconds()}
}

fn (c SimulatedClock) now() !Timestamp {
    return timestamp_add(c.start, Duration{nanoseconds: simulated_nanoseconds() - c.origin})
}

fn (c SimulatedClock) sleep(duration Duration) !void {
    simulated_sleep(duration.nanoseconds)?
    return
}
