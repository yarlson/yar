package main

import "std/http"
import "std/net"
import "std/strings"
import "std/time"

// A public test certificate for localhost. Its issuer is in
// crates/yar-runtime/testdata/tls_test_ca.pem.
fn certificate() str {
    return "-----BEGIN CERTIFICATE-----\nMIIBZjCCAQygAwIBAgIUVFiUlKgcbSofukTaCL8NS8Bl4c8wCgYIKoZIzj0EAwIw\nFjEUMBIGA1UEAwwLWWFyIHRlc3QgQ0EwIBcNMjYxMjMwMDUwMTUzWhgPMjEyNjEy\nMDYwNTAxNTNaMBQxEjAQBgNVBAMMCWxvY2FsaG9zdDBZMBMGByqGSM49AgEGCCqG\nSM49AwEHA0IABL9WfWoLLDdyxxA8XKggOzhmL8CCnijK525RwZWQwlWpCJ+lincD\nM4im886Mvrgl5CK+8j3yNHjrlv7SnDGUlhKjODA2MBQGA1UdEQQNMAuCCWxvY2Fs\naG9zdDATBgNVHSUEDDAKBggrBgEFBQcDATAJBgNVHRMEAjAAMAoGCCqGSM49BAMC\nA0gAMEUCIG9OG9jf1irN4Ba6nCTtFLHjpgUdQHPqtiSNb5BE/Sh0AiEA+RxwvL4U\njPOSukpXNFdH9xYf/8JTBA0K14TQZV7WfOw=\n-----END CERTIFICATE-----\n"
}

fn key() str {
    return "-----BEGIN PRIVATE KEY-----\nMIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgYh7TAiZ+6954WMDl\nPAETFiOPcbODG7PZc1j0mV2LYK6hRANCAAS/Vn1qCyw3cscQPFyoIDs4Zi/Agp4o\nyuduUcGVkMJVqQifpYp3AzOIpvPOjL64JeQivvI98jR465b+0pwxlJYS\n-----END PRIVATE KEY-----\n"
}

fn listen() !http.Server {
    server := http.listen(net.Addr{host: "127.0.0.1", port: 0}, http.limits(1024, 200000, 2000, 2000)?)?
    server.use_certificate(certificate(), key()) or |err| {
        server.close()?
        return err
    }
    return server
}

fn echo(req http.Request) !http.Response {
    return http.text(200, "${req.method} ${req.target} ${req.body}")
}

fn serve(server http.Server, count i32) !str {
    for i := 0; i < count; i += 1 {
        connection := server.accept()?
        connection.serve(echo)?
    }
    return "served"
}

fn text_of(result !str) str {
    return result or |err| {
        return to_str(err)
    }
}

fn get(url str) !str {
    return http.get(url)?.body()
}

// Reads one line over a connection without TLS.
fn plain(port i32, message str) !str {
    conn := net.Connect.connect_stream("127.0.0.1", port)?
    conn.write(message)?
    conn.set_read_deadline(5000)?
    reply := conn.read(100)?
    conn.close()?
    if strings.has_prefix(reply, "HTTP") {
        return "answered"
    }
    return "refused"
}

// Without the test issuer in SSL_CERT_FILE, a client must not trust the server.
fn main() !i32 needs { net.Connect, net.Listen } {
    server := listen()?
    port := server.addr()?.port
    results := taskgroup []!str {
        spawn serve(server, 1)
        spawn get("https://localhost:${port}/")
    }
    server.close()?
    print("server ${text_of(results[0])}, client ${text_of(results[1])}\n")
    return 0
}

test "serves https" needs { net.Connect, net.Listen } {
    server := listen()?
    port := server.addr()?.port
    body := strings.repeat("0123456789", 15000)
    results := taskgroup []!str {
        spawn serve(server, 5)
        spawn get("https://localhost:${port}/a?b=c")
        spawn get("https://localhost:${port}/")
        spawn get("https://localhost:${port}/")
        spawn get("https://localhost:${port}/")
        spawn post("https://localhost:${port}/big", body)
    }
    server.close()?
    assert results[0]? == "served"
    assert results[1]? == "GET /a?b=c "
    assert results[4]? == "GET / "
    assert results[5]? == "POST /big " + body
}

fn post(url str, body str) !str {
    return http.post(url, "text/plain", body)?.body()
}

