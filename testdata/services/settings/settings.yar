package settings

import "std/fs"
import "std/strings"

pub fn page_size() i64 needs { fs.Files } {
    text := fs.Files.read_file("page_size.txt") or |err| {
        return 25
    }
    size := strings.parse_i64(strings.trim_right(text, "\n")) or |err| {
        return 25
    }
    return size
}
