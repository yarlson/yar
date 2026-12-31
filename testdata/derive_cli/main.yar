package main

import "std/cli"
import "std/env"
import "std/strings"

// Prints a "greeting" for ${USER} \o/
// and stops.
@derive(cli)
struct Greet {
    // Who to greet.
    name str
    // How many times.
    // The default is 1.
    count *i32
    // Use capital letters.
    loud_voice bool
    prefix *str
    // Other people to greet.
    others []str
}

@derive(cli)
struct Sum {
    first i64
    rest []i32
}

@derive(cli)
struct Nothing {}

fn failure(move words []str) str {
    input := cli.from(words)
    greet_from_args(input) or |err| {
        if err == cli.Help {
            return "help"
        }
        code := cli.report(input)
        return "${code}"
    }
    return "ok"
}

fn main() i32 needs { env.Read } {
    if !strings.has_prefix(cli.args().usage(), "usage: ") {
        return 1
    }
    args := cli.from([]str{"greet", "Ada", "Bob", "--count=2"})
    options := greet_from_args(args) or |err| {
        return cli.report(args)
    }
    times := 1
    if options.count != nil {
        times = *options.count
    }
    for i := 0; i < times; i += 1 {
        print("hello ${options.name} and ${len(options.others)} more\n")
    }
    return 0
}

test "every shape" {
    greet := greet_from_args(cli.from([]str{"/bin/greet", "Ada", "--count", "-3", "Bob", "--loud-voice", "--prefix=a=b", "--", "--count"}))?
    assert greet.name == "Ada" && greet.loud_voice
    assert *greet.count == -3
    assert *greet.prefix == "a=b"
    assert len(greet.others) == 2 && greet.others[0] == "Bob" && greet.others[1] == "--count"
}

test "optional parts are absent" {
    greet := greet_from_args(cli.from([]str{"greet", ""}))?
    assert greet.name == "" && !greet.loud_voice && greet.count == nil && greet.prefix == nil
    assert len(greet.others) == 0
}

test "numbers" (first i64, others []i32) {
    words := []str{"sum", to_str(first)}
    for i := 0; i < len(others); i += 1 {
        words = append(words, to_str(others[i]))
    }
    sum := sum_from_args(cli.from(words))?
    assert sum.first == first && len(sum.rest) == len(others)
    for i := 0; i < len(others); i += 1 {
        assert sum.rest[i] == others[i]
    }
}

test "a struct without fields accepts nothing" {
    nothing_from_args(cli.from([]str{"nothing"}))?
    nothing_from_args(cli.from([]str{"nothing", "x"})) or |err| {
        assert err == cli.Usage
        return
    }
    assert false
}

test "wrong arguments" {
    assert failure([]str{"greet", "a", "-h", "--bad"}) == "help"
    assert failure([]str{"greet"}) == "2"
    assert failure([]str{"greet", "a", "--count"}) == "2"
    assert failure([]str{"greet", "a", "--count", "--loud-voice"}) == "2"
    assert failure([]str{"greet", "a", "--count", "x"}) == "2"
    assert failure([]str{"greet", "a", "--count", "2147483648"}) == "2"
    assert failure([]str{"greet", "a", "--count=1", "--count=2"}) == "2"
    assert failure([]str{"greet", "a", "--loud-voice=yes"}) == "2"
    assert failure([]str{"greet", "a", "--loud_voice"}) == "2"
    assert failure([]str{"greet", "a", "-x"}) == "2"
}

test "help text" {
    input := cli.from([]str{"greet", "--help"})
    greet_from_args(input) or |err| {
        assert input.help() == "Prints a \"greeting\" for \${USER} \\o/\nand stops.\n\nusage: greet [options] <name> [others...]\n\narguments:\n  <name>          Who to greet.\n  [others...]     Other people to greet.\n\noptions:\n  --count NUMBER  How many times.\n                  The default is 1.\n  --loud-voice    Use capital letters.\n  --prefix TEXT\n  --help          Show this help.\n"
        return
    }
    assert false
}