test "refuses a client without TLS" needs { net.Connect, net.Listen } {
    server := listen()?
    port := server.addr()?.port
    results := taskgroup []!str {
        spawn serve(server, 1)
        spawn plain(port, "GET / HTTP/1.1\r\nhost: localhost\r\n\r\n")
    }
    server.close()?
    assert text_of(results[0]) == "error.TLSFailure"
    assert text_of(results[1]) == "refused"
}

fn connect_silently(port i32, connected chan[i32], done chan[i32]) !str {
    conn := net.Connect.connect_stream("127.0.0.1", port)?
    chan_send(connected, 1)?
    chan_recv(done)?
    conn.close()?
    return "quiet"
}

fn get_after(connected chan[i32], url str) !str {
    chan_recv(connected)?
    return get(url)
}

fn serve_after_silent(server http.Server, done chan[i32]) !str {
    silent := server.accept()?
    other := server.accept()?
    other.serve(echo)?
    silent.serve(echo) or |err| {
        chan_send(done, 1)?
        return to_str(err)
    }
    return "served"
}

test "a silent client blocks neither accept nor the server for ever" needs { net.Connect, net.Listen } {
    server := listen()?
    port := server.addr()?.port
    connected := chan_new[i32](1)
    done := chan_new[i32](1)
    results := taskgroup []!str {
        spawn serve_after_silent(server, done)
        spawn connect_silently(port, connected, done)
        spawn get_after(connected, "https://localhost:${port}/")
    }
    server.close()?
    assert results[0]? == "error.Timeout"
    assert results[2]? == "GET / "
}

fn certificate_error(server http.Server, chain str, secret str) str {
    server.use_certificate(chain, secret) or |err| {
        return to_str(err)
    }
    return "ok"
}

test "a certificate can be replaced, and a bad one changes nothing" needs { net.Connect, net.Listen } {
    server := listen()?
    port := server.addr()?.port
    assert certificate_error(server, certificate(), certificate()) == "error.InvalidCertificate"
    assert certificate_error(server, "", key()) == "error.InvalidCertificate"
    assert certificate_error(server, certificate(), key()) == "ok"
    results := taskgroup []!str {
        spawn serve(server, 1)
        spawn get("https://localhost:${port}/")
    }
    assert results[1]? == "GET / "
    server.close()?
    assert certificate_error(server, certificate(), key()) == "error.Closed"
}

fn secure_listener() !net.Listener {
    listener := net.Listen.listen_stream("127.0.0.1", 0)?
    listener.use_certificate(certificate(), key())?
    return listener
}

fn read_to_end(conn net.Conn) !str {
    out := sb_new()
    for {
        part := conn.read(50000) or |err| {
            sb_discard(out)
            return err
        }
        if len(part) == 0 {
            break
        }
        sb_write(out, part)
    }
    return sb_finish(out)
}

fn write_everything(conn net.Conn, data str) !str {
    rest := data
    for len(rest) > 0 {
        written := conn.write(rest)?
        rest = rest[written:]
    }
    conn.shutdown_write()?
    return "written"
}

// Writes before it reads, and then reads and writes at the same time.
fn greet(listener net.Listener, data str) !str {
    conn := listener.accept()?
    conn.write("hello")?
    results := taskgroup []!str {
        spawn write_everything(conn, data)
        spawn read_to_end(conn)
    }
    conn.close()?
    results[0]?
    return results[1]
}

fn connect(port i32, name str) !net.Conn {
    conn := net.Connect.connect_stream("127.0.0.1", port)?
    return conn.start_tls(name) or |err| {
        conn.close()?
        return err
    }
}

fn answer(port i32, data str) !str {
    conn := connect(port, "localhost")?
    greeting := conn.read(5)?
    results := taskgroup []!str {
        spawn write_everything(conn, data)
        spawn read_to_end(conn)
    }
    conn.close()?
    results[0]?
    return greeting + results[1]?
}

test "both sides read and write at the same time" needs { net.Connect, net.Listen } {
    listener := secure_listener()?
    port := listener.addr()?.port
    data := strings.repeat("0123456789abcdef", 100000)
    results := taskgroup []!str {
        spawn greet(listener, data)
        spawn answer(port, data)
    }
    listener.close()?
    assert results[0]? == data
    assert results[1]? == "hello" + data
}

