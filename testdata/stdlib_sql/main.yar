package main

import "std/fs"
import "std/sql"
import "std/strings"
import "std/time"

error Unwanted

@derive(sql)
struct Todo {
    id i64
    title str
    done bool
    priority *i32
}

fn open_todos(path str) !sql.Database {
    db := sql.open(path)?
    db.script("create table if not exists todos (id integer primary key, title text not null unique, done boolean not null default false, priority integer); -- tasks\ncreate table if not exists log (line text);")?
    return db
}

fn add(db sql.Database, title str) !i64 {
    row := db.query_one("insert into todos (title) values (?) returning id", []sql.Value{sql.text(title)})?
    return row.as_i64("id")
}

fn all(db sql.Database) ![]Todo {
    rows := db.query("select * from todos order by id", []sql.Value{})?
    todos := []Todo{}
    for i := 0; i < len(rows); i += 1 {
        todos = append(todos, todo_from_row(rows[i])?)
    }
    return todos
}

fn main() !i32 needs { fs.Write, time.Clock } {
    db := open_todos(":memory:")?
    add(db, "ship it")?
    todos := all(db)?
    db.close()?
    print("${len(todos)} ${todos[0].title}\n")
    return 0
}

test "rows become structs" needs { fs.Write, time.Clock } {
    db := open_todos(":memory:")?
    assert add(db, "one")? == 1
    assert add(db, "it's; drop table todos --")? == 2
    changed := db.execute("update todos set done = ?, priority = ?2 where id = ?3", []sql.Value{sql.boolean(true), sql.integer(-5), sql.integer(2)})?
    assert changed == 1
    todos := all(db)?
    assert len(todos) == 2
    assert !todos[0].done && todos[0].priority == nil
    assert todos[1].title == "it's; drop table todos --" && todos[1].done && *todos[1].priority == -5
    assert db.execute("create table other (x integer)", []sql.Value{})? == 0
    assert db.execute("delete from todos", []sql.Value{})? == 2
    db.close()?
}

test "values keep their bytes" (value str, number i64) needs { fs.Write, time.Clock } {
    directory := fs.Write.temp_dir("yar-sql")?
    path := directory + "/values.db"
    db := sql.open(path)?
    db.script("create table v (t text, n integer, b blob, z text)")?
    db.execute("insert into v values (?, ?, ?, ?)", []sql.Value{sql.text(value), sql.integer(number), sql.Value.Blob(value), sql.Value.Null})?
    db.close()?
    db = sql.open(path)?
    row := db.query_one("select * from v", []sql.Value{})?
    assert row.as_str("t")? == value
    assert row.as_i64("n")? == number
    assert row.is_null("z")? && !row.is_null("t")?
    match row.get("b")? {
    case sql.Value.Blob(found) {
        assert found.bytes == value
    }
    else {
        assert false
    }
    }
    db.close()?
    fs.Write.remove_all(directory)?
}

// shown gives the first column of the first row, with its type.
fn shown(db sql.Database, text str) str {
    row := db.query_one("select x, typeof(x) as kind from (${text}) q", []sql.Value{}) or |err| {
        return "${err}: ${db.message()}"
    }
    kind := row.as_str("kind") or |err| {
        return "${err}"
    }
    value := db.query_one("select cast(x as text) as x from (${text}) q", []sql.Value{}) or |err| {
        return "${err}"
    }
    number := value.as_str("x") or |err| {
        return kind
    }
    return kind + " " + number
}

test "numbers are exact" needs { fs.Write, time.Clock } {
    db := sql.open(":memory:")?
    assert shown(db, "select 0.1 + 0.2 as x") == "decimal 0.3"
    assert shown(db, "select 1.50 * 3 as x") == "decimal 4.50"
    assert shown(db, "select 1.5 / 4 as x") == "decimal 0.375"
    assert shown(db, "select 1.0 / 3 as x") == "decimal 0.33333333333333333"
    assert shown(db, "select round(2.0 / 3, 2) as x") == "decimal 0.67"
    assert shown(db, "select round(-2.5) as x") == "decimal -3"
    assert shown(db, "select 7 / 2 as x") == "integer 3"
    assert shown(db, "select -7 % 3 as x") == "integer -1"
    assert shown(db, "select cast(-2.9 as integer) as x") == "integer -2"
    assert shown(db, "select 1.10 = 1.1 as x") == "boolean true"
    assert shown(db, "select 9223372036854775807 > 1.5 as x") == "boolean true"
    assert strings.has_prefix(shown(db, "select 9223372036854775807 + 1 as x"), "error.OutOfRange")
    assert strings.has_prefix(shown(db, "select -9223372036854775808 / -1 as x"), "error.OutOfRange")
    assert strings.has_prefix(shown(db, "select 1 / 0 as x"), "error.OutOfRange")
    assert strings.has_prefix(shown(db, "select 1000000000.5 * 1000000000.5 as x"), "error.OutOfRange")
    db.close()?
}

