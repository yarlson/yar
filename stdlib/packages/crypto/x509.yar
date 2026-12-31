package crypto

// Certificates from RFC 5280.

pub error UntrustedCertificate

pub enum PublicKey {
    EC {
        curve Curve
        point str
    }
    RSA { key RSAKey }
    // A key of another kind. No signature is valid for it.
    Unsupported
}

pub enum PrivateKey {
    EC {
        curve Curve
        secret str
    }
    RSA { key RSAKey }
}

// Names are the entries of a name list that this package compares.
struct Names {
    dns []str
    ip []str
}

pub struct Certificate {
    pub der str
    signed str
    algorithm str
    signature str
    issuer str
    subject str
    not_before i64
    not_after i64
    pub key PublicKey
    names Names
    authority bool
    // -1 when there is no limit.
    path_length i32
    can_sign_certificates bool
    can_sign_data bool
    serves bool
    // Constraints for the names in the certificates below this one.
    has_permitted_dns bool
    has_permitted_ip bool
    permitted Names
    excluded Names
    has_unknown_critical bool
}

pub fn certificates_from_pem(text str) ![]Certificate {
    out := []Certificate{}
    blocks := pem_blocks(text)?
    for i := 0; i < len(blocks); i += 1 {
        if blocks[i].label == "CERTIFICATE" {
            out = append(out, certificate_from_der(blocks[i].data)?)
        }
    }
    return out
}

pub fn certificate_from_der(der str) !Certificate {
    outer := der_reader(der)
    body := read_inside(&outer, 0x30)?
    if !outer.done() {
        return error.InvalidCertificate
    }
    signed := read_tag(&body, 0x30)?
    algorithm := read_content(&body, 0x30)?
    signature := read_bits(&body)?
    if !body.done() {
        return error.InvalidCertificate
    }

    r := Reader{data: der, at: signed.start, end: signed.end}
    version := read_inside(&r, 0xa0)?
    if read_content(&version, 0x02)? != chr(2) {
        return error.InvalidCertificate
    }
    // The serial number.
    read_content(&r, 0x02)?
    if read_content(&r, 0x30)? != algorithm {
        return error.InvalidCertificate
    }
    issuer := read_content(&r, 0x30)?
    validity := read_inside(&r, 0x30)?
    not_before := certificate_time(read_any(&validity)?, der)?
    not_after := certificate_time(read_any(&validity)?, der)?
    subject := read_content(&r, 0x30)?
    key := public_key(read_inside(&r, 0x30)?)?
    out := Certificate{
        der: der,
        signed: der[signed.from:signed.end],
        algorithm: algorithm,
        signature: signature,
        issuer: issuer,
        subject: subject,
        not_before: not_before,
        not_after: not_after,
        key: key,
        names: Names{},
        authority: false,
        path_length: -1,
        can_sign_certificates: true,
        can_sign_data: true,
        serves: true,
        has_permitted_dns: false,
        has_permitted_ip: false,
        permitted: Names{},
        excluded: Names{},
        has_unknown_critical: false,
    }
    // Unique identifiers, which are obsolete.
    for r.next_is(0x81) || r.next_is(0x82) {
        read_any(&r)?
    }
    if r.done() {
        return out
    }
    explicit := read_inside(&r, 0xa3)?
    list := read_inside(&explicit, 0x30)?
    if !explicit.done() || !r.done() {
        return error.InvalidCertificate
    }
    seen := []str{}
    for !list.done() {
        extension := read_inside(&list, 0x30)?
        id := read_content(&extension, 0x06)?
        for i := 0; i < len(seen); i += 1 {
            if seen[i] == id {
                return error.InvalidCertificate
            }
        }
        seen = append(seen, id)
        critical := false
        if extension.next_is(0x01) {
            critical = read_content(&extension, 0x01)? == chr(255)
        }
        value := der_reader(read_content(&extension, 0x04)?)
        out = read_extension(out, id, critical, value)?
    }
    return out
}

