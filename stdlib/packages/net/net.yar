package net

import "std/crypto"

pub error AddrInUse
pub error ConnectionRefused
pub error ConnectionReset
pub error IO
pub error InvalidArgument
pub error InvalidCertificate
pub error NotFound
pub error PermissionDenied
pub error TLSFailure
pub error Timeout
pub error UntrustedCertificate

pub struct Addr {
    pub host str
    pub port i32
}

pub struct Conn {
    handle i64
    secure bool
    session Session
}

pub struct Listener {
    handle i64
    identity chan[Identity]
}

fn listen(host str, port i32) !i64 {
    panic("net.listen intrinsic")
}

fn accept(listener i64) !i64 {
    panic("net.accept intrinsic")
}

fn listener_addr(listener i64) !Addr {
    panic("net.listener_addr intrinsic")
}

fn close_listener(listener i64) !void {
    panic("net.close_listener intrinsic")
}

fn connect(host str, port i32, timeout_millis i32) !i64 {
    panic("net.connect intrinsic")
}

fn read(conn i64, max_bytes i32) !str {
    panic("net.read intrinsic")
}

fn write(conn i64, data str) !i32 {
    panic("net.write intrinsic")
}

fn close(conn i64) !void {
    panic("net.close intrinsic")
}

fn shutdown_write(conn i64) !void {
    panic("net.shutdown_write intrinsic")
}

fn local_addr(conn i64) !Addr {
    panic("net.local_addr intrinsic")
}

fn remote_addr(conn i64) !Addr {
    panic("net.remote_addr intrinsic")
}

fn set_read_deadline(conn i64, millis i32) !void {
    panic("net.set_read_deadline intrinsic")
}

fn set_write_deadline(conn i64, millis i32) !void {
    panic("net.set_write_deadline intrinsic")
}

fn set_read_deadline_after(conn i64, millis i32) !void {
    panic("net.set_read_deadline_after intrinsic")
}

fn set_write_deadline_after(conn i64, millis i32) !void {
    panic("net.set_write_deadline_after intrinsic")
}

// Connect opens connections to other computers. `main` and tests that list it get
// the real one.
pub interface Connect {
    // resolve returns the first address of a host.
    resolve(host str, port i32) !Addr
    connect_stream(host str, port i32) !Conn
    connect_stream_within(host str, port i32, timeout_millis i32) !Conn
}

// Listen accepts connections from other computers. `main` and tests that list it
// get the real one.
pub interface Listen {
    // listen_stream takes a free port when the port is 0.
    listen_stream(host str, port i32) !Listener
}

struct SystemConnect {}

pub fn system_connect() Connect {
    return SystemConnect{}
}

fn (c SystemConnect) resolve(host str, port i32) !Addr {
    return resolve(host, port)
}

fn (c SystemConnect) connect_stream(host str, port i32) !Conn {
    return plain(connect(host, port, 0)?)
}

fn (c SystemConnect) connect_stream_within(host str, port i32, timeout_millis i32) !Conn {
    if timeout_millis < 1 {
        return error.InvalidArgument
    }
    return plain(connect(host, port, timeout_millis)?)
}

struct SystemListen {}

pub fn system_listen() Listen {
    return SystemListen{}
}

fn (l SystemListen) listen_stream(host str, port i32) !Listener {
    handle := listen(host, port)?
    identity := chan_new[Identity](1)
    chan_send(identity, Identity{enabled: false, key: crypto.PrivateKey.EC{curve: crypto.Curve.P256, secret: ""}, chain: []str{}})?
    return Listener{handle: handle, identity: identity}
}

fn resolve(host str, port i32) !Addr {
    panic("net.resolve intrinsic")
}

pub fn (l Listener) accept() !Conn {
    handle := accept(l.handle)?
    identity := chan_recv(l.identity) or |err| {
        close(handle)?
        return err
    }
    mine := clone(identity)
    chan_send(l.identity, identity)?
    if mine.enabled {
        return Conn{handle: handle, secure: true, session: new_session(mine)?}
    }
    return plain(handle)
}

// use_certificate makes the connections that accept returns from now on use TLS.
// The certificate chain and the private key are PEM text. The handshake runs in
// the first read or write. Call it again to replace the certificate.
pub fn (l Listener) use_certificate(certificate str, key str) !void {
    // Reports a closed listener.
    listener_addr(l.handle)?
    identity := read_identity(certificate, key)?
    chan_recv(l.identity)?
    chan_send(l.identity, identity)?
    return
}

pub fn (l Listener) addr() !Addr {
    return listener_addr(l.handle)
}

pub fn (l Listener) close() !void {
    close_listener(l.handle)?
    return
}

// start_tls returns an encrypted form of a connection from connect_stream. Use only
// that form from then on. The server must prove with its certificate that it is
// server_name. The read and write deadlines limit the handshake.
pub fn (c Conn) start_tls(server_name str) !Conn {
    if c.secure || len(server_name) == 0 {
        return error.InvalidArgument
    }
    return Conn{handle: c.handle, secure: true, session: client_handshake(c.handle, server_name)?}
}

fn plain(handle i64) Conn {
    return Conn{handle: handle, secure: false, session: Session{}}
}

pub fn (c Conn) read(max_bytes i32) !str {
    if c.secure {
        return read_secure(c.handle, c.session, max_bytes)
    }
    return read(c.handle, max_bytes)
}

pub fn (c Conn) write(data str) !i32 {
    if c.secure {
        return write_secure(c.handle, c.session, data)
    }
    return write(c.handle, data)
}

pub fn (c Conn) close() !void {
    if c.secure {
        say_goodbye(c.handle, c.session)
    }
    close(c.handle)?
    return
}

pub fn (c Conn) shutdown_write() !void {
    if c.secure {
        end_secure(c.handle, c.session)?
    }
    shutdown_write(c.handle)?
    return
}

pub fn (c Conn) local_addr() !Addr {
    return local_addr(c.handle)
}

pub fn (c Conn) remote_addr() !Addr {
    return remote_addr(c.handle)
}

pub fn (c Conn) set_read_deadline(millis i32) !void {
    set_read_deadline(c.handle, millis)?
    return
}

pub fn (c Conn) set_write_deadline(millis i32) !void {
    set_write_deadline(c.handle, millis)?
    return
}

pub fn (c Conn) set_read_deadline_after(millis i32) !void {
    set_read_deadline_after(c.handle, millis)?
    return
}

pub fn (c Conn) set_write_deadline_after(millis i32) !void {
    set_write_deadline_after(c.handle, millis)?
    return
}
