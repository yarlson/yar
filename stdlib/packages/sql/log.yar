package sql

import "std/fs"
import "std/strings"
import "std/time"

// The file is a header and a list of records. A record is one transaction: the
// size of its changes, their checksum, a checksum of these two, and the changes.
// The changes are "S" for a schema statement, "P" for a row with its values, "D"
// for a deleted row, "N" for the next id of a table, and "M" when a new file with
// only the live rows takes the place of this one.

fn header(generation i64) str {
    digits := to_str(generation)
    return "yar-sql 1 " + strings.repeat("0", 16 - len(digits)) + digits + "\n"
}

fn number_bytes(value i64, count i32) str {
    out := sb_new()
    for i := 0; i < count; i += 1 {
        sb_write(out, chr(i64_to_i32(value & 255)))
        value = value >> 8
    }
    return sb_finish(out)
}

fn bytes_number(data str, at i32, count i32) i64 {
    var out i64 = 0
    for i := count - 1; i >= 0; i -= 1 {
        out = out << 8 | i32_to_i64(data[at + i])
    }
    return out
}

fn sized(text str) str {
    return number_bytes(i32_to_i64(len(text)), 4) + text
}

fn checksum_table() []i32 {
    table := []i32{}
    for i := 0; i < 256; i += 1 {
        value := i
        for bit := 0; bit < 8; bit += 1 {
            if value & 1 == 1 {
                value = value >>> 1 ^ -306674912
            } else {
                value = value >>> 1
            }
        }
        table = append(table, value)
    }
    return table
}

// checksum is CRC-32 as in zlib.
fn checksum(table []i32, data str, start i32, end i32) i64 {
    value := -1
    for i := start; i < end; i += 1 {
        value = value >>> 8 ^ table[(value ^ data[i]) & 255]
    }
    return i32_to_i64(value ^ -1) & 0xffffffff
}

fn put_text(name str, id i64, values []Value) str {
    out := sb_new()
    sb_write(out, "P" + sized(name))
    sb_write(out, number_bytes(id, 8))
    sb_write(out, number_bytes(i32_to_i64(len(values)), 4))
    for i := 0; i < len(values); i += 1 {
        match values[i] {
        case Value.Null {
            sb_write(out, "n")
        }
        case Value.Boolean(found) {
            if found.value {
                sb_write(out, "t")
            } else {
                sb_write(out, "f")
            }
        }
        case Value.Integer(found) {
            sb_write(out, "i" + number_bytes(found.value, 8))
        }
        case Value.Decimal(found) {
            sb_write(out, "d" + sized(found.text))
        }
        case Value.Text(found) {
            sb_write(out, "s" + sized(found.value))
        }
        case Value.Blob(found) {
            sb_write(out, "b" + sized(found.bytes))
        }
        }
    }
    return sb_finish(out)
}

fn remove_text(name str, id i64) str {
    return "D" + sized(name) + number_bytes(id, 8)
}

fn make_record(db *State, changes str) str {
    size := number_bytes(i32_to_i64(len(changes)), 4) + number_bytes(checksum(db.crc, changes, 0, len(changes)), 4)
    return size + number_bytes(checksum(db.crc, size, 0, 8), 4) + changes
}

struct Reader {
    data str
    at i32
    end i32
}

fn read_number(r *Reader, count i32) !i64 {
    if r.at + count > r.end {
        return error.Corrupt
    }
    r.at += count
    return bytes_number(r.data, r.at - count, count)
}

fn read_sized(r *Reader) !str {
    size := i64_to_i32(read_number(r, 4)?)
    if size < 0 || size > r.end - r.at {
        return error.Corrupt
    }
    r.at += size
    return r.data[r.at - size:r.at]
}

