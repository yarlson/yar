package main

import "std/http"
import "std/net"
import "std/strings"

error Unexpected

// Sends one raw reply to one client and returns the request that it received.
fn reply_once(listener net.Listener, reply str) !str {
    conn := listener.accept()?
    received := ""
    for strings.index(received, "\r\n\r\n") < 0 {
        chunk := conn.read(4096)?
        if len(chunk) == 0 {
            break
        }
        received += chunk
    }
    sent := 0
    for sent < len(reply) {
        sent += conn.write(reply[sent:])?
    }
    conn.close()?
    return received
}

// Closes the listener at the end, so that a failed connection also ends the server.
fn send(listener net.Listener, method str) !str {
    result := exchange(listener.addr()?.port, method) or |err| {
        listener.close()?
        return err
    }
    listener.close()?
    return result
}

fn exchange(port i32, method str) !str {
    request := http.client_request(method, "http://127.0.0.1:${port}/a?b=c#d", "")?
    response := http.send(request, http.limits(1024, 20, 2000, 2000)?)?
    return "${response.status()} ${response.body()}"
}

// Returns the status and body, or the error, that the client reports.
fn outcome(method str, reply str) !str {
    listener := net.Listen.listen_stream("127.0.0.1", 0)?
    results := taskgroup []!str {
        spawn reply_once(listener, reply)
        spawn send(listener, method)
    }
    return results[1] or |err| {
        return to_str(err)
    }
}

fn expect(method str, reply str, want str) !void {
    got := outcome(method, reply)?
    if got != want {
        print("${reply}\ngot ${got}, want ${want}\n")
        return error.Unexpected
    }
}

fn expect_invalid(url str, want error) !void {
    http.client_request("GET", url, "") or |err| {
        if err == want {
            return
        }
        print("${url}: ${err}\n")
        return error.Unexpected
    }
    print("${url} was accepted\n")
    return error.Unexpected
}

fn replies() !void {
    ok := "HTTP/1.1 200 OK\r\n"
    expect("GET", ok + "Content-Length: 5\r\n\r\nhello", "200 hello")?
    expect("GET", ok + "Content-Length: 5\r\n\r\nhello, and more", "200 hello")?
    expect("GET", ok + "\r\nuntil the end", "200 until the end")?
    expect("GET", ok + "Transfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n1;a=b\r\n!\r\n0\r\nX: y\r\n\r\n", "200 hi!")?
    expect("GET", "HTTP/1.0 404 \r\n\r\ngone", "404 gone")?
    expect("GET", "HTTP/1.1 500\r\n\r\n", "500 ")?
    expect("GET", "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early\r\nA: b\r\n\r\n" + ok + "\r\nlast", "200 last")?
    expect("HEAD", ok + "Content-Length: 500\r\n\r\n", "200 ")?
    expect("GET", "HTTP/1.1 204 No Content\r\n\r\n", "204 ")?
    expect("GET", ok + "Content-Length: 20\r\n\r\n12345678901234567890", "200 12345678901234567890")?

    expect("GET", ok + "Content-Length: 21\r\n\r\n", "error.BodyTooLarge")?
    expect("GET", ok + "\r\n123456789012345678901", "error.BodyTooLarge")?
    expect("GET", ok + "Content-Length: 5\r\n\r\nhel", "error.InvalidResponse")?
    expect("GET", ok + "Content-Length: 1\r\nContent-Length: 1\r\n\r\n1", "error.InvalidResponse")?
    expect("GET", ok + "Content-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", "error.InvalidResponse")?
    expect("GET", ok + "Transfer-Encoding: gzip\r\n\r\n", "error.UnsupportedTransferEncoding")?
    expect("GET", ok + "A: ${strings.repeat("a", 1100)}\r\n\r\n", "error.HeaderTooLarge")?
    expect("GET", ok + "A : b\r\n\r\n", "error.InvalidResponse")?
    expect("GET", "HTTP/2.0 200 OK\r\n\r\n", "error.HTTPVersionNotSupported")?
    expect("GET", "HTTP/1.1 099 Low\r\n\r\n", "error.InvalidResponse")?
    expect("GET", "HTTP/1.1 101 Switch\r\n\r\n", "error.InvalidResponse")?
    expect("GET", "SSH-2.0-OpenSSH\r\n\r\n", "error.InvalidResponse")?
    expect("GET", "", "error.InvalidResponse")?
}

fn refuse_tls(listener net.Listener) !str {
    conn := listener.accept()?
    conn.read(4096)?
    conn.write("HTTP/1.1 400 Bad Request\r\n\r\n")?
    conn.close()?
    return ""
}

fn get_secure(listener net.Listener) !str {
    http.get("https://localhost:${listener.addr()?.port}/") or |err| {
        listener.close()?
        return to_str(err)
    }
    return "accepted"
}

fn requests() !void {
    expect_invalid("ftp://localhost/", http.UnsupportedScheme)?
    expect_invalid("localhost/", http.InvalidArgument)?
    expect_invalid("http:///a", http.InvalidArgument)?
    expect_invalid("http://a:70000/", http.InvalidArgument)?
    expect_invalid("http://user@a/", http.InvalidArgument)?
    expect_invalid("http://a/b c", http.InvalidArgument)?
    expect_invalid("http://a/\r\nx: y", http.InvalidArgument)?

    listener := net.Listen.listen_stream("127.0.0.1", 0)?
    port := listener.addr()?.port
    results := taskgroup []!str {
        spawn reply_once(listener, "HTTP/1.1 200 OK\r\n\r\n")
        spawn send(listener, "POST")
    }
    results[1]?
    if results[0]? != "POST /a?b=c HTTP/1.1\r\nhost: 127.0.0.1:${port}\r\nconnection: close\r\ncontent-length: 0\r\n\r\n" {
        return error.Unexpected
    }
    plain := net.Listen.listen_stream("127.0.0.1", 0)?
    refused := taskgroup []!str {
        spawn refuse_tls(plain)
        spawn get_secure(plain)
    }
    if refused[1]? != "error.TLSFailure" {
        return error.Unexpected
    }
    http.get("http://127.0.0.1:${port}/") or |err| {
        if err == net.ConnectionRefused {
            return
        }
        return err
    }
    return error.Unexpected
}

fn serve_echo(server http.Server) !str {
    connection := server.accept()?
    connection.serve(fn(request http.Request) !http.Response {
        kind := request.header("content-type")?
        return http.text(201, "${request.method} ${request.target} ${kind} ${request.body}")
    })?
    return ""
}

fn post(server http.Server) !str {
    port := server.addr()?.port
    response := http.post("http://localhost:${port}", "text/plain", "hello") or |err| {
        server.close()?
        return err
    }
    if response.header("Content-Type")? != "text/plain; charset=utf-8" {
        return error.Unexpected
    }
    return "${response.status()} ${response.body()}"
}

fn main() !i32 needs { net.Connect, net.Listen } {
    replies()?
    requests()?

    server := http.listen(net.Addr{host: "localhost", port: 0}, http.default_limits())?
    results := taskgroup []!str {
        spawn serve_echo(server)
        spawn post(server)
    }
    server.close()?
    results[0]?
    if results[1]? != "201 POST / text/plain hello" {
        return 1
    }
    print("http client ok\n")
    return 0
}
