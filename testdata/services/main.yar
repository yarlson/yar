package main

import "settings"
import "std/fs"
import "std/time"

interface Mailer {
    send(to str, body str) !void
}

struct Outbox {
    sent []str
}

fn (o *Outbox) send(to str, body str) !void {
    (*o).sent = append((*o).sent, "${to}: ${body}")
    return
}

fn remind(who str) !void needs { Mailer, time.Clock } {
    time.Clock.sleep(time.hours(24)?)?
    now := time.timestamp_unix_nanoseconds(time.Clock.now()?)
    return Mailer.send(who, "it is ${now}")
}

fn call(action fn(str) !void) !void {
    return action("bob")
}

fn describe[T](value T) i64 needs { fs.Files } {
    return settings.page_size()
}

fn removed(path str) bool needs { fs.Files } {
    fs.Files.read_file(path) or |err| {
        return err == fs.NotFound
    }
    return false
}

fn length_of(files fs.Files, path str) !i32 {
    return len(files.read_file(path)?)
}

fn page_size_length() !i32 needs { fs.Files } {
    return length_of(fs.Files, "page_size.txt")
}

fn main() !i32 {
    provide { fs.Files = fs.memory() } {
        if settings.page_size() != 25 {
            return 1
        }
        fs.Files.write_file("page_size.txt", "50\n")?
        if settings.page_size() != 50 || describe[str]("generic") != 50 {
            return 2
        }
        provide { fs.Files = fs.memory() } {
            if settings.page_size() != 25 {
                return 3
            }
        }
        if settings.page_size() != 50 {
            return 4
        }
        if page_size_length()? != 3 {
            return 9
        }
        fs.Files.write_file("dir/a", "x")?
        fs.Files.write_file("directory", "y")?
        fs.Files.remove_all("dir")?
        if fs.Files.read_file("directory")? != "y" {
            return 5
        }
        if !removed("dir/a") {
            return 6
        }
    }
    provide { fs.Files = fs.disk(), time.Clock = time.system_clock() } {
        time.Clock.sleep(time.nanoseconds(1))?
        time.Clock.now()?
        settings.page_size()
    }

    outbox := &Outbox{sent: []str{}}
    provide {
        Mailer = outbox,
        time.Clock = time.simulated_clock(time.timestamp_from_unix_nanoseconds(0)),
    } {
        remind("ada")?
        call(remind)?
        call(fn(who str) !void {
            return remind("dear " + who)
        })?
    }
    sent := (*outbox).sent
    if len(sent) != 3 || sent[0] != "ada: it is 86400000000000" {
        return 7
    }
    if sent[1] != "bob: it is 172800000000000" || sent[2] != "dear bob: it is 259200000000000" {
        return 8
    }
    return 0
}
