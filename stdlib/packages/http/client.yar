package http

import "std/net"
import "std/strings"

pub error UnsupportedScheme

pub struct ClientRequest {
    secure bool
    host str
    port i32
    authority str
    method str
    target str
    headers []Header
    body str
}

struct ResponseHead {
    status i32
    headers []Header
    chunked bool
    // Empty when the response has no such field.
    content_length str
}

pub fn get(url str) !Response needs { net.Connect } {
    request := client_request("GET", url, "")?
    return send(request, default_limits())
}

pub fn post(url str, content_type str, body str) !Response needs { net.Connect } {
    request := client_request("POST", url, body)?
    request = request.with_header("content-type", content_type)?
    return send(request, default_limits())
}

pub fn client_request(method str, url str, body str) !ClientRequest {
    if !valid_token(method) {
        return error.InvalidArgument
    }
    if method == "CONNECT" {
        return error.UnsupportedMethod
    }
    location := url
    fragment := strings.index(location, "#")
    if fragment >= 0 {
        location = location[0:fragment]
    }
    separator := strings.index(location, "://")
    if separator <= 0 || !valid_scheme(location[0:separator]) {
        return error.InvalidArgument
    }
    scheme := strings.to_lower(location[0:separator])
    if scheme != "http" && scheme != "https" {
        return error.UnsupportedScheme
    }
    authority := parse_absolute_target(location) or |err| {
        return error.InvalidArgument
    }
    host := authority
    port_text := ""
    bracket := strings.index(authority, "]")
    if bracket >= 0 {
        host = authority[1:bracket]
        port_text = authority[bracket + 1:]
    } else {
        colon := strings.index(authority, ":")
        if colon >= 0 {
            host = authority[0:colon]
            port_text = authority[colon:]
        }
    }
    port := 80
    if scheme == "https" {
        port = 443
    }
    if len(port_text) > 1 {
        port = parse_decimal_length(port_text[1:], 65535) or |err| {
            return error.InvalidArgument
        }
    }
    if len(host) == 0 || port == 0 {
        return error.InvalidArgument
    }
    return ClientRequest{
        secure: scheme == "https",
        host: host,
        port: port,
        authority: authority,
        method: method,
        target: absolute_target_path(location),
        headers: []Header{},
        body: body,
    }
}

pub fn (move r ClientRequest) with_header(name str, value str) !ClientRequest {
    normalized := strings.to_lower(name)
    if !valid_field_name(name) || !valid_field_value(value) ||
        reserved_response_field(normalized) || normalized == "host" || normalized == "expect" {
        return error.InvalidArgument
    }
    headers := []Header{}
    for i := 0; i < len(r.headers); i += 1 {
        if r.headers[i].name != normalized {
            headers = append(headers, r.headers[i])
        }
    }
    r.headers = append(headers, Header{name: normalized, value: value})
    return r
}

pub fn send(r ClientRequest, limits Limits) !Response needs { net.Connect } {
    conn := net.Connect.connect_stream_within(r.host, r.port, limits.write_timeout_millis)?
    if r.secure {
        conn = secure(conn, r.host, limits) or |err| {
            close_quiet(conn)
            return err
        }
    }
    response := exchange(conn, r, limits) or |err| {
        close_quiet(conn)
        if err == error.BadRequest || err == error.URITooLong {
            return error.InvalidResponse
        }
        return err
    }
    close_quiet(conn)
    return response
}

fn secure(conn net.Conn, host str, limits Limits) !net.Conn {
    conn.set_write_deadline_after(limits.write_timeout_millis)?
    conn.set_read_deadline_after(limits.write_timeout_millis)?
    return conn.start_tls(host)
}

