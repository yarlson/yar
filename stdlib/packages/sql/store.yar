package sql

import "std/fs"
import "std/time"

struct Column {
    name str
    kind ColumnKind
    not_null bool
    dropped bool
    default *Expr
    // The value in rows from before "add column".
    missing Value
}

struct Stored {
    id i64
    values []Value
    live bool
}

// Block has places of rows in the order of an index.
struct Block {
    places [256]i32
    count i32
}

// Index 0 of a table orders the rows by their id and has no columns.
struct Index {
    name str
    text str
    columns []i32
    unique bool
    dropped bool
    blocks []Block
    sequence []i32
    used i32
}

struct ForeignKey {
    columns []i32
    table str
    targets []str
    on_delete str
}

struct Table {
    name str
    dropped bool
    // The statements that made this table.
    history []str
    columns []Column
    // The column that is the same as the id, or -1.
    id_column i32
    next_id i64
    rows []Stored
    free []i32
    free_count i32
    live i32
    indexes []Index
    checks []*Expr
    foreign []ForeignKey
}

enum UndoKind {
    Nothing
    PutRow
    RemoveRow
    CreateTable
    DropTable
    CreateIndex
    DropIndex
    AddColumn
    DropColumn
}

struct Undo {
    kind UndoKind
    table i32
    index i32
    id i64
    values []Value
    // The next id of the table before the change.
    next_id i64
}

// State is a whole database. It moves through the channel of its Database.
struct State {
    files fs.Write
    clock time.Clock
    tables []Table
    undo []Undo
    undo_count i32
    // What the open transaction adds to the log.
    changes []str
    message str
    closed bool
    // The open transaction, or 0.
    transaction i64
    last_transaction i64
    has_file bool
    path str
    file *fs.SharedFile
    // The number in the header of the file.
    generation i64
    offset i64
    locked bool
    // Row changes in the log, to see when most of them are old.
    logged i64
    crc []i32
}

// Cursor is a position in an index.
struct Cursor {
    block i32
    at i32
}

fn find_table(db *State, name str) i32 {
    for i := 0; i < len(db.tables); i += 1 {
        if !db.tables[i].dropped && db.tables[i].name == name {
            return i
        }
    }
    return -1
}

fn find_column(table *Table, name str) i32 {
    for i := 0; i < len(table.columns); i += 1 {
        if !table.columns[i].dropped && table.columns[i].name == name {
            return i
        }
    }
    return -1
}

fn column_value(table *Table, place i32, column i32) Value {
    if column < len(table.rows[place].values) {
        return clone(table.rows[place].values[column])
    }
    return clone(table.columns[column].missing)
}

// compare_place compares a row with the first values of a key, and then with an id
// if by_id is set.
fn compare_place(table *Table, which i32, place i32, key []Value, by_id bool, id i64) i32 {
    for i := 0; i < len(key); i += 1 {
        column := table.indexes[which].columns[i]
        order := 0
        if column < len(table.rows[place].values) {
            order = compare_values(table.rows[place].values[column], key[i])
        } else {
            order = compare_values(table.columns[column].missing, key[i])
        }
        if order != 0 {
            return order
        }
    }
    if by_id {
        return order_of(table.rows[place].id, id)
    }
    return 0
}

// seek returns the first position whose row is not below the key, or, if after is
// set, the first one that is above it.
fn seek(table *Table, which i32, key []Value, by_id bool, id i64, after bool) Cursor {
    limit := 0
    if after {
        limit = 1
    }
    low := 0
    high := table.indexes[which].used
    for low < high {
        middle := (low + high) / 2
        block := table.indexes[which].sequence[middle]
        last := table.indexes[which].blocks[block].places[table.indexes[which].blocks[block].count - 1]
        if compare_place(table, which, last, key, by_id, id) < limit {
            low = middle + 1
        } else {
            high = middle
        }
    }
    if low == table.indexes[which].used {
        return Cursor{block: low, at: 0}
    }
    block := table.indexes[which].sequence[low]
    start := 0
    end := table.indexes[which].blocks[block].count
    for start < end {
        middle := (start + end) / 2
        if compare_place(table, which, table.indexes[which].blocks[block].places[middle], key, by_id, id) < limit {
            start = middle + 1
        } else {
            end = middle
        }
    }
    return Cursor{block: low, at: start}
}