fn read_extension(move out Certificate, id str, critical bool, value Reader) !Certificate {
    if len(id) != 3 || id[0] != 0x55 || id[1] != 0x1d {
        out.has_unknown_critical = out.has_unknown_critical || critical
        return out
    }
    kind := id[2]
    if kind == 15 {
        usage := read_content(&value, 0x03)?
        if len(usage) < 2 {
            return error.InvalidCertificate
        }
        out.can_sign_data = usage[1] & 0x80 != 0
        out.can_sign_certificates = usage[1] & 0x04 != 0
    } else if kind == 17 {
        out.names = general_names(read_inside(&value, 0x30)?, false)?
    } else if kind == 19 {
        basic := read_inside(&value, 0x30)?
        if basic.next_is(0x01) {
            out.authority = read_content(&basic, 0x01)? == chr(255)
        }
        if basic.next_is(0x02) {
            limit := read_content(&basic, 0x02)?
            // A larger limit does not matter, because a path is short.
            if len(limit) == 1 && limit[0] < 128 {
                out.path_length = limit[0]
            }
        }
    } else if kind == 30 {
        constraints := read_inside(&value, 0x30)?
        for !constraints.done() {
            part := read_any(&constraints)?
            names := general_names(Reader{data: constraints.data, at: part.start, end: part.end}, true)?
            if part.tag == 0xa0 {
                out.has_permitted_dns = len(names.dns) > 0
                out.has_permitted_ip = len(names.ip) > 0
                out.permitted = names
            } else {
                out.excluded = names
            }
        }
    } else if kind == 37 {
        uses := read_inside(&value, 0x30)?
        out.serves = false
        for !uses.done() {
            use := read_content(&uses, 0x06)?
            // serverAuth or anyExtendedKeyUsage.
            if use == from_hex("2b06010505070301") || use == from_hex("551d2500") {
                out.serves = true
            }
        }
    } else {
        out.has_unknown_critical = out.has_unknown_critical || critical
    }
    return out
}

// general_names reads the DNS names and IP addresses of a list. In name
// constraints, each entry has one more level.
fn general_names(list Reader, constraints bool) !Names {
    dns := []str{}
    ip := []str{}
    for !list.done() {
        entry := list
        if constraints {
            entry = read_inside(&list, 0x30)?
        }
        element := read_any(&entry)?
        if !constraints {
            list.at = entry.at
        }
        text := list.data[element.start:element.end]
        if element.tag == 0x82 {
            dns = append(dns, lower(text))
        }
        if element.tag == 0x87 {
            ip = append(ip, text)
        }
    }
    return Names{dns: dns, ip: ip}
}

fn lower(text str) str {
    out := sb_new()
    for i := 0; i < len(text); i += 1 {
        c := text[i]
        if c >= 'A' && c <= 'Z' {
            c += 32
        }
        sb_write(out, chr(c))
    }
    return sb_finish(out)
}

// certificate_time returns seconds since 1970.
fn certificate_time(element Element, der str) !i64 {
    text := der[element.start:element.end]
    if element.tag == 0x17 && len(text) == 13 {
        // Two digits of the year are from 1950 to 2049.
        if text[0] >= '5' {
            text = "19" + text
        } else {
            text = "20" + text
        }
    } else if element.tag != 0x18 {
        return error.InvalidCertificate
    }
    if len(text) != 15 || text[14] != 'Z' {
        return error.InvalidCertificate
    }
    for i := 0; i < 14; i += 1 {
        if text[i] < '0' || text[i] > '9' {
            return error.InvalidCertificate
        }
    }
    year := two_digits(text, 0) * 100 + two_digits(text, 2)
    month := two_digits(text, 4)
    day := two_digits(text, 6)
    hour := two_digits(text, 8)
    minute := two_digits(text, 10)
    second := two_digits(text, 12)
    if month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 || minute > 59 || second > 59 {
        return error.InvalidCertificate
    }
    // Years that start in March have the leap day at the end.
    if month < 3 {
        year -= 1
        month += 12
    }
    days := 365 * year + year / 4 - year / 100 + year / 400 + (153 * (month - 3) + 2) / 5 + day - 719469
    return i32_to_i64(days) * 86400 + i32_to_i64(hour * 3600 + minute * 60 + second)
}

fn two_digits(text str, at i32) i32 {
    return (text[at] - '0') * 10 + text[at + 1] - '0'
}

