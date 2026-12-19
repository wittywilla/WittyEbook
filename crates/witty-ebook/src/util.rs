//! Small helpers: paths inside an archive, base64 and picture types.

/// `path.Clean` of Go: dots and doubled slashes removed, `..` resolved where it can be.
pub(crate) fn clean_path(p: &str) -> String {
    if p.is_empty() {
        return ".".to_string();
    }
    let rooted = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let joined = parts.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_string(),
        (false, false) => joined,
    }
}

/// `path.Join` of Go.
pub(crate) fn join_path(a: &str, b: &str) -> String {
    if a.is_empty() {
        return clean_path(b);
    }
    clean_path(&format!("{a}/{b}"))
}

/// `path.Dir` of Go.
pub(crate) fn dir_of(p: &str) -> String {
    match p.rfind('/') {
        Some(i) => clean_path(&p[..=i]),
        None => ".".to_string(),
    }
}

/// The text after the last `.` of the last segment, in lower case, with the dot.
pub(crate) fn ext_of(p: &str) -> String {
    let base = p.rsplit('/').next().unwrap_or(p);
    match base.rfind('.') {
        Some(i) => base[i..].to_ascii_lowercase(),
        None => String::new(),
    }
}

/// `%20` and the like in an address, decoded; an address that is not valid stays as it is.
pub(crate) fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64, padded.
pub(crate) fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Standard base64, padded or not; `None` for anything else. White space must be removed first.
pub(crate) fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if s.len() % 4 == 1 {
        return None;
    }
    Some(out)
}

/// The kind of picture a browser shows, by its first bytes: media type and extension. SVG never
/// qualifies here: as a picture in a converted chapter it could carry a script.
pub(crate) fn image_type(b: &[u8]) -> Option<(&'static str, &'static str)> {
    if b.starts_with(b"\xFF\xD8\xFF") {
        Some(("image/jpeg", ".jpg"))
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", ".png"))
    } else if b.starts_with(b"GIF8") {
        Some(("image/gif", ".gif"))
    } else if b.len() > 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        Some(("image/webp", ".webp"))
    } else if b.starts_with(b"BM") {
        Some(("image/bmp", ".bmp"))
    } else {
        None
    }
}

/// [`image_type`], and the two more kinds an EPUB's own chapters may show: AVIF, and SVG (an
/// `<img>` of one runs no script).
pub(crate) fn book_image_type(b: &[u8]) -> Option<&'static str> {
    if let Some((m, _)) = image_type(b) {
        return Some(m);
    }
    if b.len() > 12 && &b[4..12] == b"ftypavif" {
        return Some("image/avif");
    }
    let head = &b[..b.len().min(512)];
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let t: Vec<u8> = head.iter().copied().skip_while(|c| c.is_ascii_whitespace()).collect();
    let low = t.to_ascii_lowercase();
    if low.starts_with(b"<svg") || (low.starts_with(b"<?xml") && low.windows(4).any(|w| w == b"<svg")) {
        return Some("image/svg+xml");
    }
    None
}

/// A path of a book with what a `url()` or an attribute can't carry written as `%XX` (everything but letters,
/// digits and `-._~/`).
pub(crate) fn percent_encode_path(p: &str) -> String {
    let mut o = String::with_capacity(p.len());
    for &c in p.as_bytes() {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~' | b'/') {
            o.push(c as char);
        } else {
            o.push_str(&format!("%{c:02X}"));
        }
    }
    o
}
