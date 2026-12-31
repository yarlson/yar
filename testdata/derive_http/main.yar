package main

import "std/http"
import "std/json"
import "std/net"
import "std/url"

error NotFound
error Taken

@derive(json)
struct Draft {
    title str
    tags []str
}

@derive(json)
struct Todo {
    id i64
    title str
    tags []str
    done bool
}

@derive(http)
@status(404, error.NotFound)
@status(409, error.Taken)
interface Todos {
    @get("/todos")
    list(done *bool, limit i32) ![]Todo

    @post("/todos")
    create(draft Draft) !Todo

    @get("/todos/{id}")
    find(id i64) !Todo

    @put("/todos/{id}/title")
    rename(id i64, title str, note *str) !Todo

    @delete("/todos/{id}")
    remove(id i64) !void

    @get("/files/{path...}")
    file(path str) !str

    @get("/tags/{tag}")
    tagged(tag str) !map[str]i64

    @post("/break")
    break_it() !void
}

error Broken

struct Store {
    todos []Todo
}

fn (s *Store) list(done *bool, limit i32) ![]Todo {
    found := []Todo{}
    for i := 0; i < len(s.todos) && len(found) < limit; i += 1 {
        if done == nil || *done == s.todos[i].done {
            found = append(found, clone(s.todos[i]))
        }
    }
    return found
}

fn (s *Store) create(draft Draft) !Todo {
    for i := 0; i < len(s.todos); i += 1 {
        if s.todos[i].title == draft.title {
            return error.Taken
        }
    }
    todo := Todo{id: i32_to_i64(len(s.todos)) + 1, title: draft.title, tags: clone(draft.tags), done: len(s.todos) % 2 == 1}
    s.todos = append(s.todos, clone(todo))
    return todo
}

fn (s *Store) index_of(id i64) !i32 {
    for i := 0; i < len(s.todos); i += 1 {
        if s.todos[i].id == id {
            return i
        }
    }
    return error.NotFound
}

fn (s *Store) find(id i64) !Todo {
    return clone(s.todos[s.index_of(id)?])
}

fn (s *Store) rename(id i64, title str, note *str) !Todo {
    index := s.index_of(id)?
    s.todos[index].title = title
    if note != nil {
        s.todos[index].tags = []str{*note}
    }
    return clone(s.todos[index])
}

fn (s *Store) remove(id i64) !void {
    index := s.index_of(id)?
    kept := []Todo{}
    for i := 0; i < len(s.todos); i += 1 {
        if i != index {
            kept = append(kept, clone(s.todos[i]))
        }
    }
    s.todos = kept
}

fn (s *Store) file(path str) !str {
    return path
}

fn (s *Store) tagged(tag str) !map[str]i64 {
    return map[str]i64{tag: 1}
}

fn (s *Store) break_it() !void {
    return error.Broken
}

fn request(method str, target str, content_type str, body str) http.Request {
    return http.Request{
        method: method,
        target: target,
        headers: []http.Header{http.Header{name: "content-type", value: content_type}},
        body: body,
        path_values: []url.Param{},
    }
}

fn send(todos Todos, method str, target str, body str) !str {
    response := todos_serve(todos, request(method, target, "application/json; charset=utf-8", body))?
    return "${response.status()} ${response.body()}"
}

test "requests become calls" {
    var todos Todos = &Store{todos: []Todo{}}
    assert send(todos, "GET", "/todos?limit=5", "")? == "200 []"
    assert send(todos, "POST", "/todos", "{\"title\":\"a\",\"tags\":[\"x\"]}")? == "200 {\"id\":1,\"title\":\"a\",\"tags\":[\"x\"],\"done\":false}"
    assert send(todos, "POST", "/todos", "{\"title\":\"a\",\"tags\":[]}")? == "409 {\"error\":\"Taken\"}"
    assert send(todos, "GET", "/todos/9", "")? == "404 {\"error\":\"NotFound\"}"
    assert send(todos, "DELETE", "/todos/1", "")? == "204 "
    assert send(todos, "GET", "/files/a/b%20c", "")? == "200 \"a/b c\""
    assert send(todos, "GET", "/other", "")? == "404 "
    assert send(todos, "POST", "/todos/1", "")? == "405 "
}