fn failure(db sql.Database, text str, params []sql.Value) str {
    db.query(text, params) or |err| {
        return "${err}: ${db.message()}"
    }
    return "ok"
}

test "errors explain themselves" needs { fs.Write, time.Clock } {
    db := open_todos(":memory:")?
    add(db, "same")?
    none := []sql.Value{}
    assert failure(db, "selec 1", none) == "error.InvalidSQL: near \"selec\": expected a statement"
    assert failure(db, "select 1 +", none) == "error.InvalidSQL: the SQL ends too early: a value is missing"
    assert failure(db, "select \"text\"", none) == "error.InvalidSQL: no such column: text"
    assert failure(db, "select * from nothing", none) == "error.InvalidSQL: no such table: nothing"
    assert failure(db, "select ?", []sql.Value{sql.decimal("many")}) == "error.InvalidArgument: \"many\" is not a decimal with at most 18 digits"
    assert failure(db, "", none) == "error.InvalidSQL: the SQL has no statement"
    assert failure(db, "select 1; select 2", none) == "error.InvalidSQL: the SQL has more than one statement"
    assert failure(db, "select 1; -- done", none) == "ok"
    assert failure(db, "select ?", none) == "error.InvalidArgument: the SQL has 1 parameters, but the call has 0"
    assert failure(db, "insert into todos (title) values ('same')", none) == "error.Constraint: not unique: todos (title)"
    assert failure(db, "insert into todos (title) values (null)", none) == "error.Constraint: the column todos.title cannot be null"
    assert failure(db, "insert into todos (title) values (5)", none) == "error.TypeMismatch: the column title cannot hold a value of type integer"
    assert failure(db, "select 1 = 'one'", none) == "error.TypeMismatch: cannot compare integer with text"
    assert failure(db, "select a.id from todos a join todos b on true where id = 1", none) == "error.InvalidSQL: the column id is ambiguous; put the table before it"
    assert failure(db, "begin", none) == "error.InvalidSQL: use db.transaction for a transaction"
    assert failure(db, "select " + strings.repeat("(", 5000), none) == "error.InvalidSQL: the SQL is nested too deep"
    assert failure(db, "with recursive n(x) as (select 'some more text' union all select x || x from n) select * from n", none) == "error.LimitExceeded: the result is larger than 64 MiB"
    assert failure(db, "select 1", none) == "ok" && db.message() == ""
    assert len(all(db)?) == 1
    db.close()?
    assert failure(db, "select 1", none) == "error.Closed: "
}

fn read_wrong(row sql.Row, name str) !void {
    if name == "t" {
        row.as_i64(name)?
    } else if name == "big" {
        row.as_i32(name)?
    } else if name == "two" {
        row.as_bool(name)?
    } else {
        row.as_str(name)?
    }
}

fn read_error(row sql.Row, name str) str {
    read_wrong(row, name) or |err| {
        return "${err}"
    }
    return "ok"
}

test "typed reads check the value" needs { fs.Write, time.Clock } {
    db := sql.open(":memory:")?
    row := db.query_one("select 'x' as t, 3000000000 as big, 2 as two", []sql.Value{})?
    assert read_error(row, "t") == "error.TypeMismatch"
    assert read_error(row, "big") == "error.OutOfRange"
    assert read_error(row, "two") == "error.TypeMismatch"
    assert read_error(row, "none") == "error.NotFound"
    db.close()?
}

// lines joins the columns of a result with spaces, and its rows with commas.
fn lines(db sql.Database, text str) !str {
    rows := db.query(text, []sql.Value{})?
    out := []str{}
    for i := 0; i < len(rows); i += 1 {
        columns := rows[i].columns()
        parts := []str{}
        for c := 0; c < len(columns); c += 1 {
            match rows[i].get(columns[c])? {
            case sql.Value.Null {
                parts = append(parts, "-")
            }
            case sql.Value.Integer(found) {
                parts = append(parts, to_str(found.value))
            }
            case sql.Value.Decimal(found) {
                parts = append(parts, found.text)
            }
            case sql.Value.Text(found) {
                parts = append(parts, found.value)
            }
            case sql.Value.Boolean(found) {
                parts = append(parts, to_str(found.value))
            }
            case sql.Value.Blob(found) {
                parts = append(parts, found.bytes)
            }
            }
        }
        out = append(out, strings.join(parts, " "))
    }
    return strings.join(out, ",")
}

