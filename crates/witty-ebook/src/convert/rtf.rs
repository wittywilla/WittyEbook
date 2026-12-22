//! Rich Text: its paragraphs, bold and italics, and the title and author from its information
//! block. Everything else in the format (fonts, colours, embedded objects and pictures) is passed
//! over.

use super::Conv;
use crate::limits::MAX_PLAIN_INPUT;
use crate::markup::{cp1252_char, push_xml_text};
use crate::sanitize::{Plain, sanitize};

/// Groups nested deeper than this are hostile, not a document.
const MAX_GROUPS: usize = 512;
/// The longest an information field (title, author) is kept, in bytes.
const MAX_FIELD: usize = 1000;

#[derive(Clone, Default)]
struct State {
    skip: bool,
    /// The information field being read ("title", "author" or "").
    dest: &'static str,
}

struct Reader<'a> {
    data: &'a [u8],
    body: String,
    para: String,
    title: String,
    author: String,
    field: String,
    stack: Vec<State>,
    cur: State,
    uc_skip: usize,
    open_b: bool,
    open_i: bool,
}

/// RTF destinations whose contents aren't text of the document.
const SKIPPED: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "pict",
    "object",
    "header",
    "footer",
    "headerl",
    "headerr",
    "footerl",
    "footerr",
    "footnote",
    "themedata",
    "generator",
    "datastore",
    "latentstyles",
    "listtable",
    "listoverridetable",
    "revtbl",
    "rsidtbl",
    "xmlnstbl",
    "mmathPr",
    "wgrffmtfilter",
    "pgptbl",
    "fldinst",
    "operator",
    "creatim",
    "revtim",
    "printim",
    "buptim",
];

pub(super) fn from_rtf(data: &[u8]) -> Conv {
    let mut r = Reader {
        data,
        body: String::new(),
        para: String::new(),
        title: String::new(),
        author: String::new(),
        field: String::new(),
        stack: Vec::new(),
        cur: State::default(),
        uc_skip: 1,
        open_b: false,
        open_i: false,
    };
    r.run();
    r.end_para();
    let mut b = Conv { title: r.title.clone(), author: r.author.clone(), ..Conv::default() };
    // Whatever the markers did, the result goes through the sanitiser, which balances it.
    let body = sanitize(&r.body, &mut Plain, crate::limits::MAX_BOOK_TEXT);
    b.add_chapter("", &body);
    b
}

fn hex_pair(a: u8, b: u8) -> Option<u8> {
    let h = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    Some(h(a)? << 4 | h(b)?)
}

