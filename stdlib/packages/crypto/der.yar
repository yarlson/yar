package crypto

pub error InvalidCertificate

// Element is one DER value. Its content is data[start:end], and the whole value is
// data[from:end].
struct Element {
    tag i32
    from i32
    start i32
    end i32
}

// Reader reads the DER values between at and end.
struct Reader {
    data str
    at i32
    end i32
}

fn der_reader(data str) Reader {
    return Reader{data: data, at: 0, end: len(data)}
}

fn (r Reader) done() bool {
    return r.at >= r.end
}

fn (r Reader) next_is(tag i32) bool {
    return r.at < r.end && r.data[r.at] == tag
}

fn read_any(r *Reader) !Element {
    if r.at + 2 > r.end {
        return error.InvalidCertificate
    }
    from := r.at
    tag := r.data[from]
    length := r.data[from + 1]
    start := from + 2
    if length >= 128 {
        count := length - 128
        if count == 0 || count > 3 || start + count > r.end || r.data[start] == 0 {
            return error.InvalidCertificate
        }
        length = 0
        for i := 0; i < count; i += 1 {
            length = length << 8 | r.data[start + i]
        }
        if length < 128 {
            return error.InvalidCertificate
        }
        start += count
    }
    // A tag number above 30 has more bytes. Certificates do not use them.
    if tag & 31 == 31 || length > r.end - start {
        return error.InvalidCertificate
    }
    r.at = start + length
    return Element{tag: tag, from: from, start: start, end: start + length}
}

fn read_tag(r *Reader, tag i32) !Element {
    element := read_any(r)?
    if element.tag != tag {
        return error.InvalidCertificate
    }
    return element
}

fn read_content(r *Reader, tag i32) !str {
    element := read_tag(r, tag)?
    return r.data[element.start:element.end]
}

// read_inside returns a reader for the content of the next value.
fn read_inside(r *Reader, tag i32) !Reader {
    element := read_tag(r, tag)?
    return Reader{data: r.data, at: element.start, end: element.end}
}

// read_bits returns the content of a bit string without unused bits.
fn read_bits(r *Reader) !str {
    content := read_content(r, 0x03)?
    if len(content) == 0 || content[0] != 0 {
        return error.InvalidCertificate
    }
    return content[1:]
}

// read_positive returns the bytes of a positive integer without leading zeros.
fn read_positive(r *Reader) !str {
    content := read_content(r, 0x02)?
    if len(content) == 0 || content[0] >= 128 || len(content) > 1 && content[0] == 0 && content[1] < 128 {
        return error.InvalidCertificate
    }
    return trim_zeros(content)
}

// PemBlock is the text between a BEGIN line and its END line, decoded.
struct PemBlock {
    label str
    data str
}

fn pem_blocks(text str) ![]PemBlock {
    blocks := []PemBlock{}
    at := 0
    for {
        begin := find(text, "-----BEGIN ", at)
        if begin < 0 {
            break
        }
        label_end := find(text, "-----", begin + 11)
        if label_end < 0 {
            return error.InvalidCertificate
        }
        label := text[begin + 11:label_end]
        end := find(text, "-----END " + label + "-----", label_end)
        if end < 0 {
            return error.InvalidCertificate
        }
        data := from_base64(text[label_end + 5:end])?
        blocks = append(blocks, PemBlock{label: label, data: data})
        at = end + 14 + len(label)
    }
    return blocks
}

fn find(text str, want str, from i32) i32 {
    first := want[0]
    for i := from; i + len(want) <= len(text); i += 1 {
        if text[i] == first && text[i:i + len(want)] == want {
            return i
        }
    }
    return -1
}

fn from_base64(text str) !str {
    out := sb_new()
    bits := 0
    count := 0
    padding := 0
    for i := 0; i < len(text); i += 1 {
        c := text[i]
        value := 0
        if c == '\n' || c == '\r' || c == ' ' || c == '\t' {
            continue
        } else if c == '=' {
            padding += 1
            continue
        } else if c >= 'A' && c <= 'Z' {
            value = c - 'A'
        } else if c >= 'a' && c <= 'z' {
            value = c - 'a' + 26
        } else if c >= '0' && c <= '9' {
            value = c - '0' + 52
        } else if c == '+' {
            value = 62
        } else if c == '/' {
            value = 63
        } else {
            sb_discard(out)
            return error.InvalidCertificate
        }
        if padding > 0 {
            sb_discard(out)
            return error.InvalidCertificate
        }
        bits = bits << 6 | value
        count += 1
        if count == 4 {
            sb_write(out, chr(bits >>> 16))
            sb_write(out, chr(bits >>> 8 & 255))
            sb_write(out, chr(bits & 255))
            bits = 0
            count = 0
        }
    }
    if count > 0 && count + padding != 4 || count == 0 && padding > 0 || count == 1 {
        sb_discard(out)
        return error.InvalidCertificate
    }
    if count == 2 {
        sb_write(out, chr(bits >>> 4))
    }
    if count == 3 {
        sb_write(out, chr(bits >>> 10) + chr(bits >>> 2 & 255))
    }
    return sb_finish(out)
}
