//! Reading tools: the readable text of a chapter, word counts for "time left", and full-text
//! search. Port of the Go server's `internal/library/reading.go`.

use crate::Hit;
use crate::limits::{MAX_CHAPTER_TEXT, MAX_HITS, MAX_QUERY};
use crate::markup::unescape;

/// Takes the tags out of XHTML, and the insides of script, style and head. It keeps its place in
/// the text rather than using a pattern: "<script>" with no closing tag makes a pattern look to the
/// end of the text at each one, so a crafted chapter takes days.
pub(crate) fn strip_tags(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    const CLOSERS: [&str; 3] = ["</script>", "</style>", "</head>"];
    // Where each closer is next seen: -2 not looked for yet, -1 no more of them.
    let mut next: [i64; 3] = [-2, -2, -2];
    let mut i = 0usize;
    while i < b.len() {
        let Some(lt) = b[i..].iter().position(|&c| c == b'<').map(|k| k + i) else {
            out.push_str(&s[i..]);
            break;
        };
        out.push_str(&s[i..lt]);
        if b.get(lt + 1) == Some(&b'>') {
            // "<>" isn't a tag.
            out.push('<');
            i = lt + 1;
            continue;
        }
        let Some(gt) = b[lt + 1..].iter().position(|&c| c == b'>') else {
            // No more tags can end: the rest is text.
            out.push_str(&s[lt..]);
            break;
        };
        let end = lt + 1 + gt + 1;
        out.push(' ');
        i = end;
        if !hides_its_insides(&s[lt + 1..end - 1]) {
            continue;
        }
        let mut close_at: i64 = -1;
        let mut close_len = 0usize;
        for (c, name) in CLOSERS.iter().enumerate() {
            if next[c] != -1 && next[c] < end as i64 {
                next[c] = -1;
                if let Some(at) = s[end..].find(name) {
                    next[c] = (end + at) as i64;
                }
            }
            if next[c] >= 0 && (close_at < 0 || next[c] < close_at) {
                close_at = next[c];
                close_len = name.len();
            }
        }
        if close_at >= 0 {
            i = close_at as usize + close_len;
        }
    }
    out
}

/// A tag whose contents aren't text. `tag` is what's between `<` and `>`.
fn hides_its_insides(tag: &str) -> bool {
    for name in ["script", "style", "head"] {
        if let Some(rest) = tag.strip_prefix(name) {
            return match rest.bytes().next() {
                None => true,
                Some(c) => !(c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c == b':'),
            };
        }
    }
    false
}

/// The readable text of markup: tags gone, entities read, white space collapsed to single spaces.
pub(crate) fn plain_text(markup: &str) -> String {
    let stripped = strip_tags(markup);
    let un = unescape(&stripped);
    let mut out = String::with_capacity(un.len());
    let mut space = false;
    for c in un.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C') {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    out
}

/// The cap on how much of a chapter a call reads, from what is left of the budget.
pub(crate) fn chapter_cap(budget: i64) -> usize {
    budget.clamp(0, MAX_CHAPTER_TEXT) as usize
}

/// Words in some text.
pub(crate) fn count_words(text: &str) -> u32 {
    u32::try_from(text.split_whitespace().count()).unwrap_or(u32::MAX)
}

/// A character in lower case, when it has a lower case of one character.
fn lower_char(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(a), None) => a,
        _ => c,
    }
}

/// Lower-cases text, and keeps what it takes to turn a position in the result back into one in
/// the text: some characters take more or fewer bytes in lower case.
struct Folded {
    low: String,
    /// (position after a character that changed width in the lowered text, in the original)
    marks: Vec<(usize, usize)>,
}

fn fold(text: &str) -> Folded {
    let mut low = String::with_capacity(text.len());
    let mut marks = Vec::new();
    for (ti, c) in text.char_indices() {
        let l = lower_char(c);
        low.push(l);
        if l.len_utf8() != c.len_utf8() {
            marks.push((low.len(), ti + c.len_utf8()));
        }
    }
    Folded { low, marks }
}

impl Folded {
    fn to_text(&self, text: &str, low_pos: usize) -> usize {
        let k = self.marks.partition_point(|m| m.0 <= low_pos);
        let (lb, tb) = if k == 0 { (0, 0) } else { self.marks[k - 1] };
        floor(text, tb + (low_pos - lb))
    }
}

fn floor(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Finds a query (case-insensitive) in one chapter's text, adding hits until there are `max`.
pub(crate) fn search_text(chapter: usize, text: &str, q: &str, max: usize, hits: &mut Vec<Hit>) {
    let max = max.min(MAX_HITS);
    let lq: String = q.chars().map(lower_char).collect();
    if lq.is_empty() {
        return;
    }
    let f = fold(text);
    let mut from = 0usize;
    while hits.len() < max {
        let Some(i) = f.low[from..].find(&lq) else { break };
        let at = from + i;
        let end = at + lq.len();
        let a = f.to_text(text, at);
        let e = f.to_text(text, end).max(a);
        let start = floor(text, a.saturating_sub(60));
        let stop = floor(text, (e + 60).min(text.len()));
        let pstart = floor(text, a.saturating_sub(40));
        hits.push(Hit {
            chapter,
            quote: text[a..e].to_string(),
            prefix: text[pstart..a].to_string(),
            snippet: format!("\u{2026}{}\u{2026}", &text[start..stop]),
        });
        from = end;
    }
}

/// The query as it is searched for: trimmed and cut to [`MAX_QUERY`] characters. `None` when it is
/// shorter than two characters.
pub(crate) fn clean_query(q: &str) -> Option<String> {
    let q = q.trim();
    if q.chars().count() < 2 {
        return None;
    }
    Some(q.chars().take(MAX_QUERY).collect())
}
