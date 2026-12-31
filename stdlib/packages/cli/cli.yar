package cli

import "std/env"
import "std/stdio"
import "std/strings"

// Help means that the user asked for help. Usage means that the arguments are
// wrong. Args.report prints the text for both.
pub error Help
pub error Usage

struct Field {
    // One of "argument", "rest", "option", and "flag".
    shape str
    name str
    kind str
    help str
}

struct Found {
    name str
    value str
}

// Args holds the arguments of a program and what the program accepts.
pub struct Args {
    program str
    input []str
    about str
    fields []Field
    found []Found
    message str
}

// args reads the arguments of this program.
pub fn args() *Args needs { env.Read } {
    return from(env.Read.args())
}

// from takes the program name and then its arguments.
pub fn from(move argv []str) *Args {
    program := "program"
    if len(argv) > 0 {
        parts := strings.split(strings.replace(argv[0], "\\", "/", -1), "/")
        program = clone(parts[len(parts) - 1])
        argv = clone(argv[1:len(argv)])
    }
    return &Args{program: program, input: argv, about: "", fields: []Field{}, found: []Found{}, message: ""}
}

// describe starts a new description of what the program accepts.
pub fn (args *Args) describe(move about str) void {
    args.about = about
    args.fields = []Field{}
}

pub fn (args *Args) argument(move name str, move kind str, move help str) void {
    args.fields = append(args.fields, Field{shape: "argument", name: name, kind: kind, help: help})
}

pub fn (args *Args) rest(move name str, move kind str, move help str) void {
    args.fields = append(args.fields, Field{shape: "rest", name: name, kind: kind, help: help})
}

pub fn (args *Args) option(move name str, move kind str, move help str) void {
    args.fields = append(args.fields, Field{shape: "option", name: name, kind: kind, help: help})
}

pub fn (args *Args) flag(move name str, move help str) void {
    args.fields = append(args.fields, Field{shape: "flag", name: name, kind: "", help: help})
}

fn (args *Args) wrong(move message str) error {
    args.message = message
    return error.Usage
}

fn (args *Args) add(field Field, value str) !void {
    if field.kind == "i32" || field.kind == "i64" {
        number := strings.parse_i64(value) or |err| {
            return args.wrong("${label(field)} needs a whole number, not \"${value}\"")
        }
        if field.kind == "i32" && (number < -2147483648 || number > 2147483647) {
            return args.wrong("${label(field)} is out of range: ${value}")
        }
    }
    args.found = append(args.found, Found{name: clone(field.name), value: clone(value)})
}

pub fn (args *Args) parse() !void {
    args.found = []Found{}
    args.message = ""
    only_arguments := false
    position := 0
    for i := 0; i < len(args.input); i += 1 {
        word := clone(args.input[i])
        if !only_arguments && word == "--" {
            only_arguments = true
            continue
        }
        if !only_arguments && is_option(word) {
            if word == "--help" || word == "-h" {
                return error.Help
            }
            equals := strings.index(word, "=")
            name := clone(word)
            if equals >= 0 {
                name = clone(word[0:equals])
            }
            at := args.option_index(name)
            if at < 0 {
                return args.wrong("unknown option ${name}")
            }
            field := clone(args.fields[at])
            if args.has(field.name) {
                return args.wrong("${name} is given twice")
            }
            if field.shape == "flag" {
                if equals >= 0 {
                    return args.wrong("${name} takes no value")
                }
                args.add(field, "")?
                continue
            }
            if equals >= 0 {
                args.add(field, word[equals + 1:len(word)])?
                continue
            }
            if i + 1 >= len(args.input) || is_option(args.input[i + 1]) {
                return args.wrong("${name} needs a value")
            }
            i += 1
            args.add(field, clone(args.input[i]))?
            continue
        }
        at := args.argument_index(position)
        if at < 0 {
            return args.wrong("unexpected argument \"${word}\"")
        }
        field := clone(args.fields[at])
        args.add(field, word)?
        if field.shape == "argument" {
            position += 1
        }
    }
    missing := args.argument_index(position)
    if missing >= 0 && args.fields[missing].shape == "argument" {
        return args.wrong("missing ${label(args.fields[missing])}")
    }
}

