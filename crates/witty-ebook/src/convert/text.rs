//! Plain text, Markdown and web pages.

use super::{Conv, strip_angle};
use crate::limits::*;
use crate::markup::{Lexer, Tok, attr_ci, decode_text, push_xml_text, unescape, xml_text};
use crate::sanitize::{Env, sanitize};
use crate::util::b64_decode;

/// Chapters of a plain text file: paragraphs at blank lines, chapters at lines that look like
/// headings.
pub(super) fn from_text(data: &[u8]) -> Conv {
    let mut b = Conv::default();
    let text = decode_text(data).replace("\r\n", "\n").replace('\r', "\n");
    let mut body = String::new();
    let mut title = String::new();
    for para in text.split("\n\n") {
        let para = para.trim();
        if para.is_empty() {
            continue;
        }
        if !para.contains('\n') && chapter_line(para) {
            b.add_chapter(&title, &body);
            body.clear();
            title = para.to_string();
            body.push_str("<h2>");
            push_xml_text(&mut body, para);
            body.push_str("</h2>");
            continue;
        }
        body.push_str("<p>");
        for (i, l) in para.split('\n').enumerate() {
            if i > 0 {
                body.push(' ');
            }
            push_xml_text(&mut body, l.trim());
        }
        body.push_str("</p>");
        if body.len() > TEXT_CHUNK {
            b.add_chapter(&title, &body);
            body.clear();
            title.clear();
        }
    }
    b.add_chapter(&title, &body);
    b
}

/// The headings long texts divide themselves by: `(?i)^\s*(chapter|part|book|prologue|epilogue|
/// introduction|preface|foreword|contents)\b[\s\w.:,'-]{0,70}$`.
fn chapter_line(para: &str) -> bool {
    const WORDS: [&str; 9] = ["chapter", "part", "book", "prologue", "epilogue", "introduction", "preface", "foreword", "contents"];
    let t = para.trim_start_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r'));
    let low = t.to_ascii_lowercase();
    for w in WORDS {
        if let Some(rest) = low.strip_prefix(w) {
            let boundary = rest.chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            if boundary
                && rest.chars().count() <= 70
                && rest.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '\t' | '\n' | '\x0C' | '\r' | '.' | ':' | ',' | '\'' | '-')
                })
            {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------- Markdown

fn ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r')
}

/// `^(#{1,6})\s+(.*?)\s*#*\s*$`: the level and the text.
fn md_heading(line: &str) -> Option<(usize, &str)> {
    let n = line.bytes().take_while(|&c| c == b'#').count();
    if !(1..=6).contains(&n) {
        return None;
    }
    let rest = &line[n..];
    let first = rest.chars().next()?;
    if !ws(first) {
        return None;
    }
    let rest = rest.trim_start_matches(ws);
    let t = rest.trim_end_matches(ws).trim_end_matches('#').trim_end_matches(ws);
    Some((n, t))
}

/// `^\s*([-*+]|\d{1,4}[.)])\s+(.*)$`: whether it is numbered, and the text.
fn md_list(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start_matches(ws);
    let mut chars = t.char_indices();
    let (_, c) = chars.next()?;
    let (numbered, after) = if matches!(c, '-' | '*' | '+') {
        (false, 1)
    } else if c.is_ascii_digit() {
        let d = t.bytes().take_while(u8::is_ascii_digit).count();
        if d > 4 || !matches!(t.as_bytes().get(d), Some(b'.' | b')')) {
            return None;
        }
        (true, d + 1)
    } else {
        return None;
    };
    let rest = &t[after..];
    if !rest.chars().next().is_some_and(ws) {
        return None;
    }
    Some((numbered, rest.trim_start_matches(ws)))
}

/// `^\s*(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$`.
fn md_rule(line: &str) -> bool {
    let t = line.trim_matches(ws);
    let Some(c) = t.chars().next() else { return false };
    matches!(c, '-' | '*' | '_') && t.chars().all(|x| x == c || ws(x)) && t.chars().filter(|&x| x == c).count() >= 3
}