// place_at returns -1 at the end of the index.
fn place_at(table *Table, which i32, cursor Cursor) i32 {
    index := &table.indexes[which]
    if cursor.block < 0 || cursor.block >= index.used {
        return -1
    }
    return index.blocks[index.sequence[cursor.block]].places[cursor.at]
}

fn next_cursor(table *Table, which i32, cursor Cursor) Cursor {
    index := &table.indexes[which]
    if cursor.at + 1 < index.blocks[index.sequence[cursor.block]].count {
        return Cursor{block: cursor.block, at: cursor.at + 1}
    }
    return Cursor{block: cursor.block + 1, at: 0}
}

fn previous_cursor(table *Table, which i32, cursor Cursor) Cursor {
    if cursor.at > 0 {
        return Cursor{block: cursor.block, at: cursor.at - 1}
    }
    index := &table.indexes[which]
    if cursor.block == 0 {
        return Cursor{block: -1, at: 0}
    }
    return Cursor{block: cursor.block - 1, at: index.blocks[index.sequence[cursor.block - 1]].count - 1}
}

fn add_block(index *Index, position i32) i32 {
    index.blocks = append(index.blocks, Block{})
    block := len(index.blocks) - 1
    if index.used == len(index.sequence) {
        index.sequence = append(index.sequence, 0)
    }
    for i := index.used; i > position; i -= 1 {
        index.sequence[i] = index.sequence[i - 1]
    }
    index.sequence[position] = block
    index.used += 1
    return block
}

fn index_key(table *Table, which i32, place i32) []Value {
    key := []Value{}
    for i := 0; i < len(table.indexes[which].columns); i += 1 {
        key = append(key, column_value(table, place, table.indexes[which].columns[i]))
    }
    return key
}

fn index_add(table *Table, which i32, place i32) void {
    key := index_key(table, which, place)
    cursor := seek(table, which, key, true, table.rows[place].id, false)
    index := &table.indexes[which]
    if index.used == 0 {
        add_block(index, 0)
    }
    position := cursor.block
    at := cursor.at
    if position == index.used {
        position -= 1
        at = index.blocks[index.sequence[position]].count
    }
    block := index.sequence[position]
    if index.blocks[block].count == 256 {
        // Rows often come in order, so a full last block stays full.
        keep := 128
        if at == 256 && position == index.used - 1 {
            keep = 256
        }
        added := add_block(index, position + 1)
        for i := keep; i < 256; i += 1 {
            index.blocks[added].places[i - keep] = index.blocks[block].places[i]
        }
        index.blocks[added].count = 256 - keep
        index.blocks[block].count = keep
        if at >= keep {
            block = added
            at -= keep
        }
    }
    for i := index.blocks[block].count; i > at; i -= 1 {
        index.blocks[block].places[i] = index.blocks[block].places[i - 1]
    }
    index.blocks[block].places[at] = place
    index.blocks[block].count += 1
}

fn index_remove(table *Table, which i32, place i32) void {
    key := index_key(table, which, place)
    cursor := seek(table, which, key, true, table.rows[place].id, false)
    index := &table.indexes[which]
    block := index.sequence[cursor.block]
    count := index.blocks[block].count - 1
    for i := cursor.at; i < count; i += 1 {
        index.blocks[block].places[i] = index.blocks[block].places[i + 1]
    }
    index.blocks[block].count = count
    if count == 0 {
        index.used -= 1
        for i := cursor.block; i < index.used; i += 1 {
            index.sequence[i] = index.sequence[i + 1]
        }
        if index.used == 0 {
            index.blocks = []Block{}
        }
    }
}

fn find_id(table *Table, id i64) i32 {
    place := place_at(table, 0, seek(table, 0, []Value{}, true, id, false))
    if place >= 0 && table.rows[place].id == id {
        return place
    }
    return -1
}

