// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The bookshelf without its host: a book as the shelf knows it, how far a person has read it, the
//! orders, the search and filters, the groups (series, authors, formats, genres), and which book of a
//! series comes next.

use crate::places::Place;
use crate::this;
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use witty::host::Item;

/// The group of the books that have no series, author or genre.
pub const NONE: &str = "~none";

/// A book as the shelf knows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Book {
    /// The item's id.
    pub id: String,
    /// Its library.
    pub library: String,
    /// Its title.
    pub title: String,
    /// Who wrote it.
    pub authors: Vec<String>,
    /// The series it is in ("" when none).
    pub series: String,
    /// Its number in the series, as it is written.
    pub number: String,
    /// The series' volume, for comics that have one.
    pub volume: String,
    /// The year it came out.
    pub year: Option<i64>,
    /// When it was added, in Unix seconds.
    pub added: i64,
    /// The format the module reads it as. None: it has no file the module reads.
    pub format: Option<&'static str>,
    /// Its file's ending, with the dot, in lower case.
    pub ending: String,
    /// Its file's size in bytes.
    pub size: i64,
    /// Its genres.
    pub genres: Vec<String>,
    /// Its language.
    pub language: String,
    /// What it is about.
    pub about: String,
    /// How many chapters or pages it has; 0 when it isn't known.
    pub length: i64,
    /// Its cover's picture id ("" when none).
    pub cover: String,
    /// The host says the person finished it.
    pub host_done: bool,
    /// The host says the person began it.
    pub host_begun: bool,
    /// When the host last saw them read it, in Unix seconds.
    pub host_at: i64,
}

/// A text or a number of an item's fields, as text.
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The names in a field: a list of them, or one text that separates them with ";" or " & ".
fn names(v: Option<&Value>, comma: bool) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut take = |s: &str| {
        let s = s.trim();
        if !s.is_empty() && !out.iter().any(|o| fold(o) == fold(s)) {
            out.push(s.to_owned());
        }
    };
    match v {
        Some(Value::Array(all)) => all.iter().filter_map(Value::as_str).for_each(&mut take),
        Some(Value::String(s)) => {
            s.split(';')
                .flat_map(|p| p.split(" & "))
                .flat_map(|p| if comma { p.split(',').collect() } else { vec![p] })
                .for_each(&mut take);
        }
        _ => {}
    }
    out
}

impl Book {
    /// Reads an item of the host's.
    pub fn of(it: &Item) -> Self {
        let field = |name: &str| it.fields.get(&format!("{}.{name}", this::MODULE));
        let read = it.files.iter().find_map(|f| this::format_id(&f.name).or_else(|| this::format_id(&f.path)).map(|id| (f, id)));
        let file = read.map(|(f, _)| f).or_else(|| it.files.first());
        let seen = it.watched.first();
        Self {
            id: it.id.clone(),
            library: it.library.clone(),
            title: if it.title.trim().is_empty() { "Untitled".into() } else { it.title.trim().into() },
            // "Last, First" is one name; a comic's writers are written with commas between them.
            authors: names(field(this::AUTHOR_FIELD), this::AUTHOR_FIELD == "writer"),
            series: text(field("series")),
            number: text(field("number")),
            volume: text(field("volume")),
            year: it.year.filter(|y| *y > 0),
            added: it.added.map_or(0, |t| t.as_second()),
            format: read.map(|(_, id)| id),
            ending: file.and_then(|f| f.name.rfind('.').filter(|&i| i > 0).map(|i| f.name[i..].to_lowercase())).unwrap_or_default(),
            size: file.map_or(0, |f| f.size.max(0)),
            genres: names(field("genres"), true),
            language: text(field("language")),
            about: text(field(this::ABOUT_FIELD)),
            length: field(this::LENGTH.0).and_then(Value::as_i64).unwrap_or(0).max(0),
            cover: it.pictures.as_ref().and_then(|p| p.poster.clone()).unwrap_or_default(),
            host_done: seen.is_some_and(|w| w.done),
            host_begun: seen.is_some_and(|w| w.position.unwrap_or(0.0) > 0.0),
            host_at: seen.and_then(|w| w.at).map_or(0, |t| t.as_second()),
        }
    }