test "wrong input is the fault of the client" {
    var todos Todos = &Store{todos: []Todo{}}
    assert send(todos, "GET", "/todos", "")? == "400 {\"error\":\"invalid input: limit\"}"
    assert send(todos, "GET", "/todos?limit=99999999999", "")? == "400 {\"error\":\"invalid input: limit\"}"
    assert send(todos, "GET", "/todos?limit=1&done=yes", "")? == "400 {\"error\":\"invalid input: done\"}"
    assert send(todos, "GET", "/todos?limit=%", "")? == "400 {\"error\":\"invalid query\"}"
    assert send(todos, "GET", "/todos/x", "")? == "400 {\"error\":\"invalid input: id\"}"
    assert send(todos, "POST", "/todos", "{")? == "400 {\"error\":\"invalid body: error.InvalidJSON\"}"
    assert send(todos, "POST", "/todos", "{\"title\":\"a\"}")? == "400 {\"error\":\"invalid body: error.NotFound\"}"
    form := todos_serve(todos, request("POST", "/todos", "text/plain", "{\"title\":\"a\",\"tags\":[]}"))?
    assert form.status() == 415
}

test "an undeclared error is not shown to the client" {
    var todos Todos = &Store{todos: []Todo{}}
    send(todos, "POST", "/break", "") or |err| {
        assert err == error.Broken
        return
    }
    assert false
}

fn serve(server http.Server, count i32) !str {
    var todos Todos = &Store{todos: []Todo{}}
    for i := 0; i < count; i += 1 {
        connection := server.accept()?
        connection.serve(fn(req http.Request) !http.Response {
            return todos_serve(todos, req)
        }) or |err| {
            if err != error.Broken {
                return err
            }
        }
    }
    return "served"
}

error Wrong

fn check(ok bool) !void {
    if !ok {
        return error.Wrong
    }
}

fn create_error(todos Todos) str {
    todos.create(Draft{title: "one & two", tags: []str{}}) or |err| {
        return to_str(err)
    }
    return "ok"
}

fn find_error(todos Todos) str {
    todos.find(7) or |err| {
        return to_str(err)
    }
    return "ok"
}

// The caller sees an interface, and not that the calls go over HTTP.
fn use_service() !str needs { Todos } {
    first := Todos.create(Draft{title: "one & two", tags: []str{"a", "b"}})?
    Todos.create(Draft{title: "é?", tags: []str{}})?
    check(first.id == 1 && len(first.tags) == 2)?
    check(create_error(Todos) == "error.Taken")?
    check(find_error(Todos) == "error.NotFound")?
    check(Todos.find(2)?.title == "é?")?
    yes := true
    check(len(Todos.list(&yes, 10)?) == 1)?
    check(len(Todos.list(nil, 10)?) == 2)?
    note := "x=1&y"
    renamed := Todos.rename(1, "a/b ?", &note)?
    check(renamed.title == "a/b ?" && renamed.tags[0] == note)?
    check(Todos.file("dir/a b")? == "dir/a b")?
    check(Todos.tagged("50%/é")?["50%/é"]? == 1)?
    Todos.remove(1)?
    check(len(Todos.list(nil, 10)?) == 1)?
    Todos.break_it() or |err| {
        check(err == http.UnexpectedStatus)?
        return "used"
    }
    return "not broken"
}

fn call_service(client http.Client) !str {
    provide { Todos = todos_client(client) } {
        return use_service()
    }
}

fn run() !str {
    server := http.listen(net.Addr{host: "127.0.0.1", port: 0}, http.default_limits())?
    client := http.client("http://127.0.0.1:${server.addr()?.port}/")?.with_header("authorization", "Bearer x")?
    results := taskgroup []!str {
        spawn serve(server, 13)
        spawn call_service(client)
    }
    server.close()?
    results[0]?
    return results[1]?
}

test "the client calls the server" needs { net.Connect, net.Listen } {
    assert run()? == "used"
}

test "a client refuses input that names another path" needs { net.Connect } {
    api := todos_client(http.client("http://127.0.0.1:1")?)
    api.tagged("..") or |err| {
        assert err == http.InvalidArgument
        return
    }
    assert false
}

fn main() !i32 needs { net.Connect, net.Listen } {
    print(run()? + "\n")
    return 0
}
