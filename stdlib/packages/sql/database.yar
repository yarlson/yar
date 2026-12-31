package sql

import "std/fs"
import "std/time"

// Database is one open database. Tasks can share it: its State goes from one to
// the next through a channel.
pub struct Database {
    state chan[State]
    // The transaction that this value belongs to, or 0.
    token i64
}

// open creates the file when it does not exist. The path ":memory:" gives an empty
// database without a file. All tables are in memory, and the file has their changes.
// The database keeps the services that it was opened with.
pub fn open(path str) !Database needs { fs.Write, time.Clock } {
    if path == "" {
        return error.InvalidArgument
    }
    state := State{files: clone(fs.Write), clock: clone(time.Clock), path: path, has_file: path != ":memory:", crc: checksum_table()}
    if state.has_file {
        load(&state)?
        catch_up(&state, false) or |err| {
            close_file(&state)
            return err
        }
    }
    db := Database{state: chan_new[State](1), token: 0}
    chan_send(db.state, state)?
    return db
}

// take gets the State when no other transaction is open.
fn take(db Database) !State {
    for tries := 0; tries < 5000; tries += 1 {
        state := chan_recv(db.state)?
        if state.transaction == db.token || state.closed {
            return state
        }
        if db.token != 0 {
            chan_send(db.state, state)?
            return error.Closed
        }
        clock := clone(state.clock)
        chan_send(db.state, state)?
        clock.sleep(time.nanoseconds(1000000))?
    }
    state := chan_recv(db.state)?
    state.message = "a transaction is open for more than 5 seconds"
    chan_send(db.state, state)?
    return error.Busy
}

fn checked_params(db *State, params []Value, wanted i32) ![]Value {
    if len(params) != wanted {
        db.message = "the SQL has ${wanted} parameters, but the call has ${len(params)}"
        return error.InvalidArgument
    }
    out := []Value{}
    for i := 0; i < len(params); i += 1 {
        match params[i] {
        case Value.Decimal(found) {
            number := number_from_text(found.text) or |err| {
                db.message = "\"${found.text}\" is not a decimal with at most 18 digits"
                return err
            }
            out = append(out, Value.Decimal(number_to_text(number)))
        }
        else {
            out = append(out, clone(params[i]))
        }
        }
    }
    return out
}

fn run_parsed(db *State, statement *Statement, params []Value) !Result {
    mark := db.undo_count
    ctx := Context{params: clone(params), scope: 1}
    return run_statement(db, &ctx, statement) or |err| {
        undo_to(db, mark)
        db.message = ctx.message
        return err
    }
}

fn parse_next(db *State, parser *Parser) !Statement {
    return parse_statement(parser) or |err| {
        db.message = parser.message
        return err
    }
}

fn start_parser(db *State, sql str) !Parser {
    return new_parser(sql) or |err| {
        db.message = "unknown text at the start"
        return err
    }
}

fn at_end(parser *Parser) bool {
    return parser.token.kind == TokenKind.End
}

fn skip_semicolons(db *State, parser *Parser) !void {
    for accept_symbol(parser, ";") or |err| {
        db.message = parser.message
        return err
    } {
        continue
    }
}

fn run_one(db *State, token i64, sql str, params []Value) !Result {
    db.message = ""
    if db.closed {
        return error.Closed
    }
    parser := start_parser(db, sql)?
    skip_semicolons(db, &parser)?
    if at_end(&parser) {
        db.message = "the SQL has no statement"
        return error.InvalidSQL
    }
    statement := parse_next(db, &parser)?
    skip_semicolons(db, &parser)?
    if !at_end(&parser) {
        db.message = "the SQL has more than one statement"
        return error.InvalidSQL
    }
    values := checked_params(db, params, parser.parameters)?
    if token != 0 {
        return run_parsed(db, &statement, values)
    }
    if statement.kind == StatementKind.Query {
        if db.has_file {
            catch_up(db, false) or |err| {
                unlock(db)
                return err
            }
        }
        return run_parsed(db, &statement, values)
    }
    begin(db)?
    result := run_parsed(db, &statement, values) or |err| {
        roll_back(db)
        return err
    }
    commit(db)?
    return result
}