fn open_shop(path str) !sql.Database {
    db := sql.open(path)?
    db.script("create table customers (id integer primary key, name text not null); create table orders (id integer primary key, customer_id integer not null references customers(id) on delete cascade, total decimal not null check (total >= 0)); create index orders_customer on orders (customer_id); insert into customers (name) values ('Ada'), ('Ben'), ('Cy'); insert into orders (customer_id, total) values (1, 10.25), (1, 5.75), (2, 100);")?
    return db
}

test "queries join, group, and sort" needs { fs.Write, time.Clock } {
    db := open_shop(":memory:")?
    assert lines(db, "select c.name, count(o.id) as orders, sum(o.total) as total from customers c left join orders o on o.customer_id = c.id group by c.id order by total desc")? == "Ben 1 100,Ada 2 16.00,Cy 0 -"
    assert lines(db, "select name from customers c where not exists (select 1 from orders where customer_id = c.id)")? == "Cy"
    assert lines(db, "select name from customers where id in (select customer_id from orders where total < 6) or name like 'b%' order by 1")? == "Ada,Ben"
    assert lines(db, "select avg(total) as a, min(total) as b, max(total) as c from orders having count(*) = 3")? == "38.666666666666667 5.75 100"
    assert lines(db, "with big as (select * from orders where total > 6) select c.name, big.total from big join customers c on c.id = big.customer_id order by big.total")? == "Ada 10.25,Ben 100"
    assert lines(db, "with recursive n(x) as (select 1 union all select x * 2 from n where x < 50) select x from n where x > 4")? == "8,16,32,64"
    assert lines(db, "select name from customers union select 'Ada' union select 'Zed' order by name desc limit 2 offset 1")? == "Cy,Ben"
    assert lines(db, "select id, case when total > 50 then 'big' when total > 6 then 'some' else 'small' end as size from orders order by id desc")? == "3 big,2 small,1 some"
    db.close()?
}

test "writes follow the rules of the tables" needs { fs.Write, time.Clock } {
    db := open_shop(":memory:")?
    none := []sql.Value{}
    assert failure(db, "insert into orders (customer_id, total) values (9, 1)", none) == "error.Constraint: orders refers to a row that customers does not have"
    assert failure(db, "insert into orders (customer_id, total) values (1, 1), (1, -1)", none) == "error.Constraint: a check of orders failed"
    assert lines(db, "select count(*) as n from orders")? == "3"
    assert lines(db, "delete from customers where name = 'Ada' returning id, name")? == "1 Ada"
    assert lines(db, "select id from orders")? == "3"
    assert lines(db, "insert into customers values (2, 'New') on conflict (id) do update set name = name || '/' || excluded.name returning name")? == "Ben/New"
    db.script("create unique index names on customers (name); alter table customers add column vip boolean not null default false; alter table customers drop column name") or |err| {
        assert err == sql.Constraint
        assert lines(db, "select * from customers order by id")? == "2 Ben/New,3 Cy"
        db.close()?
        return
    }
    assert false
}

test "a transaction keeps all changes or none" needs { fs.Write, time.Clock } {
    db := open_todos(":memory:")?
    db.transaction(fn(tx sql.Database) !void {
        add(tx, "kept")?
        assert_busy_message(tx)?
    })?
    db.transaction(fn(tx sql.Database) !void {
        add(tx, "lost")?
        return error.Unwanted
    }) or |err| {
        assert err == error.Unwanted
        todos := all(db)?
        assert len(todos) == 1 && todos[0].title == "kept"
        db.close()?
        return
    }
    assert false
}

// A failed statement takes back only its own changes.
fn assert_busy_message(tx sql.Database) !void {
    if failure(tx, "insert into todos (title) values ('new'), ('kept')", []sql.Value{}) != "error.Constraint: not unique: todos (title)" {
        return error.Unwanted
    }
    tx.transaction(fn(inner sql.Database) !void {
        return
    }) or |err| {
        if err == sql.InvalidArgument {
            return
        }
        return err
    }
    return error.Unwanted
}

fn insert_many(db sql.Database, name str) !i32 {
    for i := 0; i < 50; i += 1 {
        add(db, "${name} ${i}")?
    }
    return 50
}

fn insert_from(path str, name str) !i32 {
    db := sql.open(path)?
    count := insert_many(db, name)?
    db.close()?
    return count
}

fn insert_together(db sql.Database, name str) !i32 {
    db.transaction(fn(tx sql.Database) !void {
        insert_many(tx, name)?
    })?
    return 50
}