fn failed_greet(listener net.Listener) !str {
    conn := listener.accept()?
    conn.write("secret") or |err| {
        conn.close()?
        return to_str(err)
    }
    conn.close()?
    return "written"
}

fn connect_error(port i32, name str) !str {
    conn := connect(port, name) or |err| {
        return to_str(err)
    }
    conn.close()?
    return "connected"
}

test "a certificate for another name is refused" needs { net.Connect, net.Listen } {
    listener := secure_listener()?
    port := listener.addr()?.port
    names := []str{"example.com", "127.0.0.1"}
    for i := 0; i < 2; i += 1 {
        results := taskgroup []!str {
            spawn failed_greet(listener)
            spawn connect_error(port, names[i])
        }
        assert results[0]? == "error.TLSFailure"
        assert results[1]? == "error.UntrustedCertificate"
    }
    listener.close()?
}

// Gives the client the end of the server's handshake only after the client refused
// the certificate, and returns when the client ended its side without a reset.
fn delay_end(listener net.Listener, port i32) !str {
    client := listener.accept()?
    server := net.Connect.connect_stream("127.0.0.1", port)?
    server.write(client.read(65536)?)?
    time.Clock.sleep(time.milliseconds(500)?)?
    flight := server.read(65536)?
    client.write(flight[:len(flight) - 10])?
    time.Clock.sleep(time.milliseconds(200)?)?
    client.write(flight[len(flight) - 10:])?
    // The reset of a closed client arrives during this sleep.
    time.Clock.sleep(time.milliseconds(100)?)?
    ending := drain(client) or |err| {
        client.close()?
        server.close()?
        return to_str(err)
    }
    client.close()?
    server.close()?
    return ending
}

fn drain(conn net.Conn) !str {
    for len(conn.read(65536)?) > 0 {
    }
    return "ended"
}

test "a refused server learns the reason while it still sends" needs { net.Connect, net.Listen, time.Clock } {
    listener := secure_listener()?
    proxy := net.Listen.listen_stream("127.0.0.1", 0)?
    port := listener.addr()?.port
    proxy_port := proxy.addr()?.port
    results := taskgroup []!str {
        spawn failed_greet(listener)
        spawn delay_end(proxy, port)
        spawn connect_error(proxy_port, "example.com")
    }
    proxy.close()?
    listener.close()?
    assert results[1]? == "ended"
    assert results[2]? == "error.UntrustedCertificate"
}

fn forward(from net.Conn, to net.Conn) !str {
    for {
        part := from.read(65536)?
        if len(part) == 0 {
            break
        }
        to.write(part)?
    }
    return "done"
}

// Waits for the client to have the data, and then cuts both connections.
fn cut(client net.Conn, server net.Conn, arrived chan[bool], done chan[bool]) !str {
    chan_recv(arrived)?
    client.close()?
    server.close()?
    chan_send(done, true)?
    return "cut"
}

fn relay(listener net.Listener, port i32, arrived chan[bool], done chan[bool]) !str {
    client := listener.accept()?
    server := net.Connect.connect_stream("127.0.0.1", port)?
    results := taskgroup []!str {
        spawn cut(client, server, arrived, done)
        spawn forward(client, server)
        spawn forward(server, client)
    }
    return results[0]
}

fn half(port i32, arrived chan[bool]) !str {
    conn := connect(port, "localhost")?
    conn.set_read_deadline(5000)?
    out := conn.read(100)?
    chan_send(arrived, true)?
    end := conn.read(100) or |err| {
        conn.close()?
        return out + " " + to_str(err)
    }
    conn.close()?
    return out + end
}

fn send_half(listener net.Listener, done chan[bool]) !str {
    conn := listener.accept()?
    conn.write("half")?
    chan_recv(done)?
    conn.close()?
    return "sent"
}

test "data without the end marker is not complete" needs { net.Connect, net.Listen } {
    listener := secure_listener()?
    middle := net.Listen.listen_stream("127.0.0.1", 0)?
    server_port := listener.addr()?.port
    middle_port := middle.addr()?.port
    arrived := chan_new[bool](1)
    done := chan_new[bool](1)
    results := taskgroup []!str {
        spawn send_half(listener, done)
        spawn relay(middle, server_port, arrived, done)
        spawn half(middle_port, arrived)
    }
    listener.close()?
    middle.close()?
    assert results[1]? == "cut"
    assert results[2]? == "half error.ConnectionReset"
}
