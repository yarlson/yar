package settings

import "std/fs"
import "std/strings"

// load and again call each other, and neither lists its service.
fn load(path str, tries i32) !str {
    if tries > 0 {
        return again(path, tries - 1)
    }
    return fs.Read.read_file(path)
}

fn again(path str, tries i32) !str {
    return load(path, tries)
}

pub fn page_size() i64 needs { fs.Read } {
    text := load("page_size.txt", 2) or |err| {
        return 25
    }
    size := strings.parse_i64(strings.trim_right(text, "\n")) or |err| {
        return 25
    }
    return size
}