test "tasks share a database, and connections share a file" needs { fs.Write, time.Clock } {
    directory := fs.Write.temp_dir("yar-sql")?
    path := directory + "/todos.db"
    db := open_todos(path)?
    results := taskgroup []!i32 {
        spawn insert_many(db, "a")
        spawn insert_together(db, "b")
        spawn insert_from(path, "c")
        spawn insert_from(path, "d")
    }
    for i := 0; i < len(results); i += 1 {
        assert results[i]? == 50
    }
    assert len(all(db)?) == 200
    db.close()?
    fs.Write.remove_all(directory)?
}

fn count_for_ever(db sql.Database) !str {
    db.query("with recursive n(x) as (select 1 union all select 1 - x from n) select max(x) from n", []sql.Value{})?
    return "finished"
}

fn give_up() !str {
    time.Clock.sleep(time.milliseconds(50)?)?
    return "gave up"
}

fn insert_for_ever(db sql.Database) !str {
    db.transaction(fn(tx sql.Database) !void {
        add(tx, "canceled")?
        count_for_ever(tx)?
    })?
    return "finished"
}

test "a race stops a long query and its transaction" needs { fs.Write, time.Clock } {
    directory := fs.Write.temp_dir("yar-sql")?
    path := directory + "/todos.db"
    db := open_todos(path)?
    winner := race !str {
        spawn count_for_ever(db)
        spawn insert_for_ever(db)
        spawn give_up()
    }
    assert winner? == "gave up"
    other := sql.open(path)?
    add(other, "next")?
    todos := all(db)?
    assert len(todos) == 1 && todos[0].title == "next"
    other.close()?
    db.close()?
    fs.Write.remove_all(directory)?
}

test "a crash loses only what was not complete" needs { fs.Write, time.Clock } {
    directory := fs.Write.temp_dir("yar-sql")?
    path := directory + "/shop.db"
    db := open_shop(path)?
    db.execute("delete from orders where id = 2", []sql.Value{})?
    db.close()?
    file := fs.Write.open_shared(path)?
    whole := file.read_at(0, 1000000)?
    // The last record is 12 bytes and the change "D", "orders", and the id.
    file.truncate(i32_to_i64(len(whole) - 1))?
    db = sql.open(path)?
    assert lines(db, "select id from orders")? == "1,2,3"
    db.execute("delete from orders where id = 3", []sql.Value{})?
    db.close()?
    db = sql.open(path)?
    assert lines(db, "select id from orders")? == "1,2"
    db.close()?

    // A changed byte in the middle is damage and not a crash.
    file.truncate(0)?
    file.append(whole[:200] + chr(whole[200] ^ 1) + whole[201:])?
    file.close()?
    assert open_error(path) == "error.Corrupt"
    fs.Write.remove_all(directory)?
}

test "the file does not keep old rows for ever" needs { fs.Read, fs.Write, time.Clock } {
    directory := fs.Write.temp_dir("yar-sql")?
    path := directory + "/shop.db"
    db := open_shop(path)?
    other := sql.open(path)?
    file := fs.Write.open_shared(path)?
    for i := 0; i < 30; i += 1 {
        db.execute("with recursive n(x) as (select 1 union all select x + 1 from n where x < 500) insert into orders (customer_id, total) select 2, x from n", []sql.Value{})?
        db.execute("delete from orders where customer_id = 2", []sql.Value{})?
    }
    assert file.read_at(0, 1000000)? != fs.Read.read_file(path)?
    assert lines(other, "select id, total from orders")? == "1 10.25,2 5.75"
    other.execute("insert into orders (customer_id, total) values (3, 1)", []sql.Value{})?
    assert lines(db, "select id, total from orders where customer_id = 3")? == "15004 1"
    other.close()?
    db.close()?
    file.close()?
    fs.Write.remove_all(directory)?
}

fn open_error(path str) str {
    sql.open(path) or |err| {
        return "${err}"
    }
    return "ok"
}

test "a path must name a database" needs { fs.Read, fs.Write, time.Clock } {
    assert open_error("") == "error.InvalidArgument"
    assert open_error("/no/such/directory/x.db") == "error.CannotOpen"
    directory := fs.Write.temp_dir("yar-sql")?
    fs.Write.write_file(directory + "/notes.txt", "yar-sql is a database")?
    assert open_error(directory + "/notes.txt") == "error.Corrupt"
    assert fs.Read.read_file(directory + "/notes.txt")? == "yar-sql is a database"
    fs.Write.remove_all(directory)?
}
