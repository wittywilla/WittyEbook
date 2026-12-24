//! The sanitiser: markup in however broken it is, only what is allowed out. Structure is the job of
//! `ammonia` (the html5ever parser, so badly nested markup is rebuilt the way a browser rebuilds
//! it): the output is built only from an allow list of elements and attributes, every text and
//! value is escaped, and the elements whose contents are active are dropped with those contents.
//!
//! What a book's environment decides (where a picture comes from, where a link goes, what a style
//! says) is asked of it before the markup is cleaned, for each value the markup has, by a pass of
//! the crate's own tokenizer; the cleaner then keeps a value only if the environment gave it an
//! answer.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::limits::{MAX_BOOK_TEXT, MAX_DEPTH};
use crate::markup::{Attr, Lexer, Tok, attr_ci};

/// What a sanitised chapter needs to know about the book it is in.
pub(crate) trait Env {
    /// The `src` to write for a picture the markup names (`None` drops the picture).
    fn image(&mut self, src: &str) -> Option<String>;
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
    fn image(&mut self, _: &str) -> Option<String> {
        None
    }
    fn anchors(&self) -> bool {
        false
    }
}

/// An environment for text the converters made: its `images/<name>` pictures stay as they are.
pub(crate) struct Pass;
impl Env for Pass {
    fn image(&mut self, src: &str) -> Option<String> {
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

/// The elements that are kept, by their lower-case names.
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

/// Elements dropped with everything inside them.
const DROPPED: &[&str] = &[
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "plaintext",
    "object",
    "applet",
    "frameset",
    "frame",
    "svg",
    "math",
    "form",
    "button",
    "select",
    "option",
    "audio",
    "video",
    "canvas",
    "template",
    "marquee",
    "dialog",
    "head",
    "embed",
    "datalist",
    "map",
];

/// Elements that nest without limit when markup says so: a chain of them past `MAX_DEPTH` ends the input there
/// (the elements that close each other, like `p` and `li`, are not counted).
fn nests(name: &str) -> bool {
    !matches!(
        name,
        "p" | "li" | "dd" | "dt" | "tr" | "td" | "th" | "br" | "hr" | "img" | "rt" | "rp" | "thead" | "tbody" | "tfoot" | "caption"
    )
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

/// What the environment said of the values the markup has.
#[derive(Default)]
struct Answers {
    /// A picture's `src` (or `recindex:<n>`), to what is written.
    images: HashMap<String, Option<String>>,
    /// A link inside the book, to the path written.
    links: HashMap<String, Option<String>>,
    /// A `style` attribute, cleaned.
    styles: HashMap<String, Option<String>>,
}

/// The longest stretch of text left whole: past it a break (an empty comment, which the cleaner drops) is put in. The
/// serialiser looks ahead to the next `<` or `>` for every `&` or non-breaking space it escapes, so one long text
/// without them takes time as the square of its length.
const TEXT_CHUNK: usize = 512;

/// The longest value kept for an attribute that is not looked up (the serialiser has the same cost on values).
const MAX_ATTR_VALUE: usize = 4096;

/// Where in `t` (a text starting at `start` in `s`) breaks go: every `TEXT_CHUNK` bytes or a little more, never
/// inside a character or a character reference (`s` has only whole ones, each starting at an `&`).
fn text_breaks(s: &str, start: usize, t: &str, breaks: &mut Vec<usize>) {
    let b = s.as_bytes();
    let end = start + t.len();
    let mut p = start + TEXT_CHUNK;
    while p < end {
        let open = |i: usize| b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'#' || b[i - 1] == b'&';
        if s.is_char_boundary(p) && (b[p] == b'&' || !open(p)) {
            breaks.push(p);
            p += TEXT_CHUNK;
        } else {
            p += 1;
        }
    }
}

/// The markup up to where elements that nest have gone `MAX_DEPTH` deep, the environment's answers to
/// what is in it, in the order the markup has them, and where long texts are to be broken.
fn ask(markup: &str, env: &mut dyn Env) -> (usize, Answers, Vec<usize>) {
    let rich = env.rich();
    let anchors = env.anchors();
    let mut ans = Answers::default();
    let mut lx = Lexer::new(markup, false);
    let mut depth = 0usize;
    let mut open: Vec<String> = Vec::new();
    let mut cut = markup.len();
    let mut breaks = Vec::new();
    loop {
        let before = lx.position();
        let Some(tok) = lx.next() else { break };
        match tok {
            Tok::Start { name, attrs, self_closing } => {
                let lname = name.to_ascii_lowercase();
                if matches!(
                    lname.as_str(),
                    "script" | "style" | "textarea" | "title" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" | "plaintext"
                ) {
                    let content = lx.raw_text(&lname);
                    if lname == "style" && rich {
                        env.style_block(content);
                    }
                    continue;
                }
                if lname == "link" && rich {
                    let rel = attr_ci(&attrs, "rel").unwrap_or_default().to_ascii_lowercase();
                    if rel.split_whitespace().any(|r| r == "stylesheet") {
                        if let Some(h) = attr_ci(&attrs, "href") {
                            env.stylesheet(h.trim());
                        }
                    }
                    continue;
                }
                if nests(&lname) && !self_closing {
                    if depth >= MAX_DEPTH {
                        cut = before.min(cut);
                        break;
                    }
                    depth += 1;
                    open.push(lname.clone());
                }
                remember(&lname, &attrs, env, &mut ans, rich, anchors);
            }
            Tok::Text(t) => {
                if t.len() > TEXT_CHUNK {
                    text_breaks(markup, lx.position() - t.len(), t, &mut breaks);
                }
            }
            Tok::End { name } => {
                let lname = name.to_ascii_lowercase();
                if let Some(k) = open.iter().rposition(|n| *n == lname) {
                    depth = depth.saturating_sub(open.len() - k);
                    open.truncate(k);
                }
            }
            _ => {}
        }
    }
    (cut, ans, breaks)
}

/// Asks the environment about one element's values.
fn remember(tag: &str, attrs: &[Attr<'_>], env: &mut dyn Env, ans: &mut Answers, rich: bool, anchors: bool) {
    let get = |k: &str| attr_ci(attrs, k);
    match tag {
        "img" => {
            let mut src = get("src").unwrap_or_default();
            if src.is_empty() {
                if let Some(r) = get("recindex").filter(|r| !r.is_empty()) {
                    src = format!("recindex:{r}");
                }
            }
            if !src.is_empty() && !ans.images.contains_key(&src) {
                let a = env.image(src.trim());
                ans.images.insert(src, a);
            }
        }
        "a" if rich => {
            let href = get("href").unwrap_or_default();
            let t = href.trim();
            let low = t.to_ascii_lowercase();
            let web = low.starts_with("http://") || low.starts_with("https://") || low.starts_with("mailto:");
            let own = anchors && href.starts_with('#');
            let unusable = web || own || t.is_empty() || has_scheme(t) || t.starts_with("//") || t.len() >= 1000;
            if !unusable {
                if let std::collections::hash_map::Entry::Vacant(v) = ans.links.entry(href.clone()) {
                    let a = env.link(t);
                    v.insert(a);
                }
            }
        }
        _ => {}
    }
    if rich {
        if let Some(st) = get("style").filter(|s| s.len() < 4000) {
            if let std::collections::hash_map::Entry::Vacant(v) = ans.styles.entry(st) {
                let a = env.style_attr(v.key()).filter(|c| !c.is_empty());
                v.insert(a);
            }
        }
    }
}

/// Parses markup however broken it is and writes back only what is allowed. The result is
/// well-formed: every tag is closed and every value escaped. The markup is read up to `max_out`
/// bytes (the output is never more than that and a little more for what is closed); the rest
/// is dropped.
pub(crate) fn sanitize(markup: &str, env: &mut dyn Env, max_out: usize) -> String {
    let mut n = markup.len().min(MAX_BOOK_TEXT).min(max_out);
    while !markup.is_char_boundary(n) {
        n -= 1;
    }
    let markup = &markup[..n];
    let tamed = tame_ampersands(markup);
    let (cut, ans, breaks) = ask(&tamed, env);
    let mut n = cut.min(tamed.len());
    while !tamed.is_char_boundary(n) {
        n -= 1;
    }
    let mut broken = String::with_capacity(n + breaks.len() * 7);
    let mut from = 0;
    for &at in breaks.iter().take_while(|&&at| at < n) {
        broken.push_str(&tamed[from..at]);
        broken.push_str("<!---->");
        from = at;
    }
    broken.push_str(&tamed[from..n]);
    let (rich, anchors) = (env.rich(), env.anchors());
    let ans = std::sync::Arc::new(ans);
    let mut b = ammonia::Builder::empty();
    b.tags(TAGS.iter().copied().collect());
    b.clean_content_tags(DROPPED.iter().copied().collect());
    let mut generic: HashSet<&str> = HashSet::from(["lang"]);
    if anchors {
        generic.insert("id");
    }
    if rich {
        generic.extend(["class", "style", "epub:type", "role", "dir"]);
    }
    b.generic_attributes(generic);
    let mut per: HashMap<&str, HashSet<&str>> = HashMap::new();
    per.insert("a", HashSet::from(["href", "name"]));
    per.insert("img", HashSet::from(["src", "alt", "recindex", "width", "height"]));
    per.insert("td", HashSet::from(["colspan", "rowspan"]));
    per.insert("th", HashSet::from(["colspan", "rowspan"]));
    b.tag_attributes(per);
    b.url_schemes(HashSet::from(["http", "https", "mailto", "data", "images", "wkres", "recindex", "kindle"]));
    b.url_relative(ammonia::UrlRelative::PassThrough);
    b.link_rel(None);
    b.strip_comments(true);
    let filter_ans = ans.clone();
    b.attribute_filter(move |tag, attr, value| allow(&filter_ans, anchors, rich, tag, attr, value));
    let cleaned = b.clean(&broken).to_string();
    finish_tags(&cleaned, &ans)
}

/// What an attribute may be, and what it becomes: nothing leaves out the attribute.
fn allow<'u>(filter_ans: &Answers, anchors: bool, rich: bool, tag: &str, attr: &str, value: &'u str) -> Option<Cow<'u, str>> {
    let v = value.trim();
    match (tag, attr) {
        ("a", "href") => {
            let low = v.to_ascii_lowercase();
            if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("mailto:") {
                (v.len() <= MAX_ATTR_VALUE).then(|| Cow::Owned(v.to_owned()))
            } else if anchors && value.starts_with('#') && value.len() < 200 {
                Some(Cow::Owned(value.to_owned()))
            } else if rich {
                filter_ans.links.get(value).cloned().flatten().map(Cow::Owned)
            } else {
                None
            }
        }
        ("a", "name") => (anchors && !v.is_empty() && v.len() < 100).then(|| Cow::Owned(v.to_owned())),
        ("img", "src") => filter_ans.images.get(value).cloned().flatten().map(Cow::Owned),
        ("img", "recindex") => filter_ans.images.contains_key(&format!("recindex:{value}")).then(|| Cow::Owned(value.to_owned())),
        ("img", "width" | "height") => (rich && digits(value, 5)).then(|| Cow::Owned(value.to_owned())),
        (_, "colspan" | "rowspan") => digits(value, 3).then(|| Cow::Owned(value.to_owned())),
        (_, "id") => (!value.is_empty() && value.len() < 100).then(|| Cow::Owned(value.to_owned())),
        (_, "lang") => (!value.is_empty() && value.len() < 20).then(|| Cow::Owned(value.to_owned())),
        (_, "epub:type" | "role") => {
            (!v.is_empty() && v.len() < 200 && v.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b' ' | b'-' | b'_' | b':')))
                .then(|| Cow::Owned(v.to_owned()))
        }
        (_, "class") => (!v.is_empty() && value.len() < 300).then(|| Cow::Owned(v.to_owned())),
        (_, "dir") => {
            let d = v.to_ascii_lowercase();
            matches!(d.as_str(), "ltr" | "rtl" | "auto").then(|| Cow::Owned(d))
        }
        (_, "style") => filter_ans.styles.get(value).cloned().flatten().map(Cow::Owned),
        _ => (value.len() <= MAX_ATTR_VALUE).then(|| Cow::Owned(value.to_owned())),
    }
}

