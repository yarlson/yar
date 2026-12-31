package main

import "std/env"
import "std/fs"
import "std/process"
import "std/stdio"

fn output(command process.Command) !str {
    limits := process.limits(10000, 65536, 65536)?
    return process.Run.run(command, limits, process.cancellation())?.stdout
}

fn main() !i32 needs { env.Read, fs.Read, fs.Write, process.Run } {
    args := env.Read.args()
    if len(args) > 1 && args[1] == "ask" {
        return ask()
    }
    dir := fs.Read.real_path(fs.Write.temp_dir("yar-command-")?)?
    print("directory: ${output(process.Command{argv: []str{"pwd", "-P"}, dir: dir})? == dir + "\n"}\n")
    show := []str{"sh", "-c", "echo \"$SET, ${"$"}{HOME-removed}\""}
    print(output(process.Command{argv: show, env: []str{"SET=a=b", "HOME"}})?)

    process.Run.exec(process.Command{argv: []str{"yar-no-such-program"}, dir: dir}) or |err| {
        print("exec: ${err}\n")
    }
    print("still in the old directory: ${fs.Read.real_path(".")? != dir}\n")
    fs.Write.remove_all(dir)?

    stdio.Out.write("terminal: ${env.Read.is_terminal(1)}, ")?
    // The text above and this text must come before the output of the new program.
    print("exec")
    process.Run.exec(process.Command{argv: []str{"sh", "-c", "echo \" $WORD\"; exit 7"}, env: []str{"WORD=ran"}})?
    return 1
}

// ask runs a program that reads its answer from the terminal.
fn ask() !i32 {
    question := []str{"sh", "-c", "printf 'name? ' >/dev/tty; read -r name </dev/tty; echo \"$name\""}
    answer := output(process.Command{argv: question, terminal: true})?
    print("terminal: ${env.Read.is_terminal(0)}, answer: ${answer}")
    return 0
}