fn exchange(conn net.Conn, request ClientRequest, limits Limits) !Response {
    conn.set_write_deadline_after(limits.write_timeout_millis)?
    write_request(conn, request) or |write_error| {
        // A server can refuse a request, such as one with a large body, before
        // it reads all of it.
        conn.set_read_deadline_after(limits.read_timeout_millis)?
        return read_response(conn, request.method, limits) or |err| {
            return write_error
        }
    }
    conn.set_read_deadline_after(limits.read_timeout_millis)?
    return read_response(conn, request.method, limits)
}

fn write_request(conn net.Conn, request ClientRequest) !void {
    builder := sb_new()
    sb_write(builder, request.method + " " + request.target + " HTTP/1.1\r\n")
    sb_write(builder, "host: " + request.authority + "\r\nconnection: close\r\n")
    method := request.method
    if len(request.body) > 0 || method == "POST" || method == "PUT" || method == "PATCH" {
        sb_write(builder, "content-length: " + to_str(len(request.body)) + "\r\n")
    }
    for i := 0; i < len(request.headers); i += 1 {
        sb_write(builder, request.headers[i].name + ": " + request.headers[i].value + "\r\n")
    }
    sb_write(builder, "\r\n")
    sb_write(builder, request.body)
    write_all(conn, sb_finish(builder))?
    return
}

fn read_response(conn net.Conn, method str, limits Limits) !Response {
    buffered := ""
    for interim := 0; interim < 16; interim += 1 {
        read := read_head(conn, buffered, limits.max_head_bytes)?
        head := parse_response_head(read.head)?
        if head.status == 101 {
            return error.BadRequest
        }
        if head.status < 200 {
            buffered = read.rest
            continue
        }
        body := ""
        if method != "HEAD" && !status_forbids_body(head.status) {
            body = read_response_body(conn, read.rest, head, limits)?
        }
        return Response{status: head.status, headers: head.headers, body: body}
    }
    return error.BadRequest
}

fn parse_response_head(head str) !ResponseHead {
    lines := strings.split(head[0:len(head) - 4], "\r\n")
    status_line := lines[0]
    if len(status_line) < 12 || !valid_http_version(status_line[0:8]) || status_line[8] != ' ' {
        return error.BadRequest
    }
    version := status_line[0:8]
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return error.HTTPVersionNotSupported
    }
    if len(status_line) > 12 && (status_line[12] != ' ' || !valid_field_value(status_line[12:])) {
        return error.BadRequest
    }
    status := parse_decimal_length(status_line[9:12], 599) or |err| {
        return error.BadRequest
    }
    if status < 100 {
        return error.BadRequest
    }

    headers := []Header{}
    content_length := ""
    has_length := false
    chunked := false
    for i := 1; i < len(lines); i += 1 {
        header := parse_header_line(lines[i])?
        if header.name == "content-length" {
            if has_length || len(header.value) == 0 {
                return error.BadRequest
            }
            has_length = true
            content_length = header.value
        }
        if header.name == "transfer-encoding" {
            if chunked || strings.to_lower(header.value) != "chunked" {
                return error.UnsupportedTransferEncoding
            }
            chunked = true
        }
        headers = append(headers, header)
    }
    if chunked && has_length {
        return error.BadRequest
    }
    return ResponseHead{
        status: status,
        headers: headers,
        chunked: chunked,
        content_length: content_length,
    }
}

fn read_response_body(conn net.Conn, buffered str, head ResponseHead, limits Limits) !str {
    if head.chunked {
        return read_chunked_body(conn, buffered, limits)
    }
    if len(head.content_length) > 0 {
        size := parse_decimal_length(head.content_length, limits.max_body_bytes)?
        exact := read_exact(conn, buffered, size)?
        return exact.value
    }

    // Without a length, the body ends when the server closes the connection.
    parts := []str{buffered}
    total := len(buffered)
    for total <= limits.max_body_bytes {
        chunk := conn.read(65536)?
        if len(chunk) == 0 {
            return join_parts(parts)
        }
        total += len(chunk)
        parts = append(parts, chunk)
    }
    return error.BodyTooLarge
}