fn read_value(r *Reader) !Value {
    kind := i64_to_i32(read_number(r, 1)?)
    if kind == 'n' {
        return Value.Null
    }
    if kind == 't' || kind == 'f' {
        return Value.Boolean(kind == 't')
    }
    if kind == 'i' {
        return Value.Integer(read_number(r, 8)?)
    }
    text := read_sized(r)?
    if kind == 'd' {
        return Value.Decimal(text)
    }
    if kind == 's' {
        return Value.Text(text)
    }
    if kind == 'b' {
        return Value.Blob(text)
    }
    return error.Corrupt
}

// apply does the changes of one record.
fn apply(db *State, r *Reader) !void {
    for r.at < r.end {
        kind := i64_to_i32(read_number(r, 1)?)
        name := read_sized(r)?
        if kind == 'S' {
            parser := new_parser(name)?
            statement := parse_statement(&parser)?
            ctx := Context{}
            run_statement(db, &ctx, &statement)?
            forget_undo(db)
            continue
        }
        t := find_table(db, name)
        if t < 0 {
            return error.Corrupt
        }
        id := read_number(r, 8)?
        table := &db.tables[t]
        if kind == 'N' {
            table.next_id = id
            continue
        }
        db.logged += 1
        place := find_id(table, id)
        if place >= 0 {
            remove_row(table, place)
        }
        if kind == 'P' {
            count := read_number(r, 4)?
            values := []Value{}
            for i := 0; i32_to_i64(i) < count; i += 1 {
                values = append(values, read_value(r)?)
            }
            put_row(table, id, values)
        } else if kind != 'D' {
            return error.Corrupt
        }
    }
}

// forget_undo ends a transaction whose changes stay.
fn forget_undo(db *State) void {
    for i := 0; i < db.undo_count; i += 1 {
        if db.undo[i].kind == UndoKind.DropTable {
            db.tables[db.undo[i].table] = Table{name: "", dropped: true}
        } else if db.undo[i].kind == UndoKind.DropIndex {
            db.tables[db.undo[i].table].indexes[db.undo[i].index].blocks = []Block{}
        }
    }
    db.undo = []Undo{}
    db.changes = []str{}
    db.undo_count = 0
}

fn io_error(db *State, what str, err error) error {
    db.message = "cannot ${what} the file: ${err}"
    return error.IO
}

fn corrupt(db *State) error {
    db.message = "the file is damaged at byte ${db.offset}"
    return error.Corrupt
}

fn log_file(db *State) fs.SharedFile {
    return *db.file
}

fn read_log(db *State, offset i64, count i32) !str {
    return log_file(db).read_at(offset, count) or |err| {
        return io_error(db, "read", err)
    }
}

// replay reads the records that this State does not have yet. It returns true at
// the record that says that a new file took the place of this one.
fn replay(db *State) !bool {
    size := 1048576
    for {
        data := read_log(db, db.offset, size)?
        at := 0
        for len(data) - at >= 12 {
            count := bytes_number(data, at, 4)
            if checksum(db.crc, data, at, at + 8) != bytes_number(data, at + 8, 4) || count == 0 || count > 1073741824 {
                return bad_record(db)
            }
            end := i32_to_i64(at + 12) + count
            if end > i32_to_i64(len(data)) {
                break
            }
            stop := i64_to_i32(end)
            if checksum(db.crc, data, at + 12, stop) != bytes_number(data, at + 4, 4) {
                return bad_record(db)
            }
            if data[at + 12] == 'M' {
                return true
            }
            reader := Reader{data: data, at: at + 12, end: stop}
            apply(db, &reader) or |err| {
                return corrupt(db)
            }
            db.offset += i32_to_i64(stop - at)
            at = stop
        }
        if len(data) < size {
            if at < len(data) {
                return torn(db)
            }
            return false
        }
        if at == 0 {
            size = i64_to_i32(bytes_number(data, 0, 4)) + 13
        } else {
            size = 1048576
        }
    }
    return false
}