/// Replaces every match of a scanner, left to right, without overlap.
fn replace_all(s: &str, f: impl Fn(&str, usize) -> Option<(usize, String)>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if let Some((end, rep)) = f(s, i) {
            if end > i {
                out.push_str(&rep);
                i = end;
                continue;
            }
        }
        let c = s[i..].chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// A run of at most `max` characters (and at least `min`) that none of `stop` ends: its length in bytes.
fn run(s: &str, min: usize, max: usize, stop: impl Fn(char) -> bool) -> Option<usize> {
    let mut n = 0;
    for (k, c) in s.char_indices() {
        if stop(c) {
            return (n >= min).then_some(k);
        }
        n += 1;
        if n > max {
            return None;
        }
    }
    (n >= min).then_some(s.len())
}

fn md_image(s: &str, i: usize) -> Option<(usize, String)> {
    let r = s[i..].strip_prefix("![")?;
    let a = run(r, 0, 500, |c| c == ']')?;
    let r2 = r[a..].strip_prefix("](")?;
    let b = run(r2, 0, 1000, |c| c == ')')?;
    r2[b..].strip_prefix(')')?;
    Some((s.len() - r2[b + 1..].len(), String::new()))
}

fn md_code(s: &str, i: usize) -> Option<(usize, String)> {
    let r = s[i..].strip_prefix('`')?;
    let a = run(r, 1, 1000, |c| c == '`')?;
    r[a..].strip_prefix('`')?;
    Some((s.len() - r[a + 1..].len(), format!("<code>{}</code>", &r[..a])))
}

fn md_link(s: &str, i: usize) -> Option<(usize, String)> {
    let r = s[i..].strip_prefix('[')?;
    let a = run(r, 1, 500, |c| c == ']')?;
    let r2 = r[a..].strip_prefix("](")?;
    let scheme = if r2.starts_with("https://") {
        8
    } else if r2.starts_with("http://") {
        7
    } else {
        return None;
    };
    let u = run(&r2[scheme..], 1, 1000, |c| c == ')' || ws(c) || matches!(c, '"' | '<' | '>'))?;
    let after = &r2[scheme + u..];
    after.strip_prefix(')')?;
    let url = &r2[..scheme + u];
    Some((s.len() - after[1..].len(), format!("<a href=\"{url}\">{}</a>", &r[..a])))
}

fn md_bold(s: &str, i: usize) -> Option<(usize, String)> {
    let r = s[i..].strip_prefix("**").or_else(|| s[i..].strip_prefix("__"))?;
    let a = run(r, 1, 1000, |c| c == '*' || c == '_')?;
    let r2 = r[a..].strip_prefix("**").or_else(|| r[a..].strip_prefix("__"))?;
    Some((s.len() - r2.len(), format!("<strong>{}</strong>", &r[..a])))
}

fn md_italic(s: &str, i: usize) -> Option<(usize, String)> {
    let try_at = |prefix: &str, p: usize| -> Option<(usize, String)> {
        let r = s[p..].strip_prefix(['*', '_'])?;
        let first = r.chars().next()?;
        if matches!(first, '*' | '_') || ws(first) {
            return None;
        }
        let rest = &r[first.len_utf8()..];
        let a = run(rest, 0, 1000, |c| c == '*' || c == '_')?;
        let inner_end = first.len_utf8() + a;
        let after = r[inner_end..].strip_prefix(['*', '_'])?;
        let (tail, end) = match after.chars().next() {
            None => ("", s.len()),
            Some(c) if ws(c) || matches!(c, ')' | '.' | ',' | ';' | ':' | '!' | '?') => {
                (&after[..c.len_utf8()], s.len() - after.len() + c.len_utf8())
            }
            _ => return None,
        };
        Some((end, format!("{prefix}<em>{}</em>{tail}", &r[..inner_end])))
    };
    if i == 0 {
        if let Some(m) = try_at("", 0) {
            return Some(m);
        }
    }
    let c = s[i..].chars().next()?;
    if ws(c) || c == '(' {
        let p = i + c.len_utf8();
        if p <= s.len() {
            return try_at(&s[i..p], p);
        }
    }
    None
}

/// Emphasis, code and web links in text that has been escaped first.
fn md_inline(s: &str) -> String {
    let s = replace_all(s, md_image);
    let s = xml_text(&s);
    let s = replace_all(&s, md_code);
    let s = replace_all(&s, md_link);
    let s = replace_all(&s, md_bold);
    replace_all(&s, md_italic)
}

/// Reads the common parts of Markdown. Anything that looks like HTML in it is shown as the text it
/// is: it's escaped before any markup is added.
pub(super) fn from_markdown(data: &[u8]) -> Conv {
    let mut b = Conv::default();
    let text = decode_text(data).replace("\r\n", "\n").replace('\r', "\n");
    let mut body = String::new();
    let mut para = String::new();
    let mut title = String::new();
    let mut in_code = false;
    let mut in_list: &'static str = "";
    let mut in_quote = false;

    fn flush_para(body: &mut String, para: &mut String) {
        if !para.is_empty() {
            body.push_str("<p>");
            body.push_str(&md_inline(para.trim_matches(ws)));
            body.push_str("</p>");
            para.clear();
        }
    }
    fn close_list(body: &mut String, in_list: &mut &'static str) {
        if !in_list.is_empty() {
            body.push_str("</");
            body.push_str(in_list);
            body.push('>');
            *in_list = "";
        }
    }
    fn close_quote(body: &mut String, para: &mut String, in_quote: &mut bool) {
        if *in_quote {
            flush_para(body, para);
            body.push_str("</blockquote>");
            *in_quote = false;
        }
    }

    for line in text.split('\n') {
        macro_rules! flush_chapter {
            () => {{
                flush_para(&mut body, &mut para);
                close_list(&mut body, &mut in_list);
                close_quote(&mut body, &mut para, &mut in_quote);
                b.add_chapter(&title, &body);
                body.clear();
                title.clear();
            }};
        }
        if line.trim_matches(ws).starts_with("```") {
            flush_para(&mut body, &mut para);
            close_list(&mut body, &mut in_list);
            if in_code {
                body.push_str("</code></pre>");
            } else {
                body.push_str("<pre><code>");
            }
            in_code = !in_code;
            continue;
        }
        if in_code {
            push_xml_text(&mut body, line);
            body.push('\n');
            continue;
        }
        if line.trim_matches(ws).is_empty() {
            flush_para(&mut body, &mut para);
            close_list(&mut body, &mut in_list);
            close_quote(&mut body, &mut para, &mut in_quote);
            continue;
        }
        if let Some((level, htext)) = md_heading(line) {
            if level == 1 && !body.is_empty() {
                flush_chapter!();
            }
            flush_para(&mut body, &mut para);
            close_list(&mut body, &mut in_list);
            close_quote(&mut body, &mut para, &mut in_quote);
            let inline = md_inline(htext);
            if level == 1 && b.title.is_empty() {
                b.title = strip_angle(htext).trim_matches(ws).to_string();
            }
            if level == 1 {
                title = htext.trim_matches(ws).to_string();
            }
            body.push_str(&format!("<h{level}>{inline}</h{level}>"));
            continue;
        }
        if md_rule(line) {
            flush_para(&mut body, &mut para);
            close_list(&mut body, &mut in_list);
            body.push_str("<hr/>");
            continue;
        }
        if let Some((numbered, item)) = md_list(line) {
            flush_para(&mut body, &mut para);
            let want = if numbered { "ol" } else { "ul" };
            if in_list != want {
                close_list(&mut body, &mut in_list);
                body.push('<');
                body.push_str(want);
                body.push('>');
                in_list = want;
            }
            body.push_str("<li>");
            body.push_str(&md_inline(item));
            body.push_str("</li>");
            continue;
        }
        let left = line.trim_start_matches(' ');
        if let Some(q) = left.strip_prefix('>') {
            if !in_quote {
                flush_para(&mut body, &mut para);
                body.push_str("<blockquote>");
                in_quote = true;
            }
            para.push_str(q);
            para.push(' ');
            continue;
        }
        para.push_str(line);
        para.push(' ');
        if body.len() > TEXT_CHUNK {
            flush_chapter!();
        }
    }
    if in_code {
        body.push_str("</code></pre>");
    }
    flush_para(&mut body, &mut para);
    close_list(&mut body, &mut in_list);
    close_quote(&mut body, &mut para, &mut in_quote);
    b.add_chapter(&title, &body);
    b
}

// ---------------------------------------------------------------- web pages

/// A converter's sanitiser environment that stores the pictures a page carries as data.
pub(super) struct DataImages<'a> {
    pub book: &'a mut Conv,
}

