package main

import "std/fs"
import "std/sql"
import "std/time"

error Timeout
error WrongResult

// Native tasks run at the same time. Without threads, a task starts when other
// code waits. These programs give the same results both ways.
fn produce(out chan[i32], count i32) !i32 {
    for i := 1; i <= count; i += 1 {
        chan_send(out, i)?
    }
    chan_close(out)
    return 0
}

fn consume(input chan[i32]) !i32 {
    total := 0
    for i := 0; i < 8; i += 1 {
        total += chan_recv(input)?
    }
    return total
}

fn after(delay i64, name str) !str {
    time.Clock.sleep(time.milliseconds(delay)?) or |err| {
        print("${name} ${err}\n")
        return err
    }
    return name
}

fn limit(delay i64) !str {
    time.Clock.sleep(time.milliseconds(delay)?)?
    return error.Timeout
}

fn receive(input chan[str]) !str {
    return chan_recv(input)?
}

fn nested(delay i64) !str {
    names := taskgroup []!str {
        spawn after(delay, "inner")
    }
    return names[0]
}

fn total(results []!i32) !i32 {
    sum := 0
    for i := 0; i < len(results); i += 1 {
        value := results[i]?
        sum += value
    }
    return sum
}

fn main() !i32 needs { fs.Read, fs.Write, time.Clock } {
    // The consumer waits first, so the producer must start during the wait.
    numbers := chan_new[i32](8)
    results := taskgroup []!i32 {
        spawn consume(numbers)
        spawn produce(numbers, 8)
    }
    print("sum ${total(results)?}\n")

    winner := race !str {
        spawn after(5000, "slow")
        spawn after(10, "fast")
    }?
    print("winner ${winner}\n")

    never := chan_new[str](1)
    race !str {
        spawn receive(never)
        spawn nested(5000)
        spawn limit(10)
    } or |err| {
        print("late ${err}\n")
        return finish()
    }
    return error.WrongResult
}

fn finish() !i32 {
    directory := fs.Write.temp_dir("yar-tasks-")?
    path := directory + "/note.txt"
    fs.Write.write_file(path, "kept")?
    print("file ${fs.Read.read_file(path)?}\n")
    fs.Write.remove_all(directory)?

    db := sql.open(":memory:")?
    db.script("create table item (id integer primary key, name text)")?
    db.execute("insert into item (name) values (?), (?)", []sql.Value{sql.text("a"), sql.text("b")})?
    row := db.query_one("select count(*) as n, max(name) as last from item", []sql.Value{})?
    print("rows ${row.as_i64("n")?} ${row.as_str("last")?}\n")
    db.close()?
    return 0
}
