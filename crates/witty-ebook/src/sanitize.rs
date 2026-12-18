//! The sanitiser: markup in however broken it is, only what is allowed out. It is a port of the Go
//! server's sanitiser on a small tokenizer of its own rather than a full HTML 5 parser, which would
//! cost low-end machines more than it is worth here.
//!
//! What matters for safety holds whatever the tree: the output is built only from an allow list of
//! elements and attributes, every text and value is escaped, every tag it opens is closed, and the
//! elements whose contents are active are dropped with those contents. What differs from a browser's
//! parser is how badly broken markup is repaired (misnested formatting, text inside a table).
//! Differences from the Go sanitiser: see PORT.md.

use crate::limits::{MAX_BOOK_TEXT, MAX_DEPTH};
use crate::markup::{Attr, Lexer, Tok, attr_ci, push_xml_text, unescape, xml_text};

/// What a sanitised chapter needs to know about the book it is in.
pub(crate) trait Env {
    /// The `src` to write for a picture the markup names (`None` drops the picture). `used` is how
    /// much of the output is taken so far.
    fn image(&mut self, src: &str, used: usize) -> Option<String>;
    /// Keep links inside the book: an href that starts with `#` stays, and ids are kept.
    fn anchors(&self) -> bool {
        true
    }
    /// A link that is not to the web or a `#` target (a page of the book): the address to write.
    fn link(&mut self, _href: &str) -> Option<String> {
        None
    }
    /// A chapter of a real EPUB keeps what styles it: classes, style attributes and style sheets.
    fn rich(&self) -> bool {
        false
    }
    /// A style sheet the markup links to.
    fn stylesheet(&mut self, _href: &str) {}
    /// A `<style>` element's text.
    fn style_block(&mut self, _css: &str) {}
    /// A `style` attribute, cleaned (`None` drops it).
    fn style_attr(&mut self, _css: &str) -> Option<String> {
        None
    }
}

/// An environment with no pictures and no ids or `#` links.
pub(crate) struct Plain;
impl Env for Plain {
    fn image(&mut self, _: &str, _: usize) -> Option<String> {
        None
    }
    fn anchors(&self) -> bool {
        false
    }
}

/// An environment for text the converters made: its `images/<name>` pictures stay as they are.
pub(crate) struct Pass;
impl Env for Pass {
    fn image(&mut self, src: &str, _: usize) -> Option<String> {
        let name = src.strip_prefix("images/")?;
        if name.is_empty() || name.contains(['/', '\\']) {
            return None;
        }
        Some(format!("images/{name}"))
    }
    fn anchors(&self) -> bool {
        false
    }
}

/// An element that is kept, by its lower-case name.
fn allowed(name: &str) -> Option<&'static str> {
    const TAGS: &[&str] = &[
        "p",
        "br",
        "hr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "b",
        "strong",
        "i",
        "em",
        "u",
        "s",
        "strike",
        "del",
        "ins",
        "small",
        "sub",
        "sup",
        "span",
        "div",
        "blockquote",
        "pre",
        "code",
        "q",
        "cite",
        "abbr",
        "ul",
        "ol",
        "li",
        "dl",
        "dt",
        "dd",
        "table",
        "thead",
        "tbody",
        "tfoot",
        "tr",
        "td",
        "th",
        "caption",
        "a",
        "img",
        "figure",
        "figcaption",
        "section",
        "article",
        "aside",
        "header",
        "footer",
        "center",
        "ruby",
        "rt",
        "rp",
        "mark",
        "kbd",
        "var",
        "samp",
        "big",
        "tt",
    ];
    TAGS.iter().find(|t| **t == name).copied()
}