fn public_key(info Reader) !PublicKey {
    algorithm := read_inside(&info, 0x30)?
    id := read_content(&algorithm, 0x06)?
    bits := read_bits(&info)?
    if id == from_hex("2a8648ce3d0201") {
        curve := read_content(&algorithm, 0x06)?
        if curve == from_hex("2a8648ce3d030107") && len(bits) == 65 {
            return PublicKey.EC{curve: Curve.P256, point: bits}
        }
        if curve == from_hex("2b81040022") && len(bits) == 97 {
            return PublicKey.EC{curve: Curve.P384, point: bits}
        }
        return PublicKey.Unsupported
    }
    if id == from_hex("2a864886f70d010101") {
        outer := der_reader(bits)
        numbers := read_inside(&outer, 0x30)?
        modulus := read_positive(&numbers)?
        exponent := read_positive(&numbers)?
        key := rsa_key(modulus, exponent) or |err| {
            return PublicKey.Unsupported
        }
        return PublicKey.RSA{key: key}
    }
    return PublicKey.Unsupported
}

pub fn private_key_from_pem(text str) !PrivateKey {
    blocks := pem_blocks(text)?
    for i := 0; i < len(blocks); i += 1 {
        outer := der_reader(blocks[i].data)
        if blocks[i].label == "PRIVATE KEY" {
            r := read_inside(&outer, 0x30)?
            read_content(&r, 0x02)?
            algorithm := read_inside(&r, 0x30)?
            id := read_content(&algorithm, 0x06)?
            inner := der_reader(read_content(&r, 0x04)?)
            if id == from_hex("2a864886f70d010101") {
                return rsa_private_key(inner)
            }
            if id == from_hex("2a8648ce3d0201") {
                return ec_private_key(inner, read_content(&algorithm, 0x06)?)
            }
        }
        if blocks[i].label == "RSA PRIVATE KEY" {
            return rsa_private_key(outer)
        }
        if blocks[i].label == "EC PRIVATE KEY" {
            return ec_private_key(outer, "")
        }
    }
    return error.InvalidKey
}

fn rsa_private_key(outer Reader) !PrivateKey {
    r := read_inside(&outer, 0x30)?
    read_content(&r, 0x02)?
    modulus := read_positive(&r)?
    read_positive(&r)?
    return PrivateKey.RSA{key: rsa_key(modulus, read_positive(&r)?)?}
}

fn ec_private_key(outer Reader, curve str) !PrivateKey {
    r := read_inside(&outer, 0x30)?
    read_content(&r, 0x02)?
    secret := read_content(&r, 0x04)?
    if r.next_is(0xa0) {
        parameters := read_inside(&r, 0xa0)?
        curve = read_content(&parameters, 0x06)?
    }
    if curve == from_hex("2a8648ce3d030107") && len(secret) == 32 {
        return PrivateKey.EC{curve: Curve.P256, secret: secret}
    }
    if curve == from_hex("2b81040022") && len(secret) == 48 {
        return PrivateKey.EC{curve: Curve.P384, secret: secret}
    }
    return error.InvalidKey
}

// fits tells if a private key belongs to a public key.
pub fn fits(secret PrivateKey, public PublicKey) !bool {
    match secret {
    case PrivateKey.EC(own) {
        match public {
        case PublicKey.EC(other) {
            return own.curve == other.curve && ecdsa_public(own.curve, own.secret)? == other.point
        }
        else {
            return false
        }
        }
    }
    case PrivateKey.RSA(own) {
        match public {
        case PublicKey.RSA(other) {
            value := sha256("yar")
            other.key.verify_pss(Hash.SHA256, value, own.key.sign_pss(value, repeat_byte(0, 32))?) or |err| {
                return false
            }
            return true
        }
        else {
            return false
        }
        }
    }
    }
}

// ecdsa_from_der turns the DER form of r and s into the form of verify_ecdsa.
pub fn ecdsa_from_der(curve Curve, signature str) !str {
    size := curve_size(curve)
    outer := der_reader(signature)
    r := read_inside(&outer, 0x30)?
    first := read_positive(&r)?
    second := read_positive(&r)?
    if !r.done() || !outer.done() || len(first) > size || len(second) > size {
        return error.InvalidSignature
    }
    return repeat_byte(0, size - len(first)) + first + repeat_byte(0, size - len(second)) + second
}

pub fn ecdsa_to_der(signature str) str {
    size := len(signature) / 2
    body := der_positive(signature[:size]) + der_positive(signature[size:])
    return chr(0x30) + chr(len(body)) + body
}

