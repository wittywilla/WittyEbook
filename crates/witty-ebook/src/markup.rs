//! A forgiving tokenizer for HTML and XML, the escaping that goes with it, and text decoding.
//! It builds no tree: the sanitiser and the XML readers keep their own small stacks.

use std::borrow::Cow;

/// Attributes kept per tag; the rest are parsed past and ignored.
const MAX_ATTRS: usize = 128;

/// One attribute as written: the value is not yet unescaped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Attr<'a> {
    pub name: &'a str,
    pub value: &'a str,
}

/// One piece of markup.
#[derive(Debug)]
pub(crate) enum Tok<'a> {
    /// A start tag, as written (case kept). `self_closing` is a trailing `/`.
    Start { name: &'a str, attrs: Vec<Attr<'a>>, self_closing: bool },
    /// An end tag.
    End { name: &'a str },
    /// Text, as written: entities are not yet unescaped.
    Text(&'a str),
    /// The inside of a CDATA section (XML only): taken literally.
    CData(&'a str),
}

/// A tokenizer over a string.
pub(crate) struct Lexer<'a> {
    s: &'a str,
    pos: usize,
    xml: bool,
    /// For each raw-text element name, where its closing tag was last found (`usize::MAX`: none
    /// from there on), so that a thousand unclosed `<script>` don't each search to the end.
    closers: Vec<(String, usize)>,
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

impl<'a> Lexer<'a> {
    /// A tokenizer for HTML (`xml` false) or XML.
    pub fn new(s: &'a str, xml: bool) -> Self {
        Lexer { s, pos: 0, xml, closers: Vec::new() }
    }

    /// Where the next token starts.
    pub fn position(&self) -> usize {
        self.pos
    }

    fn name_start(&self, b: u8) -> bool {
        b.is_ascii_alphabetic() || (self.xml && (b == b'_' || b == b':' || b >= 0x80))
    }

    /// Skips the content of a raw-text element whose start tag was just read: everything up to and
    /// including its closing tag (or the end), and says what it was.
    pub fn raw_text(&mut self, name: &str) -> &'a str {
        let bytes = self.s.as_bytes();
        let from = self.pos;
        let idx = match self.closers.iter().position(|(n, _)| n == name) {
            Some(i) => i,
            None => {
                self.closers.push((name.to_string(), 0));
                self.closers.len() - 1
            }
        };
        let cached = self.closers[idx].1;
        let found = if cached == usize::MAX {
            None
        } else if cached >= from && cached != 0 {
            Some(cached)
        } else {
            let f = find_close(bytes, from, name);
            self.closers[idx].1 = f.unwrap_or(usize::MAX);
            f
        };
        match found {
            Some(at) => {
                let end = bytes[at..].iter().position(|&b| b == b'>').map_or(bytes.len(), |g| at + g + 1);
                self.pos = end;
                &self.s[from..at]
            }
            None => {
                self.pos = bytes.len();
                &self.s[from..]
            }
        }
    }

    fn skip_to(&mut self, pat: &str) {
        match self.s[self.pos..].find(pat) {
            Some(i) => self.pos += i + pat.len(),
            None => self.pos = self.s.len(),
        }
    }
}

/// The offset of the next `</name` (any case) followed by a space, `/`, `>` or the end.
fn find_close(b: &[u8], mut from: usize, name: &str) -> Option<usize> {
    let n = name.as_bytes();
    while from < b.len() {
        let lt = b[from..].iter().position(|&c| c == b'<')? + from;
        let rest = &b[lt..];
        if rest.len() >= 2 + n.len()
            && rest[1] == b'/'
            && rest[2..2 + n.len()].eq_ignore_ascii_case(n)
            && rest.get(2 + n.len()).is_none_or(|&c| is_ws(c) || c == b'/' || c == b'>')
        {
            return Some(lt);
        }
        from = lt + 1;
    }
    None
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Tok<'a>;

    fn next(&mut self) -> Option<Tok<'a>> {
        let b = self.s.as_bytes();
        loop {
            if self.pos >= b.len() {
                return None;
            }
            if b[self.pos] != b'<' {
                let end = b[self.pos..].iter().position(|&c| c == b'<').map_or(b.len(), |i| self.pos + i);
                let t = &self.s[self.pos..end];
                self.pos = end;
                return Some(Tok::Text(t));
            }
            let rest = &b[self.pos..];
            if rest.starts_with(b"<!--") {
                self.pos += 4;
                self.skip_to("-->");
                continue;
            }
            if rest.starts_with(b"<![CDATA[") && self.xml {
                let from = self.pos + 9;
                let (end, next) = match self.s[from..].find("]]>") {
                    Some(i) => (from + i, from + i + 3),
                    None => (b.len(), b.len()),
                };
                self.pos = next;
                return Some(Tok::CData(&self.s[from..end]));
            }
            if rest.starts_with(b"<!") {
                if self.xml && rest.len() >= 9 && rest[2..9].eq_ignore_ascii_case(b"doctype") {
                    // An internal subset in brackets may hold ">".
                    let mut i = self.pos;
                    let mut inside = false;
                    while i < b.len() {
                        match b[i] {
                            b'[' => inside = true,
                            b']' => inside = false,
                            b'>' if !inside => break,
                            _ => {}
                        }
                        i += 1;
                    }
                    self.pos = (i + 1).min(b.len());
                } else {
                    self.skip_to(">");
                }
                continue;
            }
            if rest.starts_with(b"<?") {
                if self.xml {
                    self.skip_to("?>");
                } else {
                    self.skip_to(">");
                }
                continue;
            }
            if rest.starts_with(b"</") {
                match rest.get(2) {
                    Some(&c) if self.name_start(c) => {
                        let ns = self.pos + 2;
                        let ne = b[ns..].iter().position(|&c| is_ws(c) || c == b'/' || c == b'>').map_or(b.len(), |i| ns + i);
                        let name = &self.s[ns..ne];
                        self.pos = ne;
                        self.skip_to(">");
                        return Some(Tok::End { name });
                    }
                    _ => {
                        self.skip_to(">");
                        continue;
                    }
                }
            }
            match rest.get(1) {
                Some(&c) if self.name_start(c) => return self.start_tag(),
                _ => {
                    // A "<" that starts nothing is text.
                    let t = &self.s[self.pos..self.pos + 1];
                    self.pos += 1;
                    return Some(Tok::Text(t));
                }
            }
        }
    }
}

