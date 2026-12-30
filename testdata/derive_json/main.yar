package main

import "input"
import "std/json"
import "users"

@derive(json)
struct Todo {
    id i64
    title str
    done bool
    tags []str
    grid [][]i32
    owner users.User
    parent *Todo
    counts map[str]i64
}

@derive(json)
struct Empty {}

@derive(json)
struct Line {
    item input.Item
}

fn sample() str {
    return "{\"id\":7,\"title\":\"ship \\\"it\\\"\",\"done\":true,\"tags\":[\"a\",\"b\"],\"grid\":[[1,2],[]],\"owner\":{\"name\":\"Ada\",\"age\":36},\"parent\":null,\"counts\":{\"x\":9000000000}}"
}

fn main() !i32 {
    line := line_from_json(json.parse("{\"item\":{\"count\":4}}")?)?
    if line.item.count != 4 {
        return 20
    }
    todo := todo_from_json(json.parse(sample())?)?
    if json.encode(todo.to_json())? != sample() {
        return 1
    }
    child := Todo{
        id: 8,
        title: "child",
        done: false,
        tags: []str{},
        grid: [][]i32{},
        owner: todo.owner,
        parent: &todo,
        counts: map[str]i64{},
    }
    back := todo_from_json(child.to_json())?
    if (*back.parent).title != "ship \"it\"" || back.owner.age != 36 {
        return 2
    }
    if json.encode(Empty{}.to_json())? != "{}" {
        return 3
    }
    empty_from_json(json.Value.Null) or |err| {
        if err == json.TypeMismatch {
            return 0
        }
        return 4
    }
    return 5
}

test "round trip" (id i64, title str, tags []str, age i32) {
    todo := Todo{
        id: id,
        title: title,
        done: true,
        tags: tags,
        grid: [][]i32{},
        owner: users.User{name: title, age: age},
        parent: nil,
        counts: map[str]i64{title: id},
    }
    text := json.encode(todo.to_json())?
    back := todo_from_json(json.parse(text)?)?
    assert json.encode(back.to_json())? == text
    assert back.owner.age == age
}

test "a missing field is an error" {
    value := json.parse("{\"id\":1}")?
    todo_from_json(value) or |err| {
        assert err == json.NotFound
        return
    }
    assert false
}

test "a wrong type is an error" {
    value := json.parse("{\"id\":\"one\"}")?
    todo_from_json(value) or |err| {
        assert err == json.TypeMismatch
        return
    }
    assert false
}
