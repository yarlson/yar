package main

import "std/testing"

error Broken

struct Node {
    value i32
}

fn page_count(rows i32) i32 {
    return rows / 25
}

fn sorted(items []i32) bool {
    for i := 1; i < len(items); i += 1 {
        if items[i - 1] > items[i] {
            return false
        }
    }
    return true
}

fn broken() !i32 {
    return error.Broken
}

fn main() i32 {
    return 0
}

test "shows \"both\" \${sides}" {
    left := "a"
    right := "b"
    assert left + "!" == right
}

test "keeps spaces" {
    text := "a  b"
    assert text ==
        "a  c"
}

test "unexpected error" {
    assert broken()? == 1
}

test "pointer" {
    node := &Node{value: 1}
    assert node == nil
}

test "pages" (gen *testing.Gen) {
    rows := gen.range_i32("rows", 0, 1000)
    assert page_count(rows) * 25 >= rows
}

test "unsorted" (items []i32) {
    assert sorted(items)
}

test "large" (value i64) {
    assert value < 5000000000
}

test "quote" (text str, unrelated i32) {
    for i := 0; i < len(text); i += 1 {
        assert text[i:i + 1] != "\""
    }
}
