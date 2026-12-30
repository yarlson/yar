package main

import "std/testing"

error Odd

fn half(value i32) !i32 {
    if value % 2 != 0 {
        return error.Odd
    }
    return value / 2
}

fn reverse(items []i32) []i32 {
    out := []i32{}
    for i := len(items) - 1; i >= 0; i -= 1 {
        out = append(out, items[i])
    }
    return out
}

// These are ordinary names outside a test block.
fn assert(test bool) bool {
    return test
}

fn main() i32 {
    race := assert(true)
    needs := race
    provide := needs
    if provide {
        return 0
    }
    return 1
}

test "propagates errors with ?" {
    assert half(8)? == 4
}

test "a bare return passes" {
    half(3) or |err| {
        assert err == error.Odd
        return
    }
    assert false
}

test "reverse twice is the identity" (items []i32) {
    twice := reverse(reverse(items))
    assert len(twice) == len(items)
    for i := 0; i < len(items); i += 1 {
        assert twice[i] == items[i]
    }
}

test "every input type" (a bool, b i32, c i64, d str, e []i32, f []i64, g []str) {
    assert (a || !a) && b == b && c == c && d == d
    assert len(e) >= 0 && len(f) >= 0 && len(g) >= 0
}

test "ranges stay in bounds" (gen *testing.Gen) {
    small := gen.range_i32("small", -3, 9)
    wide := gen.range_i64("wide", -9223372036854775807, 9223372036854775807)
    assert small >= -3 && small <= 9
    assert wide >= -9223372036854775807
}