fn der_positive(number str) str {
    number = trim_zeros(number)
    if len(number) == 0 || number[0] >= 128 {
        number = chr(0) + number
    }
    return chr(0x02) + chr(len(number)) + number
}

pub fn curve_size(curve Curve) i32 {
    match curve {
    case Curve.P256 {
        return 32
    }
    case Curve.P384 {
        return 48
    }
    }
}

// check_signature checks that the key signed the certificate.
fn check_signature(certificate Certificate, key PublicKey) !void {
    algorithm := certificate.algorithm
    hash := Hash.SHA256
    is_rsa := false
    if algorithm == from_hex("06082a8648ce3d040302") {
        hash = Hash.SHA256
    } else if algorithm == from_hex("06082a8648ce3d040303") {
        hash = Hash.SHA384
    } else if algorithm == from_hex("06082a8648ce3d040304") {
        hash = Hash.SHA512
    } else if algorithm == from_hex("06092a864886f70d01010b0500") {
        is_rsa = true
    } else if algorithm == from_hex("06092a864886f70d01010c0500") {
        is_rsa = true
        hash = Hash.SHA384
    } else if algorithm == from_hex("06092a864886f70d01010d0500") {
        is_rsa = true
        hash = Hash.SHA512
    } else {
        return error.InvalidSignature
    }
    value := digest(hash, certificate.signed)
    match key {
    case PublicKey.EC(ec) {
        if is_rsa {
            return error.InvalidSignature
        }
        signature := ecdsa_from_der(ec.curve, certificate.signature)?
        verify_ecdsa(ec.curve, ec.point, value, signature)?
    }
    case PublicKey.RSA(rsa) {
        if !is_rsa {
            return error.InvalidSignature
        }
        rsa.key.verify_pkcs1(hash, value, certificate.signature)?
    }
    case PublicKey.Unsupported {
        return error.InvalidSignature
    }
    }
}

// verify_server checks that the first certificate is for the name, and that a
// chain of valid signatures leads from it to a root. The time is in seconds since
// 1970. A name is a DNS name or an IP address.
pub fn verify_server(chain []Certificate, roots []Certificate, name str, now i64) !void {
    if len(chain) == 0 {
        return error.UntrustedCertificate
    }
    leaf := clone(chain[0])
    if !in_time(leaf, now) || !leaf.can_sign_data || !leaf.serves || leaf.has_unknown_critical {
        return error.UntrustedCertificate
    }
    address := parse_ip(name)
    name = lower(name)
    if len(name) > 0 && name[len(name) - 1] == '.' {
        name = name[:len(name) - 1]
    }
    matches := false
    if len(address) > 0 {
        for i := 0; i < len(leaf.names.ip); i += 1 {
            matches = matches || leaf.names.ip[i] == address
        }
    } else {
        for i := 0; i < len(leaf.names.dns); i += 1 {
            matches = matches || matches_name(leaf.names.dns[i], name)
        }
    }
    if !matches {
        return error.UntrustedCertificate
    }
    // The limit on signature checks keeps a hostile chain from using much time.
    budget := chan_new[i32](1)
    chan_send(budget, 16)?
    if !find_issuer(leaf, chain, roots, leaf.names, now, 0, budget)? {
        return error.UntrustedCertificate
    }
}

fn find_issuer(
    certificate Certificate,
    chain []Certificate,
    roots []Certificate,
    names Names,
    now i64,
    depth i32,
    budget chan[i32],
) !bool {
    for i := 0; i < len(roots); i += 1 {
        if can_issue(roots[i], certificate, names, now, depth) && signs(roots[i], certificate, budget)? {
            return true
        }
    }
    if depth >= 6 {
        return false
    }
    for i := 1; i < len(chain); i += 1 {
        if can_issue(chain[i], certificate, names, now, depth) && signs(chain[i], certificate, budget)? &&
            find_issuer(chain[i], chain, roots, names, now, depth + 1, budget)? {
            return true
        }
    }
    return false
}

fn signs(issuer Certificate, certificate Certificate, budget chan[i32]) !bool {
    left := chan_recv(budget)?
    chan_send(budget, left - 1)?
    if left == 0 {
        return error.UntrustedCertificate
    }
    check_signature(certificate, issuer.key) or |err| {
        return false
    }
    return true
}

fn in_time(certificate Certificate, now i64) bool {
    return now >= certificate.not_before && now <= certificate.not_after
}

