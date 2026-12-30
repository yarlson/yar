package testing

import "std/fs"

// save_results tells `yar test` which tests passed: one "0" or "1" for each
// test that ran. A missing file means that no result is known.
pub fn save_results(path str, results str) void {
    fs.write_file(path, results) or |err| {
        return
    }
}