impl<'a> Lexer<'a> {
    fn start_tag(&mut self) -> Option<Tok<'a>> {
        let b = self.s.as_bytes();
        let ns = self.pos + 1;
        let mut i = b[ns..].iter().position(|&c| is_ws(c) || c == b'/' || c == b'>').map_or(b.len(), |k| ns + k);
        let name = &self.s[ns..i];
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            while i < b.len() && (is_ws(b[i]) || (b[i] == b'/' && b.get(i + 1) != Some(&b'>'))) {
                i += 1;
            }
            if i >= b.len() {
                // The end of the input inside a tag: the tag is dropped.
                self.pos = b.len();
                return None;
            }
            if b[i] == b'>' {
                i += 1;
                break;
            }
            if b[i] == b'/' {
                self_closing = true;
                i += 2;
                break;
            }
            let as_ = i;
            i += 1;
            while i < b.len() && !is_ws(b[i]) && b[i] != b'=' && b[i] != b'>' && b[i] != b'/' {
                i += 1;
            }
            let an = &self.s[as_..i];
            while i < b.len() && is_ws(b[i]) {
                i += 1;
            }
            let mut value = "";
            if i < b.len() && b[i] == b'=' {
                i += 1;
                while i < b.len() && is_ws(b[i]) {
                    i += 1;
                }
                if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                    let q = b[i];
                    let vs = i + 1;
                    let ve = b[vs..].iter().position(|&c| c == q).map_or(b.len(), |k| vs + k);
                    value = &self.s[vs..ve];
                    i = (ve + 1).min(b.len());
                } else {
                    let vs = i;
                    while i < b.len() && !is_ws(b[i]) && b[i] != b'>' {
                        i += 1;
                    }
                    value = &self.s[vs..i];
                }
            }
            if attrs.len() < MAX_ATTRS {
                attrs.push(Attr { name: an, value });
            }
        }
        self.pos = i;
        Some(Tok::Start { name, attrs, self_closing })
    }
}

/// The part of a name after a namespace prefix.
pub(crate) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The value of an attribute by its local name, unescaped.
pub(crate) fn attr_local(attrs: &[Attr<'_>], want: &str) -> Option<String> {
    attrs.iter().find(|a| local(a.name) == want).map(|a| unescape(a.value).into_owned())
}

/// The value of an attribute by its full name (any case), unescaped.
pub(crate) fn attr_ci(attrs: &[Attr<'_>], want: &str) -> Option<String> {
    attrs.iter().find(|a| a.name.eq_ignore_ascii_case(want)).map(|a| unescape(a.value).into_owned())
}

/// Replaces character references (`&amp;`, `&#233;`, every HTML 5 name) with what they stand for.
pub(crate) fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    html_escape::decode_html_entities(s)
}

/// Writes text escaped for XML, and leaves out what XML doesn't allow at all.
pub(crate) fn push_xml_text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// [`push_xml_text`] as a new string.
pub(crate) fn xml_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + s.len() / 8);
    push_xml_text(&mut o, s);
    o
}

