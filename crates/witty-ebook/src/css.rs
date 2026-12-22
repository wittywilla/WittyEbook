//! Style sheets of a book, cleaned. Nothing that reaches outside survives: no `@import`, no fonts,
//! no `url()` but a picture of the book that is put inline as a `data:` address, nothing a browser
//! runs (`expression`, `behavior`, `javascript:`), nothing that lays itself over the page
//! (`position: fixed`), and no `</style>` that could end the element early.

/// How deep `@media` and `@supports` may nest.
const MAX_AT_DEPTH: usize = 4;

/// Turns a reference in a style (the inside of `url(...)`) into a `data:` address of one of the
/// book's own files, or says no. The flag is true inside `@font-face`, where only a font is
/// wanted; elsewhere only a picture. A style that names anything else loses that declaration.
pub(crate) type ImageFn<'a> = &'a mut dyn FnMut(&str, bool) -> Option<String>;

/// A whole style sheet. `host` rewrites the selectors `html` and `body` to `:host`, which is what
/// they mean when the chapter lives in a shadow root.
pub(crate) fn clean_sheet(css: &str, host: bool, img: ImageFn<'_>) -> String {
    let stripped = strip_comments(css);
    let mut out = String::new();
    sheet(&stripped, host, img, 0, &mut out);
    out.replace('<', "\\3c ").replace('\0', "")
}

/// The declarations of a `style` attribute.
pub(crate) fn clean_declarations(css: &str, img: ImageFn<'_>) -> String {
    let stripped = strip_comments(css);
    declarations(&stripped, img).replace('<', "\\3c ").replace('\0', "")
}

/// What ends a line in a style sheet, and with it a string that wasn't closed.
fn ends_line(c: u8) -> bool {
    matches!(c, b'\n' | b'\r' | 0x0c)
}

fn strip_comments(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut i = 0;
    let mut quote = 0u8;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote || ends_line(c) {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            out.push_str(&s[last..i]);
            out.push(' ');
            let end = s[i + 2..].find("*/").map_or(s.len(), |k| i + 2 + k + 2);
            last = end;
            i = end;
            continue;
        }
        i += 1;
    }
    out.push_str(&s[last.min(s.len())..]);
    out
}

/// The offset of the first of `stops` outside quotes and brackets, or the end.
fn find_top(s: &str, stops: &[u8]) -> usize {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut quote = 0u8;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote || ends_line(c) {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if depth <= 0 && stops.contains(&c) {
            return i;
        } else if c == b'(' || c == b'[' {
            depth += 1;
        } else if c == b')' || c == b']' {
            depth -= 1;
        }
        i += 1;
    }
    b.len()
}