    /// Its number in the series, to put it in order: "3.5" is between 3 and 4.
    fn order(&self) -> Option<f64> {
        let part = |s: &str| s.trim_start_matches('#').trim().replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite());
        let number = part(&self.number)?;
        // A volume's issues stand together, before the next volume's.
        Some(part(&self.volume).filter(|v| (0.0..10_000.0).contains(v)).unwrap_or(0.0) * 1e6 + number)
    }

    /// Who wrote it, in one line.
    pub fn by(&self) -> String {
        self.authors.join(", ")
    }

    /// Whether every word of the search is in its title, authors or series.
    fn found(&self, words: &[String]) -> bool {
        if words.is_empty() {
            return true;
        }
        let all = fold(&format!("{} {} {}", self.title, self.authors.join(" "), self.series));
        words.iter().all(|w| all.contains(w))
    }
}

/// How far a person has read a book.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Reading {
    /// Not begun.
    #[default]
    Not,
    /// Begun: how far through, 0 to 1 (0 when it isn't known).
    Begun(f64),
    /// Read to the end.
    Done,
}

/// A book, and how far the person has read it.
#[derive(Debug, Clone, Copy)]
pub struct Seen<'a> {
    /// The book.
    pub book: &'a Book,
    /// How far.
    pub reading: Reading,
    /// When they last read it, or said how far they are, in Unix seconds.
    pub at: i64,
}

impl<'a> Seen<'a> {
    /// What the reader kept, and what the host has seen: the later one when the host says it is finished.
    pub fn of(book: &'a Book, own: Option<&Place>) -> Self {
        let host = if book.host_done {
            Reading::Done
        } else if book.host_begun {
            Reading::Begun(0.0)
        } else {
            Reading::Not
        };
        let (reading, at) = match own {
            Some(p) if !(book.host_done && book.host_at > p.at) => {
                let r = if p.done {
                    Reading::Done
                } else if p.position > 0.0 || p.total > 0.0 {
                    Reading::Begun(p.share())
                } else {
                    Reading::Not
                };
                (r, p.at)
            }
            _ => (host, book.host_at),
        };
        Self { book, reading, at }
    }

    /// Begun and not finished.
    pub fn begun(&self) -> bool {
        matches!(self.reading, Reading::Begun(_))
    }

    /// Finished.
    pub fn done(&self) -> bool {
        self.reading == Reading::Done
    }
}

/// Every book with how far the person has read it.
pub fn seen<'a>(books: &'a [Book], places: &HashMap<String, Place>) -> Vec<Seen<'a>> {
    books.iter().map(|b| Seen::of(b, places.get(&b.id))).collect()
}

// ---------------------------------------------------------------- orders

