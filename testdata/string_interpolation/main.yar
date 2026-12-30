package main

error Lost

struct Box {
    items map[str]i32
}

fn (b *Box) put(name str, value i32) void {
    items := (*b).items
    items[name] = value
}

fn main() !i32 {
    count := 3
    box := &Box{items: map[str]i32{}}
    box.put("k", 7)
    if "n=${count} next=${count + 1}" != "n=3 next=4" {
        return 1
    }
    if "${"<${count}>"}${true}" != "<3>true" {
        return 2
    }
    if "${(*box).items["k"]?}" != "7" {
        return 3
    }
    if "\${count} $5 $" != "$" + "{count} $5 $" {
        return 4
    }
    if "${error.Lost}!" != "error.Lost!" {
        return 5
    }
    if len("${count}${count}") != 2 {
        return 6
    }
    to_str := "local"
    if "${to_str} ${count}" != "local 3" {
        return 7
    }
    first := "n${
        count
    }"[0]
    if first != 'n' {
        return 8
    }
    return 0
}
