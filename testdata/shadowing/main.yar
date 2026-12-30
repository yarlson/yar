package main

enum Item {
    Number { value i32 }
    None
}

fn fail() !i32 {
    return error.MissingKey
}

fn main() i32 {
    x := 1
    {
        x := "block"
        if x != "block" {
            return 1
        }
    }
    if x != 1 {
        return 2
    }
    if x == 1 {
        x := 3
        x += 1
    } else {
        x := 4
        x += 1
    }
    if x != 1 {
        return 3
    }
    for x := 10; x < 12; x += 1 {
        x := true
        if !x {
            return 4
        }
    }
    if x != 1 {
        return 5
    }
    match Item.Number(5) {
    case Item.Number(x) {
        if x.value != 5 {
            return 6
        }
    }
    else {
        x := 6
        return x
    }
    }
    if x != 1 {
        return 7
    }
    taskgroup []void {
        x := 7
        x += 1
    }
    if x != 1 {
        return 8
    }
    fail() or |x| {
        if x != error.MissingKey {
            return 9
        }
        return x_after(1)
    }
    return 10
}

fn x_after(x i32) i32 {
    x_is := fn() bool {
        return x == 1
    }
    {
        x := 2
        x += 1
    }
    if x_is() && x == 1 {
        return 0
    }
    return 11
}