/// The cleaned markup with what the cleaner can't do alone: a picture named only by `recindex` gets its `src`, a
/// picture with nothing to show is left out, and an anchor's `name` is its `id`.
fn finish_tags(html: &str, ans: &Answers) -> String {
    let mut out = String::with_capacity(html.len());
    let b = html.as_bytes();
    let mut i = 0;
    while i < html.len() {
        let Some(p) = html[i..].find('<') else { break };
        let start = i + p;
        out.push_str(&html[i..start]);
        let rest = &html[start..];
        let is = |name: &str| {
            rest.len() > name.len() + 1
                && rest[1..].starts_with(name)
                && matches!(b[start + 1 + name.len()], b' ' | b'>' | b'/' | b'\n' | b'\t')
        };
        let img = is("img");
        let anchor = is("a");
        if !(img || anchor) {
            out.push('<');
            i = start + 1;
            continue;
        }
        // The end of the tag: the first `>` outside quotes.
        let mut q = 0u8;
        let mut end = None;
        for (k, &c) in rest.as_bytes().iter().enumerate().skip(1) {
            match (q, c) {
                (0, b'"' | b'\'') => q = c,
                (x, y) if x != 0 && x == y => q = 0,
                (0, b'>') => {
                    end = Some(k);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else { break };
        let tag = &rest[..=end];
        if img {
            let has_src = tag.contains(" src=\"");
            if !has_src {
                let rec = tag.split(" recindex=\"").nth(1).and_then(|r| r.split('"').next());
                if let Some(s) = rec.and_then(|r| ans.images.get(&format!("recindex:{r}"))).cloned().flatten() {
                    let mut t = tag.replacen(" recindex=\"", " data-r=\"", 1);
                    t = t.replacen("<img", &format!("<img src=\"{}\"", html_escape::encode_double_quoted_attribute(&s)), 1);
                    out.push_str(&strip_attr(&t, " data-r=\""));
                } else if let Some(alt) = tag.split(" alt=\"").nth(1).and_then(|a| a.split('"').next()) {
                    // A picture the book doesn't have leaves its words.
                    out.push_str(&alt.replace('<', "&lt;").replace('>', "&gt;"));
                }
            } else {
                out.push_str(&strip_attr(tag, " recindex=\""));
            }
        } else if tag.contains(" name=\"") && !tag.contains(" id=\"") {
            out.push_str(&tag.replacen(" name=\"", " id=\"", 1));
        } else {
            out.push_str(&strip_attr(tag, " name=\""));
        }
        i = start + end + 1;
    }
    out.push_str(&html[i.min(html.len())..]);
    out
}

/// A tag without one attribute (written ` name="value"`).
fn strip_attr(tag: &str, prefix: &str) -> String {
    match tag.find(prefix) {
        Some(a) => {
            let v = a + prefix.len();
            match tag[v..].find('"') {
                Some(e) => format!("{}{}", &tag[..a], &tag[v + e + 1..]),
                None => tag.to_owned(),
            }
        }
        None => tag.to_owned(),
    }
}

/// The markup with every `&` that does not begin a whole character reference (a name or number of at most 32 characters, then
/// `;`) written as `&amp;`. The tokenizer then never has to look ahead through a long run of half-written references, so
/// time stays linear in the input; a reference without its `;` shows as the text it is. `&nbsp;`, the one books are full of,
/// becomes the space it stands for, which saves the tokenizer looking up its name each time.
fn tame_ampersands(s: &str) -> Cow<'_, str> {
    let b = s.as_bytes();
    let whole = |at: usize| {
        let rest = &b[at + 1..b.len().min(at + 34)];
        let n = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'#').count();
        n > 0 && rest.get(n) == Some(&b';')
    };
    let space = |at: usize| b[at..].starts_with(b"&nbsp;");
    if !(0..b.len()).any(|i| b[i] == b'&' && (!whole(i) || space(i))) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 16);
    let mut from = 0;
    for i in 0..b.len() {
        if b[i] == b'&' && !whole(i) {
            out.push_str(&s[from..i]);
            out.push_str("&amp;");
            from = i + 1;
        } else if b[i] == b'&' && space(i) {
            out.push_str(&s[from..i]);
            out.push('\u{a0}');
            from = i + 6;
        }
    }
    out.push_str(&s[from..]);
    Cow::Owned(out)
}