// bad_record finds out why a record is bad. Each record is on the disk before the
// next one starts, so only the last one can be left from a crash. If a good record
// comes later, something damaged the file.
fn bad_record(db *State) !bool {
    offset := db.offset + 1
    for {
        data := read_log(db, offset, 1048576)?
        for at := 0; len(data) - at >= 12; at += 1 {
            if checksum(db.crc, data, at, at + 8) == bytes_number(data, at + 8, 4) && bytes_number(data, at, 4) > 0 {
                return corrupt(db)
            }
        }
        if len(data) < 1048576 {
            return torn(db)
        }
        offset += i32_to_i64(len(data) - 11)
    }
    return false
}

// torn handles a last record that is not complete. Another process can be about to
// write it. With the lock it can only be left from a crash.
fn torn(db *State) !bool {
    if db.locked {
        log_file(db).truncate(db.offset) or |err| {
            return io_error(db, "cut", err)
        }
    }
    return false
}

fn lock(db *State) !void {
    for tries := 0; tries < 5000; tries += 1 {
        locked := log_file(db).try_lock() or |err| {
            return io_error(db, "lock", err)
        }
        if locked {
            db.locked = true
            return
        }
        db.clock.sleep(time.nanoseconds(1000000))?
    }
    db.message = "another connection writes for more than 5 seconds"
    return error.Busy
}

fn unlock(db *State) void {
    if db.locked {
        db.locked = false
        // Closing the file ends the lock too.
        log_file(db).unlock() or |err| {
            return
        }
    }
}

fn open_file(db *State) !void {
    file := db.files.open_shared(db.path) or |err| {
        db.message = "cannot open ${db.path}: ${err}"
        return error.CannotOpen
    }
    db.file = &file
    db.tables = []Table{}
    db.logged = 0
    db.locked = false
}

fn close_file(db *State) void {
    unlock(db)
    log_file(db).close() or |err| {
        return
    }
}

// read_header returns the number of the file, and writes the header of a new one.
fn read_header(db *State) !i64 {
    size := len(header(0))
    found := read_log(db, 0, size)?
    if len(found) < size && strings.has_prefix(header(0), found[:smaller(len(found), 10)]) {
        lock(db)?
        found = read_log(db, 0, size)?
        if len(found) < size {
            write_header(db) or |err| {
                unlock(db)
                return io_error(db, "write", err)
            }
            found = header(1)
        }
        unlock(db)
    }
    if len(found) == size && strings.has_prefix(found, "yar-sql 1 ") {
        generation := strings.parse_i64(found[10:26]) or |err| {
            generation := -1
            return i32_to_i64(generation)
        }
        return generation
    }
    db.message = "${db.path} is not a database"
    return error.Corrupt
}

fn write_header(db *State) !void {
    log_file(db).truncate(0)?
    log_file(db).append(header(1))?
    log_file(db).sync()?
}

fn load(db *State) !void {
    open_file(db)?
    db.generation = read_header(db) or |err| {
        close_file(db)
        return err
    }
    db.offset = i32_to_i64(len(header(0)))
}

// catch_up reads what other connections wrote. With for_write it takes the lock
// first and keeps it.
fn catch_up(db *State, for_write bool) !void {
    if for_write {
        lock(db)?
    }
    for replay(db)? {
        if !db.locked {
            lock(db)?
        }
        // The old file ends here. If the path still has it, the process that wanted to
        // replace it stopped too early.
        old := log_file(db)
        generation := db.generation
        next := db.files.open_shared(db.path) or |err| {
            return io_error(db, "open", err)
        }
        db.file = &next
        db.locked = false
        found := read_header(db) or |err| {
            close_file(db)
            db.file = &old
            db.locked = true
            return err
        }
        if found == generation {
            log_file(db).close() or |err| {
                return io_error(db, "close", err)
            }
            db.file = &old
            db.locked = true
            log_file(db).truncate(db.offset) or |err| {
                return io_error(db, "cut", err)
            }
        } else {
            old.close() or |err| {
                return io_error(db, "close", err)
            }
            db.tables = []Table{}
            db.logged = 0
            db.generation = found
            db.offset = i32_to_i64(len(header(0)))
        }
        if for_write && !db.locked {
            lock(db)?
        } else if !for_write {
            unlock(db)
        }
    }
}