// A word such as -5 is a value.
fn is_option(word str) bool {
    return len(word) > 1 && word[0] == '-' && (word[1] < '0' || word[1] > '9')
}

fn (args *Args) option_index(word str) i32 {
    for i := 0; i < len(args.fields); i += 1 {
        shape := args.fields[i].shape
        if (shape == "option" || shape == "flag") && label(args.fields[i]) == word {
            return i
        }
    }
    return -1
}

fn (args *Args) argument_index(position i32) i32 {
    at := 0
    for i := 0; i < len(args.fields); i += 1 {
        shape := args.fields[i].shape
        if shape == "argument" || shape == "rest" {
            if at == position {
                return i
            }
            at += 1
        }
    }
    return -1
}

// count tells how many values the user gave for a name.
pub fn (args *Args) count(name str) i32 {
    total := 0
    for i := 0; i < len(args.found); i += 1 {
        if args.found[i].name == name {
            total += 1
        }
    }
    return total
}

pub fn (args *Args) has(name str) bool {
    return args.count(name) > 0
}

pub fn (args *Args) as_str(name str, index i32) !str {
    at := 0
    for i := 0; i < len(args.found); i += 1 {
        if args.found[i].name == name {
            if at == index {
                return clone(args.found[i].value)
            }
            at += 1
        }
    }
    return args.wrong("missing ${name}")
}

pub fn (args *Args) as_i64(name str, index i32) !i64 {
    return strings.parse_i64(args.as_str(name, index)?)
}

pub fn (args *Args) as_i32(name str, index i32) !i32 {
    return i64_to_i32(args.as_i64(name, index)?)
}

fn label(field Field) str {
    name := strings.replace(field.name, "_", "-", -1)
    if field.shape == "option" || field.shape == "flag" {
        return "--" + name
    }
    return "<${name}>"
}

fn synopsis(field Field) str {
    if field.shape == "rest" {
        return "[${strings.replace(field.name, "_", "-", -1)}...]"
    }
    if field.shape == "option" {
        if field.kind == "str" {
            return label(field) + " TEXT"
        }
        return label(field) + " NUMBER"
    }
    return label(field)
}

pub fn (args *Args) usage() str {
    text := "usage: ${args.program} [options]"
    for i := 0; i < len(args.fields); i += 1 {
        shape := args.fields[i].shape
        if shape == "argument" || shape == "rest" {
            text += " " + synopsis(args.fields[i])
        }
    }
    return text + "\n"
}

pub fn (args *Args) help() str {
    text := ""
    if args.about != "" {
        text = args.about + "\n\n"
    }
    text += args.usage()
    fields := clone(args.fields)
    fields = append(fields, Field{shape: "flag", name: "help", kind: "", help: "Show this help."})
    width := 0
    for i := 0; i < len(fields); i += 1 {
        size := len(synopsis(fields[i]))
        if size > width {
            width = size
        }
    }
    arguments := ""
    options := ""
    for i := 0; i < len(fields); i += 1 {
        name := synopsis(fields[i])
        line := "  " + name
        if fields[i].help != "" {
            gap := strings.repeat(" ", width - len(name) + 2)
            indent := "\n" + strings.repeat(" ", width + 4)
            line += gap + strings.replace(fields[i].help, "\n", indent, -1)
        }
        if fields[i].shape == "argument" || fields[i].shape == "rest" {
            arguments += line + "\n"
        } else {
            options += line + "\n"
        }
    }
    if arguments != "" {
        text += "\narguments:\n" + arguments
    }
    return text + "\noptions:\n" + options
}

// report prints the help, or what is wrong with the arguments. The result is
// the exit code for the program: 0 after a request for help, and otherwise 2.
pub fn report(args *Args) i32 needs { stdio.Out } {
    if args.message == "" {
        print(args.help())
        return 0
    }
    stdio.Out.eprint("${args.program}: ${args.message}\n${args.usage()}")
    return 2
}
