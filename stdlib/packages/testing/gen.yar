package testing

// Gen supplies the inputs of a property test. Every input comes from a list of
// integer choices, so a failure can be replayed and shrunk by editing the list
// instead of the values.
pub struct Gen {
    state i64
    replaying bool
    tape []i64
    choices []i64
    origins []i64
    names []str
    values []str
}

struct Trial {
    failure str
    gen *Gen
}

fn property_cases() i32 {
    return 200
}

fn shrink_budget() i32 {
    return 2000
}

fn max_i64() i64 {
    return 9223372036854775807
}

fn min_i64() i64 {
    return -max_i64() - 1
}

fn new_gen(state i64, replaying bool, move tape []i64) *Gen {
    return &Gen{
        state: state,
        replaying: replaying,
        tape: tape,
        choices: []i64{},
        origins: []i64{},
        names: []str{},
        values: []str{},
    }
}

// The high half of a linear congruential state, in [-2^31, 2^31).
fn (g *Gen) next_half() i64 {
    var multiplier i64 = 6364136223846793005
    var increment i64 = 1442695040888963407
    (*g).state = (*g).state * multiplier + increment
    return (*g).state / 4294967296
}

fn (g *Gen) random(low i64, high i64) i64 {
    range := high - low
    if range >= 0 && range < max_i64() {
        bits := g.next_half() * 4294967296 + g.next_half()
        if bits < 0 {
            bits = bits - min_i64()
        }
        return low + bits % (range + 1)
    }
    for true {
        bits := g.next_half() * 4294967296 + g.next_half()
        if bits >= low && bits <= high {
            return bits
        }
    }
    return low
}

fn origin_of(low i64, high i64) i64 {
    if low > 0 {
        return low
    }
    if high < 0 {
        return high
    }
    return 0
}

fn (g *Gen) choose(low i64, high i64, fresh i64) i64 {
    origin := origin_of(low, high)
    choice := fresh
    if (*g).replaying {
        choice = origin
        index := len((*g).choices)
        if index < len((*g).tape) {
            choice = (*g).tape[index]
        }
    }
    if choice < low {
        choice = low
    }
    if choice > high {
        choice = high
    }
    (*g).choices = append((*g).choices, choice)
    (*g).origins = append((*g).origins, origin)
    return choice
}

fn (g *Gen) integer(low i64, high i64) i64 {
    kind := g.random(0, 15)
    fresh := g.random(low, high)
    if kind == 0 {
        fresh = low
    } else if kind == 1 {
        fresh = high
    } else if kind == 2 {
        fresh = origin_of(low, high)
    } else if kind < 10 {
        near_low := low
        near_high := high
        if near_low < -100 && near_high >= -100 {
            near_low = -100
        }
        if near_high > 100 && near_low <= 100 {
            near_high = 100
        }
        fresh = g.random(near_low, near_high)
    }
    return g.choose(low, high, fresh)
}

fn (g *Gen) size() i64 {
    if g.random(0, 3) == 0 {
        return g.random(0, 40)
    }
    return g.random(0, 6)
}

// Each element follows its own "continue" choice, so removing a run of choices
// removes whole elements.
fn (g *Gen) more(count i64, size i64) bool {
    var fresh i64 = 0
    if count < size {
        fresh = 1
    }
    return g.choose(0, 1, fresh) == 1
}

fn alphabet() []str {
    return []str{
        "a", "b", "c", "x", "y", "z", "A", "Z", "0", "1", "9", " ", "_", "-",
        ".", ",", "/", ":", "=", "&", "%", "+", "<", "\"", "'", "\\", "\n", "\t",
        "\0", "é", "ß", "世", "🩸",
    }
}

fn (g *Gen) text() str {
    letters := alphabet()
    size := g.size()
    var count i64 = 0
    out := sb_new()
    for g.more(count, size) {
        index := g.choose(0, i32_to_i64(len(letters)) - 1, g.random(0, i32_to_i64(len(letters)) - 1))
        sb_write(out, letters[i64_to_i32(index)])
        count = count + 1
    }
    return sb_finish(out)
}

fn quote(value str) str {
    out := sb_new()
    sb_write(out, "\"")
    i := 0
    for i < len(value) {
        part := value[i:i + 1]
        if part == "\n" {
            part = "\\n"
        } else if part == "\t" {
            part = "\\t"
        } else if part == "\0" {
            part = "\\0"
        } else if part == "\"" {
            part = "\\\""
        } else if part == "\\" {
            part = "\\\\"
        }
        sb_write(out, part)
        i += 1
    }
    sb_write(out, "\"")
    return sb_finish(out)
}

fn list_text(items []str) str {
    out := sb_new()
    sb_write(out, "[")
    i := 0
    for i < len(items) {
        if i > 0 {
            sb_write(out, ", ")
        }
        sb_write(out, items[i])
        i += 1
    }
    sb_write(out, "]")
    return sb_finish(out)
}

fn (g *Gen) note(name str, value str) void {
    (*g).names = append((*g).names, name)
    (*g).values = append((*g).values, value)
}

fn min_i32() i64 {
    return -2147483648
}

fn max_i32() i64 {
    return 2147483647
}

// Returns an integer in [low, high]. A failing value shrinks toward zero, or
// toward the bound nearest to zero.
pub fn (g *Gen) range_i32(name str, low i32, high i32) i32 {
    if low > high {
        panic("testing: range_i32 requires low <= high\n")
    }
    value := i64_to_i32(g.integer(i32_to_i64(low), i32_to_i64(high)))
    g.note(name, to_str(value))
    return value
}