impl Reader<'_> {
    fn run(&mut self) {
        let d = self.data;
        let mut i = 0;
        while i < d.len() {
            match d[i] {
                b'{' => {
                    if self.stack.len() < MAX_GROUPS {
                        self.stack.push(self.cur.clone());
                    }
                    i += 1;
                }
                b'}' => {
                    self.set_bold(false);
                    self.set_italic(false);
                    if let Some(prev) = self.stack.pop() {
                        // The field ends with the group that began it.
                        if !self.cur.dest.is_empty() && (self.stack.is_empty() || prev.dest != self.cur.dest) {
                            self.end_field();
                        }
                        self.cur = prev;
                    }
                    i += 1;
                }
                b'\\' => i = self.control(i + 1),
                b'\r' | b'\n' => i += 1,
                _ => {
                    let mut j = i;
                    while j < d.len() && !matches!(d[j], b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                        j += 1;
                    }
                    let s = String::from_utf8_lossy(&d[i..j]).into_owned();
                    self.text(&s);
                    i = j;
                }
            }
        }
    }

    fn control(&mut self, i: usize) -> usize {
        let d = self.data;
        let Some(&c) = d.get(i) else { return i };
        if !c.is_ascii_alphabetic() {
            match c {
                b'\'' => {
                    if i + 2 < d.len() {
                        if let Some(v) = hex_pair(d[i + 1], d[i + 2]) {
                            self.text(&cp1252_char(v));
                        }
                        return i + 3;
                    }
                    return d.len();
                }
                b'*' => self.cur.skip = true,
                b'~' => self.text(" "),
                b'_' => self.text("-"),
                b'\\' | b'{' | b'}' => self.text(&(c as char).to_string()),
                b'\r' | b'\n' => self.end_para(),
                _ => {}
            }
            return i + 1;
        }
        let mut j = i;
        while j < d.len() && d[j].is_ascii_alphabetic() && j - i < 32 {
            j += 1;
        }
        let word = String::from_utf8_lossy(&d[i..j]).into_owned();
        let neg = d.get(j) == Some(&b'-');
        if neg {
            j += 1;
        }
        let mut n: i64 = 0;
        let mut has_num = false;
        while j < d.len() && d[j].is_ascii_digit() && n < 1 << 24 {
            n = n * 10 + i64::from(d[j] - b'0');
            has_num = true;
            j += 1;
        }
        if neg {
            n = -n;
        }
        if d.get(j) == Some(&b' ') {
            j += 1;
        }
        let on = !has_num || n != 0;
        let w = word.as_str();
        match w {
            _ if SKIPPED.contains(&w) => self.cur.skip = true,
            "info" => self.cur.skip = false,
            "title" => {
                self.cur.dest = "title";
                self.field.clear();
            }
            "author" => {
                self.cur.dest = "author";
                self.field.clear();
            }
            "par" | "line" | "sect" | "page" => self.end_para(),
            "tab" => self.text("\t"),
            "emdash" => self.text("\u{2014}"),
            "endash" => self.text("\u{2013}"),
            "lquote" => self.text("\u{2018}"),
            "rquote" => self.text("\u{2019}"),
            "ldblquote" => self.text("\u{201C}"),
            "rdblquote" => self.text("\u{201D}"),
            "bullet" => self.text("\u{2022}"),
            "b" => self.set_bold(on),
            "i" => self.set_italic(on),
            "plain" => {
                self.set_bold(false);
                self.set_italic(false);
            }
            "uc" if has_num && (0..16).contains(&n) => self.uc_skip = n as usize,
            "u" if has_num => {
                let u = if n < 0 { n + 65536 } else { n };
                let ch = u32::try_from(u).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}');
                self.text(&ch.to_string());
                // The fallback characters that follow are for readers without Unicode.
                for _ in 0..self.uc_skip {
                    if j >= d.len() {
                        break;
                    }
                    if d[j] == b'\\' && j + 3 < d.len() && d[j + 1] == b'\'' {
                        j += 4;
                    } else if matches!(d[j], b'{' | b'}' | b'\\') {
                        break;
                    } else {
                        j += 1;
                    }
                }
            }
            _ => {}
        }
        j
    }

    fn text(&mut self, s: &str) {
        if !self.cur.dest.is_empty() {
            if self.field.len() < MAX_FIELD {
                self.field.push_str(s);
            }
            return;
        }
        if self.cur.skip {
            return;
        }
        if self.para.len() + self.body.len() > MAX_PLAIN_INPUT as usize {
            return;
        }
        push_xml_text(&mut self.para, s);
    }

    fn end_field(&mut self) {
        let v = self.field.trim().to_string();
        match self.cur.dest {
            "title" => self.title = v,
            "author" => self.author = v,
            _ => {}
        }
        self.field.clear();
    }

    fn set_bold(&mut self, on: bool) {
        if on != self.open_b && self.cur.dest.is_empty() && !self.cur.skip {
            self.para.push_str(if on { "<b>" } else { "</b>" });
            self.open_b = on;
        }
    }

    fn set_italic(&mut self, on: bool) {
        if on != self.open_i && self.cur.dest.is_empty() && !self.cur.skip {
            self.para.push_str(if on { "<i>" } else { "</i>" });
            self.open_i = on;
        }
    }

    fn end_para(&mut self) {
        if self.open_i {
            self.para.push_str("</i>");
            self.open_i = false;
        }
        if self.open_b {
            self.para.push_str("</b>");
            self.open_b = false;
        }
        let p = self.para.trim().to_string();
        self.para.clear();
        if !p.is_empty() {
            self.body.push_str("<p>");
            self.body.push_str(&p);
            self.body.push_str("</p>");
        }
    }
}
