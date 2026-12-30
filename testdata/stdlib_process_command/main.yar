package main

import "std/fs"
import "std/process"
import "std/stdio"

fn output(command process.Command) !str {
    limits := process.limits(10000, 65536, 65536)?
    return process.run(command, limits, process.cancellation())?.stdout
}

fn main() !i32 {
    args := process.args()
    if len(args) > 1 && args[1] == "ask" {
        return ask()
    }
    dir := fs.real_path(fs.temp_dir("yar-command-")?)?
    print("directory: ${output(process.Command{argv: []str{"pwd", "-P"}, dir: dir})? == dir + "\n"}\n")
    show := []str{"sh", "-c", "echo \"$SET, ${"$"}{HOME-removed}\""}
    print(output(process.Command{argv: show, env: []str{"SET=a=b", "HOME"}})?)

    process.exec(process.Command{argv: []str{"yar-no-such-program"}, dir: dir}) or |err| {
        print("exec: ${err}\n")
    }
    print("still in the old directory: ${fs.real_path(".")? != dir}\n")
    fs.remove_all(dir)?

    stdio.write("terminal: ${stdio.is_terminal(1)}, ")?
    // The text above and this text must come before the output of the new program.
    print("exec")
    process.exec(process.Command{argv: []str{"sh", "-c", "echo \" $WORD\"; exit 7"}, env: []str{"WORD=ran"}})?
    return 1
}

// ask runs a program that reads its answer from the terminal.
fn ask() !i32 {
    question := []str{"sh", "-c", "printf 'name? ' >/dev/tty; read -r name </dev/tty; echo \"$name\""}
    answer := output(process.Command{argv: question, terminal: true})?
    print("terminal: ${stdio.is_terminal(0)}, answer: ${answer}")
    return 0
}