// can_issue checks all but the signature. The depth is the number of authorities
// between the issuer and the server's certificate.
fn can_issue(issuer Certificate, certificate Certificate, names Names, now i64, depth i32) bool {
    if issuer.subject != certificate.issuer {
        return false
    }
    if !issuer.authority || !issuer.can_sign_certificates || !issuer.serves || issuer.has_unknown_critical {
        return false
    }
    if issuer.path_length >= 0 && depth > issuer.path_length || !in_time(issuer, now) {
        return false
    }
    for i := 0; i < len(names.dns); i += 1 {
        if issuer.has_permitted_dns && !any_covers(issuer.permitted.dns, names.dns[i]) ||
            any_covers(issuer.excluded.dns, names.dns[i]) {
            return false
        }
    }
    // Constraints for addresses are rare, so they are not compared but refused.
    return len(names.ip) == 0 || !issuer.has_permitted_ip && len(issuer.excluded.ip) == 0
}

// any_covers tells if a DNS name is one of the domains or below one.
fn any_covers(domains []str, name str) bool {
    for i := 0; i < len(domains); i += 1 {
        domain := domains[i]
        if len(domain) > 0 && domain[0] == '.' {
            domain = domain[1:]
        }
        if domain == "" || name == domain || ends_with(name, "." + domain) {
            return true
        }
        // A wildcard can stand for the excluded or permitted name itself.
        if len(name) > 2 && name[:2] == "*." && ends_with(domain, name[1:]) {
            return true
        }
    }
    return false
}

fn ends_with(text str, end str) bool {
    return len(text) >= len(end) && text[len(text) - len(end):] == end
}

// matches_name compares a name with one in a certificate. A wildcard stands for
// exactly the first label.
fn matches_name(pattern str, name str) bool {
    if len(name) == 0 {
        return false
    }
    if len(pattern) > 2 && pattern[:2] == "*." {
        dot := find(name, ".", 0)
        return dot > 0 && name[dot:] == pattern[1:] && find(pattern[2:], ".", 0) > 0
    }
    return pattern == name
}

// parse_ip returns the 4 or 16 bytes of an address, or an empty string for
// anything else.
pub fn parse_ip(text str) str {
    if find(text, ":", 0) < 0 {
        return parse_ipv4(text)
    }
    head := ""
    tail := ""
    gap := find(text, "::", 0)
    if gap >= 0 {
        if find(text, "::", gap + 1) >= 0 {
            return ""
        }
        head = ipv6_groups(text[:gap])
        tail = ipv6_groups(text[gap + 2:])
        if gap > 0 && len(head) == 0 || gap + 2 < len(text) && len(tail) == 0 || len(head) + len(tail) > 14 {
            return ""
        }
        return head + repeat_byte(0, 16 - len(head) - len(tail)) + tail
    }
    head = ipv6_groups(text)
    if len(head) != 16 {
        return ""
    }
    return head
}

fn ipv6_groups(text str) str {
    out := ""
    at := 0
    for at < len(text) {
        end := find(text, ":", at)
        if end < 0 {
            end = len(text)
        } else if end == len(text) - 1 {
            return ""
        }
        group := lower(text[at:end])
        if end == len(text) && find(group, ".", 0) >= 0 {
            address := parse_ipv4(group)
            if len(address) == 0 {
                return ""
            }
            return out + address
        }
        if len(group) == 0 || len(group) > 4 {
            return ""
        }
        value := 0
        for i := 0; i < len(group); i += 1 {
            c := group[i]
            if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') {
                return ""
            }
            value = value << 4 | hex_value(c)
        }
        out += chr(value >>> 8) + chr(value & 255)
        at = end + 1
    }
    return out
}

fn parse_ipv4(text str) str {
    out := ""
    value := -1
    for i := 0; i <= len(text); i += 1 {
        if i == len(text) || text[i] == '.' {
            if value < 0 {
                return ""
            }
            out += chr(value)
            value = -1
            continue
        }
        digit := text[i] - '0'
        // A leading zero can mean an octal number.
        if digit < 0 || digit > 9 || value == 0 {
            return ""
        }
        if value < 0 {
            value = 0
        }
        value = value * 10 + digit
        if value > 255 {
            return ""
        }
    }
    if len(out) != 4 {
        return ""
    }
    return out
}
