package time

// Clock is time as a service. `main` and tests that list it get the real one,
// and simulated_clock() makes one for tests that do not wait.
pub interface Clock {
    now() !Timestamp
    // instant measures how long something takes: only its differences mean something.
    instant() Instant
    sleep(duration Duration) !void
}

struct SystemClock {}

pub fn system_clock() Clock {
    return SystemClock{}
}

fn (c SystemClock) now() !Timestamp {
    return Timestamp{unix_nanoseconds: now_unix_nanoseconds()?}
}

fn (c SystemClock) instant() Instant {
    return Instant{monotonic_nanoseconds: instant_nanoseconds()}
}

fn (c SystemClock) sleep(duration Duration) !void {
    sleep_nanoseconds(duration.nanoseconds)?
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

fn (c SimulatedClock) instant() Instant {
    return Instant{monotonic_nanoseconds: simulated_nanoseconds() - c.origin}
}

fn (c SimulatedClock) sleep(duration Duration) !void {
    simulated_sleep(duration.nanoseconds)?
}