// ---------------------------------------------------------------- decoding

/// Reads text in whatever encoding it's in, as UTF-8: a byte order mark or a charset named in the
/// page, else UTF-8 if it's valid, else Windows-1252, which is what old text files from Europe and
/// America nearly always are.
pub fn decode_text(data: &[u8]) -> String {
    if let Some(rest) = data.strip_prefix(b"\xEF\xBB\xBF") {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if data.starts_with(b"\xFF\xFE") || data.starts_with(b"\xFE\xFF") {
        return decode_utf16(data);
    }
    let head = &data[..data.len().min(1024)];
    if let Some(label) = declared_charset(head) {
        if let Some(s) = decode_named(data, &label) {
            return s;
        }
    }
    match std::str::from_utf8(data) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(data).0.into_owned(),
    }
}

fn label_chars(b: &[u8], mut i: usize) -> (String, usize) {
    let start = i;
    while i < b.len() && i - start < 40 && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'-') {
        i += 1;
    }
    (String::from_utf8_lossy(&b[start..i]).into_owned(), i)
}

fn find_sub(h: &[u8], from: usize, n: &[u8]) -> Option<usize> {
    h.get(from..)?.windows(n.len()).position(|w| w == n).map(|i| i + from)
}

/// The charset an XML declaration or a `<meta>` of the first bytes names.
fn declared_charset(head: &[u8]) -> Option<String> {
    let low = head.to_ascii_lowercase();
    if let Some(x) = find_sub(&low, 0, b"<?xml") {
        let end = low[x..].iter().position(|&c| c == b'>').map_or(low.len(), |i| x + i);
        if let Some(e) = find_sub(&low[..end], x, b"encoding=") {
            let q = e + 9;
            if matches!(low.get(q), Some(b'"' | b'\'')) {
                let (label, after) = label_chars(&low, q + 1);
                if !label.is_empty() && matches!(low.get(after), Some(b'"' | b'\'')) {
                    return Some(label);
                }
            }
        }
    }
    let mut from = 0;
    while let Some(m) = find_sub(&low, from, b"<meta") {
        let end = low[m..].iter().position(|&c| c == b'>').map_or(low.len(), |i| m + i);
        if let Some(c) = find_sub(&low[..end], m, b"charset=") {
            let mut q = c + 8;
            if matches!(low.get(q), Some(b'"' | b'\'')) {
                q += 1;
            }
            let (label, _) = label_chars(&low, q);
            if !label.is_empty() {
                return Some(label);
            }
        }
        from = m + 5;
    }
    None
}

fn decode_named(data: &[u8], label: &str) -> Option<String> {
    let enc = encoding_rs::Encoding::for_label(label.as_bytes())?;
    if enc == encoding_rs::UTF_8 {
        return Some(String::from_utf8_lossy(data).into_owned());
    }
    // UTF-16 labels on bytes without a byte order mark are not believed.
    if enc == encoding_rs::UTF_16LE || enc == encoding_rs::UTF_16BE {
        return None;
    }
    let (s, _) = enc.decode_without_bom_handling(data);
    Some(s.into_owned())
}

/// UTF-16 with a byte order mark.
pub(crate) fn decode_utf16(b: &[u8]) -> String {
    let le = b.first() == Some(&0xFF);
    let b = b.get(2..).unwrap_or(&[]);
    let units = b.chunks_exact(2).map(|p| if le { u16::from(p[0]) | u16::from(p[1]) << 8 } else { u16::from(p[0]) << 8 | u16::from(p[1]) });
    char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect()
}

/// One byte of Windows-1252 as text.
pub(crate) fn cp1252_char(v: u8) -> String {
    encoding_rs::WINDOWS_1252.decode_without_bom_handling(&[v]).0.into_owned()
}

/// Windows-1252 bytes as text.
pub(crate) fn cp1252(b: &[u8]) -> String {
    encoding_rs::WINDOWS_1252.decode_without_bom_handling(b).0.into_owned()
}