/// A text as it is compared and searched: in lower case, its runs of blanks as one.
pub fn fold(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Compares two texts with the numbers in them as numbers, ignoring case: "Part 2" is before "Part 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().flat_map(char::to_lowercase).peekable(), b.chars().flat_map(char::to_lowercase).peekable());
    /// The digits that begin what is left, without the zeros in front.
    fn digits(it: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> String {
        let mut s = String::new();
        while let Some(c) = it.next_if(char::is_ascii_digit) {
            if c != '0' || !s.is_empty() {
                s.push(c);
            }
        }
        s
    }
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (m, n) = (digits(&mut x), digits(&mut y));
                match m.len().cmp(&n.len()).then_with(|| m.cmp(&n)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(p), Some(q)) => {
                if p != q {
                    return p.cmp(&q);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// What the books are put in order by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// Title, from A.
    #[default]
    Title,
    /// Author, then title; the books with none last.
    Author,
    /// Newest in the library first.
    Added,
    /// Newest first; the books with no year last.
    Year,
    /// Series, then the number in it; the books with none last.
    Series,
    /// Last read first.
    Read,
}

impl Sort {
    /// The order a page names, by the words its filter bar sends.
    pub fn of(word: &str) -> Option<Self> {
        Some(match word {
            "title" => Self::Title,
            "author" | "creator" => Self::Author,
            "added" => Self::Added,
            "year" | "released" => Self::Year,
            "series" => Self::Series,
            "read" => Self::Read,
            _ => return None,
        })
    }

    /// Whether it begins with the largest.
    fn falls(self) -> bool {
        matches!(self, Self::Added | Self::Year | Self::Read)
    }
}

/// Two of what may be missing: what is missing is last, whichever way the order goes.
fn some_first<T>(a: Option<T>, b: Option<T>, down: bool, cmp: impl Fn(&T, &T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if down => cmp(&b, &a),
        (Some(a), Some(b)) => cmp(&a, &b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn filled(s: &str) -> Option<&str> {
    Some(s).filter(|s| !s.is_empty())
}

/// Two books of a series by their number; one with none is last.
fn by_number(a: &Book, b: &Book, down: bool) -> Ordering {
    some_first(a.order(), b.order(), down, f64::total_cmp)
}

/// Puts books in order. `down` turns it round from A to Z, or from the oldest to the newest; none is the way the order
/// usually goes.
pub fn sort(books: &mut [Seen<'_>], by: Sort, down: Option<bool>) {
    let down = down.unwrap_or(by.falls());
    let title = |a: &Seen<'_>, b: &Seen<'_>| natural(&a.book.title, &b.book.title).then_with(|| a.book.id.cmp(&b.book.id));
    books.sort_by(|a, b| {
        let (x, y) = (a.book, b.book);
        match by {
            Sort::Title if down => return title(b, a),
            Sort::Title => Ordering::Equal,
            Sort::Author => some_first(x.authors.first(), y.authors.first(), down, |p, q| natural(p, q)),
            Sort::Added => some_first(Some(x.added).filter(|t| *t > 0), Some(y.added).filter(|t| *t > 0), down, Ord::cmp),
            Sort::Year => some_first(x.year, y.year, down, Ord::cmp),
            Sort::Series => {
                some_first(filled(&x.series), filled(&y.series), down, |p, q| natural(p, q)).then_with(|| by_number(x, y, down))
            }
            Sort::Read => some_first(Some(a.at).filter(|t| *t > 0), Some(b.at).filter(|t| *t > 0), down, Ord::cmp),
        }
        .then_with(|| title(a, b))
    });
}

/// An author's books: each series in its order, then the books in none.
pub fn sort_author(books: &mut [Seen<'_>]) {
    sort(books, Sort::Series, Some(false));
}

// ---------------------------------------------------------------- filters

/// What a page asks of the shelf.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ask {
    /// Only this series ([`NONE`]: the books in none).
    pub series: String,
    /// Only this author's.
    pub author: String,
    /// Only this format.
    pub format: String,
    /// Only this genre.
    pub genre: String,
    /// `reading`, `finished` or `unread`.
    pub reading: String,
    /// Only this year's.
    pub year: Option<i64>,
    /// Only this decade's, by its first year.
    pub decade: Option<i64>,
    /// The words searched for, folded.
    pub words: Vec<String>,
}

/// Whether one of the names is the one asked for, or none is asked for.
fn has(names: &[String], want: &str) -> bool {
    match want {
        "" => true,
        NONE => names.is_empty(),
        w => names.iter().any(|n| fold(n) == fold(w)),
    }
}

impl Ask {
    /// Whether a book is one of those asked for.
    pub fn takes(&self, s: &Seen<'_>) -> bool {
        let b = s.book;
        let series = match self.series.as_str() {
            "" => true,
            NONE => b.series.is_empty(),
            w => fold(&b.series) == fold(w),
        };
        let reading = match self.reading.as_str() {
            "reading" => s.begun(),
            "finished" => s.done(),
            "unread" => s.reading == Reading::Not,
            _ => true,
        };
        series
            && reading
            && has(&b.authors, &self.author)
            && has(&b.genres, &self.genre)
            && (self.format.is_empty() || self.format == "all" || b.format == Some(self.format.as_str()))
            && self.year.is_none_or(|y| b.year == Some(y))
            && self.decade.is_none_or(|d| b.year.is_some_and(|y| (d..d + 10).contains(&y)))
            && b.found(&self.words)
    }
}

// ---------------------------------------------------------------- groups

/// What books are grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// Their series.
    Series,
    /// Who wrote them.
    Author,
    /// Their format.
    Format,
    /// Their genres.
    Genre,
}

impl By {
    /// The group a source names.
    pub fn of(word: &str) -> Option<Self> {
        Some(match word {
            "series" => Self::Series,
            "author" => Self::Author,
            "format" => Self::Format,
            "genre" => Self::Genre,
            _ => return None,
        })
    }

    /// Its word, which its page ends with too.
    pub fn word(self) -> &'static str {
        match self {
            Self::Series => "series",
            Self::Author => "author",
            Self::Format => "format",
            Self::Genre => "genre",
        }
    }

    /// What the books with none are under ("" when every book has one).
    fn none(self) -> &'static str {
        match self {
            Self::Series => "Not in a series",
            Self::Author => "Unknown",
            Self::Format | Self::Genre => "",
        }
    }
}

/// Books that belong together.
#[derive(Debug, Clone)]
pub struct Group<'a> {
    /// What a page asks for it by.
    pub key: String,
    /// Its name.
    pub name: String,
    /// Its books, in their order.
    pub books: Vec<Seen<'a>>,
}

/// The groups of some books by name, the books with none last.
pub fn groups<'a>(books: &[Seen<'a>], by: By) -> Vec<Group<'a>> {
    let mut found: BTreeMap<String, Group<'a>> = BTreeMap::new();
    let mut none = vec![];
    for s in books {
        let names: Vec<(String, String)> = match by {
            By::Series => filled(&s.book.series).map(|n| (n.to_owned(), n.to_owned())).into_iter().collect(),
            By::Author => s.book.authors.iter().map(|n| (n.clone(), n.clone())).collect(),
            By::Format => s.book.format.map(|f| (f.to_owned(), this::format_name(f).to_owned())).into_iter().collect(),
            By::Genre => s.book.genres.iter().map(|n| (n.clone(), n.clone())).collect(),
        };
        if names.is_empty() {
            none.push(*s);
        }
        for (key, name) in names {
            found.entry(fold(&name)).or_insert_with(|| Group { key, name, books: vec![] }).books.push(*s);
        }
    }
    let mut out: Vec<Group<'a>> = found.into_values().collect();
    out.sort_by(|a, b| natural(&a.name, &b.name));
    if !none.is_empty() && !by.none().is_empty() {
        out.push(Group { key: NONE.into(), name: by.none().into(), books: none });
    }
    for g in &mut out {
        match by {
            By::Series => sort(&mut g.books, Sort::Series, None),
            By::Author => sort_author(&mut g.books),
            By::Format | By::Genre => sort(&mut g.books, Sort::Title, None),
        }
    }
    out
}

/// The next book of each series the person has finished a book of: the first one after the furthest they finished that they
/// haven't begun. The series they read last is first.
pub fn next_in_series<'a>(books: &[Seen<'a>]) -> Vec<Seen<'a>> {
    let mut out: Vec<(i64, Seen<'a>)> = groups(books, By::Series)
        .into_iter()
        .filter(|g| g.key != NONE)
        .filter_map(|g| {
            // One that is being read is on the shelf of those already.
            if g.books.iter().any(Seen::begun) {
                return None;
            }
            let furthest = g.books.iter().rposition(Seen::done)?;
            let last = g.books.iter().filter(|s| s.done()).map(|s| s.at).max().unwrap_or(0);
            let next = g.books[furthest + 1..].iter().find(|s| s.book.order().is_some())?;
            Some((last, *next))
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| natural(&a.1.book.title, &b.1.book.title)));
    out.into_iter().map(|(_, s)| s).collect()
}
