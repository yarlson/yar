package main

import "std/fs"
import "std/path"

fn read(path str) !str {
	return fs.Read.read_file(path)
}

fn main() !i32 needs { fs.Read, fs.Write } {
	root := fs.Write.temp_dir("yar-concurrency-fs")?
	file := path.join([]str{root, "data.txt"})
	fs.Write.write_file(file, "hello")?

	values := taskgroup []!str {
		spawn read(file)
		spawn read(file)
	}

	first := values[0]?
	second := values[1]?
	print(first + "\n")
	print(second + "\n")
	fs.Write.remove_all(root)?
	return 0
}