fn begin(db *State) !void {
    if db.has_file {
        catch_up(db, true) or |err| {
            unlock(db)
            return err
        }
    }
}

fn roll_back(db *State) void {
    undo_to(db, 0)
    forget_undo(db)
    unlock(db)
}

// commit returns when the changes are on the disk.
fn commit(db *State) !void {
    if db.has_file && db.undo_count > 0 {
        write_changes(db) or |err| {
            roll_back(db)
            return err
        }
    }
    forget_undo(db)
    if db.has_file && db.logged > 10000 && db.logged > 2 * live_rows(db) {
        // The changes are safe already. The next commit tries again.
        compact(db) or |err| {
            db.message = "cannot make the file smaller: ${err}"
        }
    }
    unlock(db)
}

fn write_changes(db *State) !void {
    out := sb_new()
    var size i64 = 0
    var rows i64 = 0
    for i := 0; i < db.undo_count; i += 1 {
        size += i32_to_i64(len(db.changes[i]))
        if size > 1073741824 {
            sb_discard(out)
            db.message = "the transaction changes more than 1 GiB"
            return error.LimitExceeded
        }
        sb_write(out, db.changes[i])
        rows += 1
    }
    data := make_record(db, sb_finish(out))
    append_synced(log_file(db), data) or |err| {
        log_file(db).truncate(db.offset) or |second| {
            return io_error(db, "write", second)
        }
        return io_error(db, "write", err)
    }
    db.offset += i32_to_i64(len(data))
    db.logged += rows
}

fn append_synced(file fs.SharedFile, data str) !void {
    file.append(data)?
    file.sync()?
}

fn live_rows(db *State) i64 {
    var count i64 = 0
    for i := 0; i < len(db.tables); i += 1 {
        count += i32_to_i64(db.tables[i].live)
    }
    return count
}

// compact writes a new file with only the live rows and puts it at the path.
fn compact(db *State) !void {
    path := db.path + "-new"
    file := db.files.open_shared(path)?
    size := write_live(db, file) or |err| {
        file.close()?
        db.files.remove_all(path)?
        return err
    }
    mark := make_record(db, "M")
    append_synced(log_file(db), mark) or |err| {
        log_file(db).truncate(db.offset)?
        file.close()?
        return err
    }
    db.files.rename(path, db.path) or |err| {
        log_file(db).truncate(db.offset)?
        file.close()?
        return err
    }
    close_file(db)
    db.file = &file
    db.generation += 1
    db.offset = size
    db.logged = live_rows(db)
}

fn write_live(db *State, file fs.SharedFile) !i64 {
    // A process that stopped too early can leave an old file.
    file.truncate(0)?
    text := header(db.generation + 1)
    file.append(text)?
    size := i32_to_i64(len(text))
    for t := 0; t < len(db.tables); t += 1 {
        table := &db.tables[t]
        if table.dropped {
            continue
        }
        out := sb_new()
        waiting := 0
        for i := 0; i < len(table.history); i += 1 {
            sb_write(out, schema_text(table.history[i]))
        }
        for cursor := (Cursor{block: 0, at: 0}); cursor.block < table.indexes[0].used; cursor = next_cursor(table, 0, cursor) {
            place := place_at(table, 0, cursor)
            row := put_text(table.name, table.rows[place].id, table.rows[place].values)
            sb_write(out, row)
            waiting += len(row)
            if waiting > 1048576 {
                data := make_record(db, sb_finish(out))
                file.append(data)?
                size += i32_to_i64(len(data))
                out = sb_new()
                waiting = 0
            }
        }
        sb_write(out, "N" + sized(table.name) + number_bytes(table.next_id, 8))
        data := make_record(db, sb_finish(out))
        file.append(data)?
        size += i32_to_i64(len(data))
    }
    file.sync()?
    return size
}