pub fn (g *Gen) range_i64(name str, low i64, high i64) i64 {
    if low > high {
        panic("testing: range_i64 requires low <= high\n")
    }
    value := g.integer(low, high)
    g.note(name, to_str(value))
    return value
}

pub fn (g *Gen) any_i32(name str) i32 {
    value := i64_to_i32(g.integer(min_i32(), max_i32()))
    g.note(name, to_str(value))
    return value
}

pub fn (g *Gen) any_i64(name str) i64 {
    value := g.integer(min_i64(), max_i64())
    g.note(name, to_str(value))
    return value
}

pub fn (g *Gen) any_bool(name str) bool {
    value := g.choose(0, 1, g.random(0, 1)) == 1
    g.note(name, to_str(value))
    return value
}

pub fn (g *Gen) any_str(name str) str {
    value := g.text()
    g.note(name, quote(value))
    return value
}

pub fn (g *Gen) any_i32s(name str) []i32 {
    values := []i32{}
    shown := []str{}
    size := g.size()
    for g.more(i32_to_i64(len(values)), size) {
        value := i64_to_i32(g.integer(min_i32(), max_i32()))
        values = append(values, value)
        shown = append(shown, to_str(value))
    }
    g.note(name, list_text(shown))
    return values
}

pub fn (g *Gen) any_i64s(name str) []i64 {
    values := []i64{}
    shown := []str{}
    size := g.size()
    for g.more(i32_to_i64(len(values)), size) {
        value := g.integer(min_i64(), max_i64())
        values = append(values, value)
        shown = append(shown, to_str(value))
    }
    g.note(name, list_text(shown))
    return values
}

pub fn (g *Gen) any_strs(name str) []str {
    values := []str{}
    shown := []str{}
    size := g.size()
    for g.more(i32_to_i64(len(values)), size) {
        value := g.text()
        values = append(values, value)
        shown = append(shown, quote(value))
    }
    g.note(name, list_text(shown))
    return values
}

fn attempt(property fn(*Gen) !str, move gen *Gen) Trial {
    failure := property(gen) or |err| {
        return Trial{failure: "unexpected error: " + to_str(err), gen: gen}
    }
    return Trial{failure: failure, gen: gen}
}

fn replay(property fn(*Gen) !str, move tape []i64) Trial {
    return attempt(property, new_gen(0, true, tape))
}

fn without(items []i64, start i32, count i32) []i64 {
    out := []i64{}
    i := 0
    for i < len(items) {
        if i < start || i >= start + count {
            out = append(out, items[i])
        }
        i += 1
    }
    return out
}

fn with(items []i64, index i32, value i64) []i64 {
    out := []i64{}
    i := 0
    for i < len(items) {
        if i == index {
            out = append(out, value)
        } else {
            out = append(out, items[i])
        }
        i += 1
    }
    return out
}

fn shrink(property fn(*Gen) !str, move first Trial) Trial {
    best := first
    budget := shrink_budget()
    improved := true
    for improved && budget > 0 {
        improved = false

        size := 16
        for size > 0 {
            start := len((*best.gen).choices) - size
            for start >= 0 && budget > 0 {
                trial := replay(property, without((*best.gen).choices, start, size))
                budget -= 1
                if trial.failure != "" && len((*trial.gen).choices) < len((*best.gen).choices) {
                    best = trial
                    improved = true
                }
                start -= 1
                if start > len((*best.gen).choices) - size {
                    start = len((*best.gen).choices) - size
                }
            }
            size = size / 2
        }

        index := 0
        for index < len((*best.gen).choices) && budget > 0 {
            count := len((*best.gen).choices)
            origin := (*best.gen).origins[index]
            value := (*best.gen).choices[index]
            if value < 0 && value != min_i64() {
                trial := replay(property, with((*best.gen).choices, index, -value))
                budget -= 1
                if trial.failure != "" && len((*trial.gen).choices) == count && (*trial.gen).choices[index] == -value {
                    best = trial
                    value = -value
                    improved = true
                }
            }

            // Everything from the origin up to passing is assumed to pass.
            passing := origin
            candidate := origin
            for candidate != value && budget > 0 {
                trial := replay(property, with((*best.gen).choices, index, candidate))
                budget -= 1
                if trial.failure != "" && len((*trial.gen).choices) <= count {
                    best = trial
                    value = candidate
                    improved = true
                    if len((*best.gen).choices) != count {
                        break
                    }
                    if candidate == origin {
                        break
                    }
                } else {
                    passing = candidate
                }
                candidate = passing + (value - passing) / 2
                if candidate == passing {
                    break
                }
            }
            index += 1
        }
    }
    return best
}

// Runs a property on generated inputs and returns "" when every case passes,
// or a report with the smallest failing inputs that shrinking found. The inputs
// are the same on every run.
pub fn falsify(property fn(*Gen) !str) str {
    number := 0
    for number < property_cases() {
        gen := new_gen(i32_to_i64(number) * 7046029254386353131, false, []i64{})
        gen.next_half()
        trial := attempt(property, gen)
        number += 1
        if trial.failure != "" {
            smallest := shrink(property, trial)
            report := "failed on case ${number}, shrunk to:"
            i := 0
            for i < len((*smallest.gen).names) {
                report += "\n      ${(*smallest.gen).names[i]} = ${(*smallest.gen).values[i]}"
                i += 1
            }
            return report + "\n    " + smallest.failure
        }
    }
    return ""
}