impl Env for DataImages<'_> {
    fn image(&mut self, src: &str, _: usize) -> Option<String> {
        if !src.starts_with("data:image/") {
            return None;
        }
        let (_, payload) = src.split_once(";base64,")?;
        if payload.len() > MAX_IMAGE * 2 {
            return None;
        }
        let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        let data = b64_decode(&clean)?;
        let name = self.book.add_image(data);
        if name.is_empty() { None } else { Some(format!("images/{name}")) }
    }
}

/// Reads a web page as a book. Pictures come along only when they are inside the page as data; a
/// page's outside links for images never load.
pub(super) fn from_html(data: &[u8]) -> Conv {
    let text = decode_text(data);
    let mut b = Conv::default();
    if let Some(t) = page_title(&text) {
        b.title = t;
    }
    if let Some(a) = meta_author(&text) {
        b.author = a;
    }
    let title = b.title.clone();
    let body = sanitize(&text, &mut DataImages { book: &mut b }, MAX_BOOK_TEXT);
    b.add_chapter(&title, &body);
    b
}

/// `(?is)<title[^>]*>(.{0,500}?)</title>`.
fn page_title(text: &str) -> Option<String> {
    let mut lx = Lexer::new(text, false);
    while let Some(t) = lx.next() {
        if let Tok::Start { name, .. } = t {
            if name.eq_ignore_ascii_case("title") {
                let content = lx.raw_text("title");
                if content.chars().count() > 500 {
                    return None;
                }
                return Some(unescape(content).trim().to_string());
            }
        }
    }
    None
}

/// `(?is)<meta\s+name=["']?author["']?\s+content=["']([^"']{0,300})["']`.
fn meta_author(text: &str) -> Option<String> {
    for t in Lexer::new(text, false) {
        if let Tok::Start { name, attrs, .. } = t {
            if name.eq_ignore_ascii_case("meta") && attr_ci(&attrs, "name").is_some_and(|n| n.eq_ignore_ascii_case("author")) {
                let c = attr_ci(&attrs, "content")?;
                if c.chars().count() <= 300 && !c.contains(['"', '\'']) {
                    return Some(unescape(&c).trim().to_string());
                }
                return None;
            }
        }
    }
    None
}
