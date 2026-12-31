package main

import "std/json"
import "std/stdio"
import "support"

error Negative
error SyntaxSurface

// This fixture is the compact compatibility surface for syntax tooling.
pub struct Point[T] {
    pub x T
    pub y T
}

interface ValueReader {
    read() i32
}

interface ValueSink {
    put(move values []i32) i32
}

struct Held {
    values []i32
}

@derive(json)
struct Derived {
    name str
}

pub enum Outcome {
    Value { number i32 }
    Empty
    Résumé
}

pub fn (p Point[i32]) read() i32 {
    return p.x
}

fn add(left i32, right i32) i32 {
    return left + right
}

fn (h *Held) put(move values []i32) i32 {
    return len(h.values) + len(values)
}

fn (move h Held) release() []i32 {
    return h.values
}

fn ownership_surface() i32 {
    values := []i32{1, 2}
    held := Held{values: clone(values)}
    var sink ValueSink = &held
    total := sink.put(values)
    return total + len(held.release())
}

fn generic_identity[T](move value T) T {
    return value
}

fn add_named_move(move i32, clone i32) i32 {
    return move + clone
}

fn maybe(value i32) !i32 {
    if value < 0 {
        return error.Negative
    }
    return value
}

fn named_error() error {
    return error.SyntaxSurface
}

fn no_result() void {
    return
}

fn expression_surface(pointer *i32, reader ValueReader) !i32 {
    *pointer = *pointer + reader.read()
    checked := maybe(*pointer)?
    handled := maybe(checked) or |err| {
        print(to_str(err))
        return 0
    }
    return handled
}

fn control_flow_surface() i32 {
    var total i32
    var initialized i32 = 1
    total = initialized
    total += 2
    total -= 1
    total *= 3
    total /= 2
    total %= 4

    if total == 3 && initialized != 0 || false {
        total = total + 1
    } else if total <= 0 {
        total = -total
    } else {
        total = total - 1
    }

    for {
        break
    }
    for total > 10 {
        total = total - 1
    }
    for index := 0; index < 3; index += 1 {
        if index == 1 {
            continue
        }
        total += index
    }

    {
        nested := true
        if !nested {
            return 1
        }
    }
    return total
}

fn literal_surface() i32 {
    var wide i64 = 9
    var enabled bool = true
    var label str = "typed"
    text := "line\n\t\r\0\\\""
    chars := []i32{'a', '\n', '\t', '\r', '\0', '\\', '\''}
    fixed := [3]i32{1, 2, 3}
    numbers := []i32{0, 1, 2,}
    table := map[str]i32{"one": 1, "two": 2,}
    var queue chan[i32] = chan_new[i32](1)
    chan_close(queue)

    prefix := numbers[:2]
    suffix := numbers[1:]
    middle := numbers[1:2]
    grouped := (fixed[0] + prefix[0]) * suffix[0] / 1 % 5
    one := table["one"] or |err| {
        print(to_str(err))
        return 1
    }
    valid := grouped >= 0 && grouped < 10 && one == 1 && chars[0] == 97
    if valid && wide == 9 && enabled && label == "typed" {
        print(text[0:0])
        return middle[0]
    }
    return 1
}

fn declaration_surface() i32 {
    point := Point[i32]{x: 2, y: 3}
    reader := point
    record := support.Record[i32]{value: 4}
    value := generic_identity[i32](support.identity[i32](record.value))
    pointer := &value
    result := expression_surface(pointer, reader) or |err| {
        print(to_str(err))
        return 1
    }
    labeler := support.make_labeler("yar")
    print(labeler.label("syntax "))
    return result
}

fn match_surface(outcome Outcome) i32 {
    match outcome {
    case Outcome.Value(payload) {
        return payload.number
    }
    case Outcome.Empty {
        return 0
    }
    else {
        return 1
    }
    }
}

fn closure_surface() i32 {
    offset := 2
    var apply fn(i32) i32 = fn(value i32) i32 {
        return value + offset
    }
    return apply(3)
}

fn needs_surface() i32 needs { ValueReader } {
    return ValueReader.read()
}

fn provide_surface() i32 {
    provide { ValueReader = Point[i32]{x: 6, y: 7} } {
        return needs_surface()
    }
}

fn race_surface() i32 {
    return race i32 {
        spawn add(1, 1)
    }
}

fn interpolation_surface() str {
    return "${1 + 1} ${"nested ${true}"} \${escaped}"
}

test "plain" {
    assert interpolation_surface() == "2 nested true \${escaped}"
}

test "with a service" needs { stdio.Out } {
    stdio.Out.write("")?
}

test "generated with a service" (value i32) needs { stdio.Out } {
    stdio.Out.write("")?
    assert value == value
}

test "generated" (value i32, text str) {
    assert value == value && text == text
}

fn line_start_surface() i32 {
    value := 3
    pointer := &value
    next := value + 1
    *pointer = next * 2
    *pointer += next
    return value
}

fn bit_surface() i32 {
    value := 0xFf & 0x3c | 1 << 6 ^ -8 >> 1 >>> 28
    value &= 0x7f
    value |= 1
    value ^= 2
    value <<= 2
    value >>= 1
    value >>>= 1
    return value
}

struct Background {
    running task
}

fn background_surface() i32 {
    done := chan_new[i32](1)
    work := Background{running: spawn send(done, 4)}
    work.running = spawn fn() void {
        send(done, 5)
    }()
    return chan_recv(done) or |err| {
        return 0
    }
}

fn send(done chan[i32], value i32) void {
    chan_send(done, value) or |err| {}
}

fn main() i32 {
    no_result()
    cafe := 1
    tasks := taskgroup []i32 {
        spawn add(cafe, 1)
        spawn closure_surface()
    }
    if tasks[0] != 2 || tasks[1] != 5 {
        return 1
    }
    if control_flow_surface() < 0 {
        return 2
    }
    if literal_surface() != 1 {
        return 3
    }
    if declaration_surface() != 6 {
        return 4
    }
    if match_surface(Outcome.Value{number: 7}) != 7 {
        return 5
    }
    if match_surface(Outcome.Value(8)) != 8 {
        return 6
    }
    if named_error() != error.SyntaxSurface {
        return 7
    }
    if support.named_error() != support.SupportFailure {
        return 8
    }
    if nil == &cafe {
        return 9
    }
    if provide_surface() != 6 || race_surface() != 2 {
        return 10
    }
    if interpolation_surface() != "2 nested true \${escaped}" {
        return 11
    }
    derived := Derived{name: "yar"}
    if json.is_null(derived.to_json()) {
        return 12
    }
    if add_named_move(1, 2) != 3 {
        return 14
    }
    if line_start_surface() != 12 {
        return 16
    }
    if bit_surface() != 113 {
        return 15
    }
    if ownership_surface() != 6 {
        return 13
    }
    if background_surface() == 0 {
        return 17
    }
    print(" surface ok\n")
    return 0
}