/// Elements with text for content that isn't text for a reader, and may be active: their insides
/// are not even looked at.
fn raw_text(name: &str) -> bool {
    matches!(name, "script" | "style" | "textarea" | "title" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" | "plaintext")
}

/// Elements dropped with everything inside them.
fn dropped(name: &str) -> bool {
    matches!(
        name,
        "object"
            | "applet"
            | "frameset"
            | "svg"
            | "math"
            | "form"
            | "button"
            | "select"
            | "audio"
            | "video"
            | "canvas"
            | "template"
            | "marquee"
            | "dialog"
    )
}

/// Elements with no content that are dropped.
fn void_dropped(name: &str) -> bool {
    matches!(
        name,
        "meta"
            | "link"
            | "input"
            | "base"
            | "source"
            | "track"
            | "embed"
            | "bgsound"
            | "frame"
            | "param"
            | "area"
            | "col"
            | "keygen"
            | "wbr"
            | "basefont"
    )
}

fn is_void(name: &str) -> bool {
    matches!(name, "br" | "hr" | "img")
}

/// A scope boundary for closing a paragraph or an element by its end tag.
fn cell_barrier(name: &str) -> bool {
    matches!(name, "table" | "td" | "th" | "caption")
}

fn closes_p(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "center"
            | "dl"
            | "div"
            | "figcaption"
            | "figure"
            | "footer"
            | "header"
            | "ol"
            | "p"
            | "section"
            | "ul"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "pre"
            | "hr"
            | "table"
            | "li"
            | "dd"
            | "dt"
    )
}

fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

struct San<'e, 'o> {
    out: &'o mut String,
    stack: Vec<&'static str>,
    env: &'e mut dyn Env,
}

impl San<'_, '_> {
    fn pop_to(&mut self, idx: usize) {
        while self.stack.len() > idx {
            if let Some(n) = self.stack.pop() {
                self.out.push_str("</");
                self.out.push_str(n);
                self.out.push('>');
            }
        }
    }

    /// Pops through the nearest open element of one of `names`, if one is open before a node of
    /// `stop`.
    fn close_nearest(&mut self, names: &[&str], stop: &dyn Fn(&str) -> bool) {
        for k in (0..self.stack.len()).rev() {
            let n = self.stack[k];
            if names.contains(&n) {
                self.pop_to(k);
                return;
            }
            if stop(n) {
                return;
            }
        }
    }