// put_row stores a row in the table and its indexes, and returns its place.
fn put_row(table *Table, id i64, move values []Value) i32 {
    place := 0
    if table.free_count > 0 {
        table.free_count -= 1
        place = table.free[table.free_count]
        table.rows[place] = Stored{id: id, values: values, live: true}
    } else {
        place = len(table.rows)
        table.rows = append(table.rows, Stored{id: id, values: values, live: true})
    }
    if id >= table.next_id && id != 9223372036854775807 {
        table.next_id = id + 1
    }
    table.live += 1
    for i := 0; i < len(table.indexes); i += 1 {
        if !table.indexes[i].dropped {
            index_add(table, i, place)
        }
    }
    return place
}

fn remove_row(table *Table, place i32) void {
    for i := 0; i < len(table.indexes); i += 1 {
        if !table.indexes[i].dropped {
            index_remove(table, i, place)
        }
    }
    table.rows[place] = Stored{id: 0, values: []Value{}, live: false}
    table.live -= 1
    if table.free_count == len(table.free) {
        table.free = append(table.free, 0)
    }
    table.free[table.free_count] = place
    table.free_count += 1
}

fn record_undo(db *State, move undo Undo) void {
    if db.undo_count < len(db.undo) {
        db.undo[db.undo_count] = undo
    } else {
        db.undo = append(db.undo, undo)
    }
    db.undo_count += 1
}

// undo_to takes back all changes after a mark.
fn undo_to(db *State, mark i32) void {
    for db.undo_count > mark {
        db.undo_count -= 1
        at := db.undo_count
        kind := db.undo[at].kind
        t := db.undo[at].table
        index := db.undo[at].index
        id := db.undo[at].id
        if kind == UndoKind.PutRow {
            remove_row(&db.tables[t], find_id(&db.tables[t], id))
            db.tables[t].next_id = db.undo[at].next_id
        } else if kind == UndoKind.RemoveRow {
            put_row(&db.tables[t], id, clone(db.undo[at].values))
        } else if kind == UndoKind.CreateTable {
            db.tables[t].dropped = true
        } else if kind == UndoKind.DropTable {
            db.tables[t].dropped = false
        } else {
            table := &db.tables[t]
            if kind == UndoKind.CreateIndex {
                table.indexes[index].dropped = true
            } else if kind == UndoKind.DropIndex {
                table.indexes[index].dropped = false
            } else if kind == UndoKind.AddColumn {
                // The log has rows by the numbers of their columns, so no number can be left out.
                table.columns = clone(table.columns[:index])
            } else {
                table.columns[index].dropped = false
            }
            table.history = clone(table.history[:len(table.history) - 1])
        }
        db.undo[at] = Undo{kind: UndoKind.Nothing}
        db.changes[at] = ""
    }
}

// record adds a change to the transaction. Each undo has one text for the log.
fn record(db *State, move undo Undo, change str) void {
    at := db.undo_count
    record_undo(db, undo)
    if at < len(db.changes) {
        db.changes[at] = change
    } else {
        db.changes = append(db.changes, change)
    }
}

fn insert_stored(db *State, t i32, id i64, move values []Value) i32 {
    change := ""
    if db.has_file {
        change = put_text(db.tables[t].name, id, values)
    }
    next_id := db.tables[t].next_id
    place := put_row(&db.tables[t], id, values)
    record(db, Undo{kind: UndoKind.PutRow, table: t, id: id, next_id: next_id}, change)
    return place
}

// delete_stored leaves the change out of the log if the row comes back with its id.
fn delete_stored(db *State, t i32, place i32, logged bool) void {
    id := db.tables[t].rows[place].id
    values := clone(db.tables[t].rows[place].values)
    remove_row(&db.tables[t], place)
    change := ""
    if logged && db.has_file {
        change = remove_text(db.tables[t].name, id)
    }
    record(db, Undo{kind: UndoKind.RemoveRow, table: t, id: id, values: values}, change)
}