fn run_script(db *State, sql str) !void {
    parser := start_parser(db, sql)?
    skip_semicolons(db, &parser)?
    for !at_end(&parser) {
        statement := parse_next(db, &parser)?
        checked_params(db, []Value{}, parser.parameters)?
        run_parsed(db, &statement, []Value{})?
        skip_semicolons(db, &parser)?
    }
}

fn run_whole_script(db *State, token i64, sql str) !void {
    db.message = ""
    if db.closed {
        return error.Closed
    }
    if token == 0 {
        begin(db)?
    }
    mark := db.undo_count
    run_script(db, sql) or |err| {
        undo_to(db, mark)
        if token == 0 {
            roll_back(db)
        }
        return err
    }
    if token == 0 {
        commit(db)?
    }
}

fn run(db Database, sql str, params []Value) !Result {
    state := take(db)?
    result := run_one(&state, db.token, sql, params) or |err| {
        chan_send(db.state, state)?
        return err
    }
    chan_send(db.state, state)?
    return result
}

// message explains the last error.
pub fn (db Database) message() str {
    state := chan_recv(db.state) or |err| {
        return ""
    }
    message := state.message
    chan_send(db.state, state) or |err| {
        return ""
    }
    return message
}

// script runs any number of statements, for example to create tables. If one fails,
// none of them has an effect.
pub fn (db Database) script(sql str) !void {
    state := take(db)?
    run_whole_script(&state, db.token, sql) or |err| {
        chan_send(db.state, state)?
        return err
    }
    chan_send(db.state, state)?
}

// execute runs one statement and returns the number of rows that it changed.
pub fn (db Database) execute(sql str, params []Value) !i64 {
    return run(db, sql, params)?.changed
}

// query runs one statement and returns all rows of its result.
pub fn (db Database) query(sql str, params []Value) ![]Row {
    result := run(db, sql, params)?
    return clone(result.rows)
}

// query_one returns the first row, or NoRows.
pub fn (db Database) query_one(sql str, params []Value) !Row {
    rows := db.query(sql, params)?
    if len(rows) == 0 {
        return error.NoRows
    }
    return clone(rows[0])
}

// transaction keeps the changes that body makes with tx when it succeeds, and
// undoes them when it returns an error. Statements that do not use tx wait.
pub fn (db Database) transaction(body fn(Database) !void) !void {
    if db.token != 0 {
        return error.InvalidArgument
    }
    state := take(db)?
    state.message = ""
    if state.closed {
        chan_send(db.state, state)?
        return error.Closed
    }
    begin(&state) or |err| {
        chan_send(db.state, state)?
        return err
    }
    state.last_transaction += 1
    token := state.last_transaction
    state.transaction = token
    chan_send(db.state, state)?
    body(Database{state: db.state, token: token}) or |err| {
        finish_transaction(db, false)?
        return err
    }
    finish_transaction(db, true)?
}

fn finish_transaction(db Database, keep bool) !void {
    for {
        // A canceled task cannot wait, but it must still end the transaction.
        state := chan_recv(db.state) or |err| {
            if err == error.Closed {
                return err
            }
            continue
        }
        state.transaction = 0
        if !keep {
            roll_back(&state)
            chan_send(db.state, state)?
            return
        }
        commit(&state) or |err| {
            chan_send(db.state, state)?
            return err
        }
        chan_send(db.state, state)?
        return
    }
}

pub fn (db Database) close() !void {
    if db.token != 0 {
        return error.InvalidArgument
    }
    state := take(db)?
    if state.closed {
        chan_send(db.state, state)?
        return error.Closed
    }
    if state.has_file {
        close_file(&state)
    }
    chan_send(db.state, State{closed: true})?
}