    /// What a start tag closes before it opens.
    fn imply(&mut self, tag: &str) {
        if closes_p(tag) {
            self.close_nearest(&["p"], &cell_barrier);
        }
        match tag {
            t if is_heading(t) => {
                if self.stack.last().is_some_and(|n| is_heading(n)) {
                    self.pop_to(self.stack.len() - 1);
                }
            }
            "li" => self.close_nearest(&["li"], &|n| matches!(n, "ul" | "ol" | "table" | "td" | "th")),
            "dd" | "dt" => self.close_nearest(&["dd", "dt"], &|n| matches!(n, "dl" | "table" | "td" | "th")),
            "td" | "th" => self.close_nearest(&["td", "th"], &|n| matches!(n, "tr" | "table")),
            "tr" => self.close_nearest(&["tr"], &|n| matches!(n, "table" | "thead" | "tbody" | "tfoot")),
            "thead" | "tbody" | "tfoot" => self.close_nearest(&["thead", "tbody", "tfoot"], &|n| n == "table"),
            "a" => self.close_nearest(&["a"], &cell_barrier),
            "rt" | "rp" => {
                if self.stack.last().is_some_and(|n| matches!(*n, "rt" | "rp")) {
                    self.pop_to(self.stack.len() - 1);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: &'static str) {
        let table_part = matches!(tag, "td" | "th" | "tr" | "thead" | "tbody" | "tfoot" | "caption");
        for k in (0..self.stack.len()).rev() {
            let n = self.stack[k];
            if n == tag {
                self.pop_to(k);
                return;
            }
            let barrier = if tag == "table" {
                false
            } else if table_part {
                n == "table"
            } else {
                cell_barrier(n)
            };
            if barrier {
                return;
            }
        }
        if tag == "p" {
            self.out.push_str("<p></p>");
        }
    }
}

/// Parses markup however broken it is and writes back only what is allowed. The result is
/// well-formed: every tag is closed and every value escaped. At most `max_out` bytes are written
/// (a little over, to close what is open); the rest of the markup is dropped.
pub(crate) fn sanitize(markup: &str, env: &mut dyn Env, max_out: usize) -> String {
    let mut markup = markup;
    if markup.len() > MAX_BOOK_TEXT {
        let mut n = MAX_BOOK_TEXT;
        while !markup.is_char_boundary(n) {
            n -= 1;
        }
        markup = &markup[..n];
    }
    let mut out = String::with_capacity(markup.len().min(1 << 20));
    let mut lx = Lexer::new(markup, false);
    let mut san = San { out: &mut out, stack: Vec::new(), env };
    // The element being dropped with its contents, and how many of its kind are open inside it.
    let mut skip: Option<(String, usize)> = None;
    while let Some(tok) = lx.next() {
        if san.out.len() >= max_out {
            break;
        }
        match tok {
            Tok::Text(raw) | Tok::CData(raw) => {
                if skip.is_none() {
                    push_xml_text(san.out, &unescape(raw));
                }
            }
            Tok::Start { name, attrs, self_closing } => {
                let lname = name.to_ascii_lowercase();
                if raw_text(&lname) {
                    let content = lx.raw_text(&lname);
                    if skip.is_none() && lname == "style" && san.env.rich() {
                        san.env.style_block(content);
                    }
                    continue;
                }
                if let Some((n, depth)) = skip.as_mut() {
                    if *n == lname && !self_closing {
                        *depth += 1;
                    }
                    continue;
                }
                if void_dropped(&lname) {
                    if lname == "link" && san.env.rich() {
                        let rel = attr_ci(&attrs, "rel").unwrap_or_default().to_ascii_lowercase();
                        if rel.split_whitespace().any(|r| r == "stylesheet") {
                            if let Some(h) = attr_ci(&attrs, "href") {
                                san.env.stylesheet(h.trim());
                            }
                        }
                    }
                    continue;
                }
                if dropped(&lname) {
                    if !(self_closing && matches!(lname.as_str(), "svg" | "math")) {
                        skip = Some((lname, 1));
                    }
                    continue;
                }
                let Some(tag) = allowed(&lname) else { continue };
                if san.stack.len() >= MAX_DEPTH {
                    // Too deep: the element and all that is inside it is dropped.
                    if !is_void(tag) {
                        skip = Some((lname, 1));
                    }
                    continue;
                }
                san.imply(tag);
                let mut attrs_out = String::new();
                if !write_attrs(&mut san, tag, &attrs, &mut attrs_out) {
                    continue; // a picture with nothing to show leaves nothing behind
                }
                if is_void(tag) {
                    san.out.push('<');
                    san.out.push_str(tag);
                    san.out.push_str(&attrs_out);
                    san.out.push_str("/>");
                } else {
                    san.out.push('<');
                    san.out.push_str(tag);
                    san.out.push_str(&attrs_out);
                    san.out.push('>');
                    san.stack.push(tag);
                }
            }
            Tok::End { name } => {
                let lname = name.to_ascii_lowercase();
                if let Some((n, depth)) = skip.as_mut() {
                    if *n == lname {
                        *depth -= 1;
                        if *depth == 0 {
                            skip = None;
                        }
                    }
                    continue;
                }
                if lname == "br" {
                    san.out.push_str("<br/>");
                    continue;
                }
                if let Some(tag) = allowed(&lname) {
                    if !is_void(tag) {
                        san.end(tag);
                    }
                }
            }
        }
    }
    san.pop_to(0);
    out
}

fn digits(v: &str, max: usize) -> bool {
    !v.is_empty() && v.len() <= max && v.bytes().all(|c| c.is_ascii_digit())
}

fn has_scheme(href: &str) -> bool {
    let h: String = href.chars().filter(|c| !c.is_ascii_control() && !c.is_whitespace()).collect();
    match h.find([':', '/', '?', '#']) {
        Some(i) => h.as_bytes()[i] == b':',
        None => false,
    }
}

/// Writes an element's allowed attributes; false for a picture that is dropped.
fn write_attrs(san: &mut San<'_, '_>, tag: &str, attrs: &[Attr<'_>], out: &mut String) -> bool {
    let get = |k: &str| attr_ci(attrs, k);
    let rich = san.env.rich();
    let anchors = san.env.anchors();
    let mut wrote_id = false;
    match tag {
        "a" => {
            let href = get("href").unwrap_or_default();
            let t = href.trim();
            let low = t.to_ascii_lowercase();
            if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("mailto:") {
                out.push_str(" href=\"");
                out.push_str(&xml_text(t));
                out.push('"');
            } else if anchors && href.starts_with('#') && href.len() < 200 {
                out.push_str(" href=\"");
                out.push_str(&xml_text(&href));
                out.push('"');
            } else if rich && !t.is_empty() && !has_scheme(t) && !t.starts_with("//") && t.len() < 1000 {
                if let Some(l) = san.env.link(t) {
                    out.push_str(" href=\"");
                    out.push_str(&xml_text(&l));
                    out.push('"');
                }
            }
            if anchors {
                if let Some(n) = get("name") {
                    if !n.is_empty() && n.len() < 100 && get("id").is_none_or(|i| i.is_empty()) {
                        out.push_str(" id=\"");
                        out.push_str(&xml_text(&n));
                        out.push('"');
                        wrote_id = true;
                    }
                }
            }
        }
        "img" => {
            let mut src = get("src").unwrap_or_default();
            if src.is_empty() {
                if let Some(r) = get("recindex") {
                    if !r.is_empty() {
                        src = format!("recindex:{r}");
                    }
                }
            }
            let used = san.out.len();
            let Some(s) = (if src.is_empty() { None } else { san.env.image(src.trim(), used) }) else { return false };
            out.push_str(" src=\"");
            out.push_str(&xml_text(&s));
            out.push_str("\" alt=\"");
            out.push_str(&xml_text(&get("alt").unwrap_or_default()));
            out.push('"');
            if rich {
                for k in ["width", "height"] {
                    if let Some(v) = get(k).filter(|v| digits(v, 5)) {
                        out.push_str(&format!(" {k}=\"{v}\""));
                    }
                }
            }
        }
        "td" | "th" => {
            for k in ["colspan", "rowspan"] {
                if let Some(v) = get(k).filter(|v| digits(v, 3)) {
                    out.push_str(&format!(" {k}=\"{v}\""));
                }
            }
        }
        _ => {}
    }
    if anchors && !wrote_id {
        if let Some(id) = get("id") {
            if !id.is_empty() && id.len() < 100 {
                out.push_str(" id=\"");
                out.push_str(&xml_text(&id));
                out.push('"');
            }
        }
    }
    if let Some(v) = get("lang").filter(|v| !v.is_empty() && v.len() < 20) {
        out.push_str(" lang=\"");
        out.push_str(&xml_text(&v));
        out.push('"');
    }
    if rich {
        for k in ["epub:type", "role"] {
            if let Some(v) = get(k) {
                let v = v.trim();
                if !v.is_empty() && v.len() < 200 && v.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b' ' | b'-' | b'_' | b':'))
                {
                    out.push_str(&format!(" {k}=\"{v}\""));
                }
            }
        }
        if let Some(c) = get("class").filter(|c| !c.trim().is_empty() && c.len() < 300) {
            out.push_str(" class=\"");
            out.push_str(&xml_text(c.trim()));
            out.push('"');
        }
        if let Some(d) = get("dir") {
            let d = d.trim().to_ascii_lowercase();
            if matches!(d.as_str(), "ltr" | "rtl" | "auto") {
                out.push_str(&format!(" dir=\"{d}\""));
            }
        }
        if let Some(st) = get("style") {
            if st.len() < 4000 {
                if let Some(css) = san.env.style_attr(&st) {
                    if !css.is_empty() {
                        out.push_str(" style=\"");
                        out.push_str(&xml_text(&css));
                        out.push('"');
                    }
                }
            }
        }
    }
    true
}
