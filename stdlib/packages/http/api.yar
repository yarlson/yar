package http

import "std/json"
import "std/net"
import "std/strings"
import "std/url"

pub error UnexpectedStatus
pub error UnsupportedMediaType

// Call is a request that was matched with the endpoints of an API. The code from
// @derive(http) uses it.
pub struct Call {
    index i32
    request Request
    query url.Query
    response Response
}

// Client sends requests to one server. It has only plain values and a channel, so
// that a service that uses it can cross into a task.
pub struct Client {
    base str
    // One "name: value\n" for each header.
    headers str
    limits Limits
    network chan[net.Connect]
}

fn unrouted(req Request) !Response {
    return response(404, "")
}

// call matches a request with endpoints such as "GET /todos/{id}".
pub fn (req Request) call(endpoints []str) !Call {
    routes := []Route{}
    for i := 0; i < len(endpoints); i += 1 {
        space := strings.index(endpoints[i], " ")
        if space < 0 {
            return error.InvalidArgument
        }
        routes = append(routes, route(endpoints[i][:space], endpoints[i][space + 1:], unrouted)?)
    }
    choice := choose(routes, req)?
    routed := clone(req)
    routed.path_values = choice.values
    query := req.query() or |err| {
        return Call{index: -1, request: routed, query: url.parse_query("")?, response: failure(400, "invalid query")?}
    }
    return Call{index: choice.index, request: routed, query: query, response: choice.response}
}

// index is the position of the endpoint, or -1 when response has the answer.
pub fn (c Call) index() i32 {
    return c.index
}

pub fn (c Call) response() Response {
    return clone(c.response)
}

pub fn (c Call) path_str(name str) !str {
    return c.request.path_value(name)
}

pub fn (c Call) path_i32(name str) !i32 {
    return parse_i32(c.path_str(name)?)
}

pub fn (c Call) path_i64(name str) !i64 {
    return strings.parse_i64(c.path_str(name)?)
}

pub fn (c Call) has_query(name str) bool {
    return len(c.query.values(name)) > 0
}

pub fn (c Call) query_str(name str) !str {
    return c.query.get(name)
}

pub fn (c Call) query_i32(name str) !i32 {
    return parse_i32(c.query_str(name)?)
}

pub fn (c Call) query_i64(name str) !i64 {
    return strings.parse_i64(c.query_str(name)?)
}

pub fn (c Call) query_bool(name str) !bool {
    value := c.query_str(name)?
    if value == "true" {
        return true
    }
    if value == "false" {
        return false
    }
    return error.BadRequest
}

fn parse_i32(text str) !i32 {
    value := strings.parse_i64(text)?
    if value < -2147483648 || value > 2147483647 {
        return error.BadRequest
    }
    return i64_to_i32(value)
}

// json_body requires a JSON content type. A form on another site cannot send it
// without permission from the server.
pub fn (c Call) json_body() !json.Value {
    content_type := c.request.header("content-type") or |err| {
        return error.UnsupportedMediaType
    }
    semicolon := strings.index(content_type, ";")
    if semicolon >= 0 {
        content_type = content_type[:semicolon]
    }
    if strings.to_lower(strings.trim_right(content_type, " \t")) != "application/json" {
        return error.UnsupportedMediaType
    }
    return json.parse(c.request.body)
}

// failure is a response with the body {"error": message}.
pub fn failure(status i32, message str) !Response {
    members := []json.Member{json.Member{name: "error", value: json.Value.String(message)}}
    return json(status, json.encode(json.Value.Object(members))?)
}

pub fn bad_input(name str) !Response {
    return failure(400, "invalid input: " + name)
}

pub fn bad_body(err error) !Response {
    if err == error.UnsupportedMediaType {
        return failure(415, "the content-type must be application/json")
    }
    return failure(400, "invalid body: " + to_str(err))
}

// failure returns the message of a response from the failure function, or "".
pub fn (r Response) failure() str {
    return failure_message(r.body) or |err| {
        return ""
    }
}

fn failure_message(body str) !str {
    return json.as_str(json.get(json.parse(body)?, "error")?)
}

// client checks the base URL, such as "https://example.com/api".
// The client keeps the network that it was made with.
pub fn client(base str) !Client needs { net.Connect } {
    if strings.index(base, "?") >= 0 || strings.index(base, "#") >= 0 {
        return error.InvalidArgument
    }
    client_request("GET", base, "")?
    network := chan_new[net.Connect](1)
    chan_send(network, clone(net.Connect))?
    return Client{base: strings.trim_right(base, "/"), headers: "", limits: default_limits(), network: network}
}

// with_header adds a header to every request.
pub fn (move c Client) with_header(name str, value str) !Client {
    client_request("GET", c.base, "")?.with_header(name, value)?
    c.headers += name + ": " + value + "\n"
    return c
}

pub fn (move c Client) with_limits(limits Limits) Client {
    c.limits = limits
    return c
}

// call sends a request with a JSON body, or without a body when it is "".
pub fn (c Client) call(method str, target str, body str) !Response {
    request := client_request(method, c.base + target, body)?
    request = request.with_header("accept", "application/json")?
    if len(body) > 0 {
        request = request.with_header("content-type", "application/json")?
    }
    lines := strings.split(c.headers, "\n")
    for i := 0; i < len(lines) - 1; i += 1 {
        colon := strings.index(lines[i], ": ")
        request = request.with_header(lines[i][:colon], lines[i][colon + 2:])?
    }
    network := chan_recv(c.network)?
    mine := clone(network)
    chan_send(c.network, network)?
    provide { net.Connect = mine } {
        return send(request, c.limits)
    }
}

// path_segment encodes one value of a path. An empty value or a dot segment would
// name another path.
pub fn path_segment(value str) !str {
    if value == "" || value == "." || value == ".." {
        return error.InvalidArgument
    }
    return url.percent_encode(value)
}

// path_rest encodes the value of a {name...} parameter and keeps its slashes.
pub fn path_rest(value str) !str {
    parts := strings.split(value, "/")
    for i := 0; i < len(parts); i += 1 {
        if parts[i] != "" {
            parts[i] = path_segment(parts[i])?
        }
    }
    return strings.join(parts, "/")
}

pub fn with_query(target str, name str, value str) str {
    separator := "?"
    if strings.index(target, "?") >= 0 {
        separator = "&"
    }
    return target + separator + url.percent_encode(name) + "=" + url.percent_encode(value)
}

// call_error is the error for a failed response that the API does not declare.
pub fn call_error(r Response) error {
    if r.status == 400 || r.status == 415 {
        return error.BadRequest
    }
    return error.UnexpectedStatus
}