/// The offset just past the `}` that closes a block whose `{` is at `open`.
fn block_end(s: &str, open: usize) -> usize {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut quote = 0u8;
    let mut i = open;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote || ends_line(c) {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    b.len()
}

fn sheet(s: &str, host: bool, img: ImageFn<'_>, depth: usize, out: &mut String) {
    let mut at = 0;
    while at < s.len() {
        let rest = &s[at..];
        let trimmed = rest.trim_start();
        at += rest.len() - trimmed.len();
        if trimmed.is_empty() {
            break;
        }
        let stop = find_top(trimmed, b";{}");
        let stopper = trimmed.as_bytes().get(stop).copied();
        if let Some(after_at) = trimmed.strip_prefix('@') {
            let name_end = after_at.find(|c: char| !(c.is_ascii_alphabetic() || c == '-')).map_or(trimmed.len(), |k| k + 1);
            let name = trimmed[1..name_end].to_ascii_lowercase();
            let prelude = &trimmed[..stop];
            match stopper {
                Some(b'{') => {
                    let end = block_end(trimmed, stop);
                    let inner = trimmed.get(stop + 1..end.saturating_sub(1).max(stop + 1)).unwrap_or("");
                    if name == "font-face" {
                        // Only a chapter's own fonts, put inline, survive.
                        if host {
                            if let Some(face) = font_face(inner, img) {
                                out.push_str("@font-face{");
                                out.push_str(&face);
                                out.push('}');
                            }
                        }
                        at += end;
                        continue;
                    }
                    let keep = matches!(name.as_str(), "media" | "supports" | "keyframes" | "-webkit-keyframes");
                    if keep && depth < MAX_AT_DEPTH {
                        let mut body = String::new();
                        sheet(inner, host && name == "media", img, depth + 1, &mut body);
                        if !body.is_empty() {
                            out.push_str(prelude.trim());
                            out.push('{');
                            out.push_str(&body);
                            out.push('}');
                        }
                    }
                    at += end;
                }
                _ => {
                    // A statement (@import, @charset, @namespace): dropped.
                    at += (stop + 1).min(trimmed.len());
                }
            }
            continue;
        }
        match stopper {
            Some(b'{') => {
                let end = block_end(trimmed, stop);
                let body = trimmed.get(stop + 1..end.saturating_sub(1).max(stop + 1)).unwrap_or("");
                let decls = declarations(body, img);
                if !decls.is_empty() {
                    let sel = selector(trimmed[..stop].trim(), host);
                    if !sel.is_empty() {
                        out.push_str(&sel);
                        out.push('{');
                        out.push_str(&decls);
                        out.push('}');
                    }
                }
                at += end;
            }
            _ => at += (stop + 1).min(trimmed.len()),
        }
    }
}

/// A selector list, with `html` and `body` meaning the chapter's own box.
fn selector(sel: &str, host: bool) -> String {
    if !host {
        return sel.to_string();
    }
    let mut out = String::with_capacity(sel.len());
    let b = sel.as_bytes();
    let mut i = 0;
    let mut bracket = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'[' {
            bracket += 1;
        } else if c == b']' {
            bracket -= 1;
        }
        if bracket == 0 && c.is_ascii_alphabetic() {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b'_') {
                i += 1;
            }
            let word = &sel[start..i];
            let prev = if start > 0 { b[start - 1] } else { b' ' };
            let next = b.get(i).copied().unwrap_or(b' ');
            let bare = !matches!(prev, b'.' | b'#' | b':' | b'-' | b'_' | b'\\') && next != b'(';
            if bare && (word.eq_ignore_ascii_case("html") || word.eq_ignore_ascii_case("body")) {
                if out.ends_with(":host ") {
                    out.pop();
                } else if !out.ends_with(":host") {
                    out.push_str(":host");
                }
            } else {
                out.push_str(word);
            }
            continue;
        }
        let ch = sel[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// What a value must not hold, in lower case.
const FORBIDDEN: [&str; 9] =
    ["expression(", "javascript:", "vbscript:", "-moz-binding", "behavior", "image-set(", "element(", "src(", "@import"];

/// The declarations of an `@font-face` that names a font of the book, or None.
fn font_face(body: &str, img: ImageFn<'_>) -> Option<String> {
    let mut out = String::new();
    let mut has_src = false;
    let mut rest = body;
    while !rest.is_empty() {
        let end = find_top(rest, b";");
        let decl = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        let Some(colon) = decl.find(':') else { continue };
        let prop = decl[..colon].trim().to_ascii_lowercase();
        let value = decl[colon + 1..].trim();
        match prop.as_str() {
            "src" => {
                // A comma-separated list: the entries that are not the book's own go.
                let mut kept = Vec::new();
                let mut v = value;
                while !v.is_empty() {
                    let e = find_top(v, b",");
                    let item = v[..e].trim();
                    v = v.get(e + 1..).unwrap_or("");
                    if let Some(c) = value_clean(item, img, true) {
                        if !c.is_empty() {
                            kept.push(c);
                        }
                    }
                }
                if !kept.is_empty() {
                    has_src = true;
                    out.push_str("src:");
                    out.push_str(&kept.join(","));
                    out.push(';');
                }
            }
            "font-family" | "font-style" | "font-weight" | "font-stretch" | "font-display" | "unicode-range" => {
                if let Some(c) = value_clean(value, img, false) {
                    out.push_str(&prop);
                    out.push(':');
                    out.push_str(&c);
                    out.push(';');
                }
            }
            _ => {}
        }
    }
    has_src.then_some(out)
}

fn declarations(body: &str, img: ImageFn<'_>) -> String {
    let mut out = String::new();
    let mut rest = body;
    while !rest.is_empty() {
        let end = find_top(rest, b";");
        let decl = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        let Some(colon) = decl.find(':') else { continue };
        let prop = decl[..colon].trim().to_ascii_lowercase();
        if prop.is_empty() || !prop.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
            continue;
        }
        if prop == "behavior" || prop.contains("binding") {
            continue;
        }
        let value = decl[colon + 1..].trim();
        if prop == "position" {
            let v = value.to_ascii_lowercase();
            if v.contains("fixed") || v.contains("sticky") {
                continue;
            }
        }
        if let Some(v) = value_clean(value, img, false) {
            if !v.is_empty() {
                out.push_str(&prop);
                out.push(':');
                out.push_str(&v);
                out.push(';');
            }
        }
    }
    out
}

/// A value with its `url()` put inline, or None when it names anything that isn't allowed.
fn value_clean(value: &str, img: ImageFn<'_>, font: bool) -> Option<String> {
    let low = value.to_ascii_lowercase();
    if FORBIDDEN.iter().any(|f| low.contains(f)) {
        return None;
    }
    let mut out = String::with_capacity(value.len());
    let b = value.as_bytes();
    let mut i = 0;
    let mut quote = 0u8;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                // An escape inside a string stays inside it.
                let ch = value[i..].chars().next()?;
                out.push(ch);
                i += ch.len_utf8();
                if let Some(n) = value[i..].chars().next() {
                    out.push(n);
                    i += n.len_utf8();
                }
                continue;
            }
            if ends_line(c) {
                return None; // a string that runs off its line is no string
            }
            if c == quote {
                quote = 0;
            }
            let ch = value[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if c == b'"' || c == b'\'' {
            quote = c;
            out.push(c as char);
            i += 1;
            continue;
        }
        if c == b'\\' {
            return None; // an escape outside a string can spell anything
        }
        if low.as_bytes()[i..].starts_with(b"url(") {
            let close = find_top(&value[i + 4..], b")");
            if i + 4 + close >= b.len() {
                return None;
            }
            let arg = value[i + 4..i + 4 + close].trim();
            let arg = arg.trim_matches(|c| c == '"' || c == '\'');
            let data = img(arg, font)?;
            out.push_str("url(");
            out.push_str(&data);
            out.push(')');
            i += 4 + close + 1;
            continue;
        }
        let ch = value[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    if quote != 0 {
        return None;
    }
    Some(out.trim().to_string())
}

#[cfg(test)]
mod line_tests {
    use super::*;

    #[test]
    fn a_string_ends_with_its_line() {
        let out = clean_sheet("p{font-family:\"a\n}\nbody{position:fixed;color:red}", false, &mut |_, _| None);
        assert!(!out.contains("fixed"), "{out}");
        assert!(out.contains("color:red"), "{out}");
    }
}
