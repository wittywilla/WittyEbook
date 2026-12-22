//! Reads books for WittyEbook, in pure Rust with no network and no async.
//!
//! An EPUB is read straight from a [`Source`] (random access, so the host can answer from ranged
//! reads): its archive directory, its package and contents, and then one chapter at a time. The
//! other formats (MOBI, AZW, AZW3 and PDB books, FictionBook, Word, OpenDocument, Rich Text, Markdown, web
//! pages and plain text) are converted to chapters the same way the Go server did, and are then
//! read through the same calls.
//!
//! Every input is hostile. Each limit has a named number in [`limits`]; nothing here allocates
//! what a file merely claims; a damaged book is an [`Error`], never a panic.
//!
//! ```
//! use witty_ebook::{Book, Format};
//! let book = Book::open_bytes(b"Chapter 1\n\nSome words here.".to_vec(), Format::Txt).unwrap();
//! let info = book.info();
//! assert_eq!(info.spine.len(), 1);
//! let html = book.chapter(&info.spine[0]).unwrap();
//! assert!(html.contains("Some words here."));
//! assert_eq!(book.search("words", 10).len(), 1);
//! ```

// The code keeps the shape of the Go it was ported from, with its nested conditions side by side with
// their Go originals; collapsing each into a let chain would make them harder to compare.
#![allow(clippy::collapsible_if)]

mod convert;
mod css;
#[cfg(feature = "library")]
pub mod describe;
mod epub;
mod error;
#[cfg(feature = "library")]
pub mod export;
pub mod formats;
#[cfg(feature = "store")]
pub mod kept;
pub mod limits;
mod markup;
#[cfg(feature = "store")]
pub mod notes;
#[cfg(feature = "library")]
pub mod places;
mod reading;
mod sanitize;
#[cfg(feature = "library")]
pub mod shelf;
mod source;
#[cfg(feature = "store")]
pub mod store;
#[cfg(test)]
mod tests;
mod util;
mod zip;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

pub use error::{Error, Result};
pub use markup::decode_text;
pub use source::{FileSource, MAX_READ, Source};

/// A book format, by what the server calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// EPUB.
    Epub,
    /// Plain text.
    Txt,
    /// Markdown.
    Md,
    /// A web page.
    Html,
    /// Rich Text.
    Rtf,
    /// FictionBook (plain or zipped).
    Fb2,
    /// Word (2007 and later).
    Docx,
    /// OpenDocument text.
    Odt,
    /// Word 97 to 2003.
    Doc,
    /// MOBI, AZW, AZW3 and PDB books without copy protection.
    Mobi,
}

impl Format {
    /// The format of a registry id (`epub`, `txt`, `md`, `html`, `rtf`, `fb2`, `docx`, `odt`,
    /// `doc`, `mobi`, `azw`, `azw3`, `pdb`), in lower case.
    pub fn from_id(id: &str) -> Option<Format> {
        Some(match id {
            "epub" => Format::Epub,
            "txt" => Format::Txt,
            "md" => Format::Md,
            "html" => Format::Html,
            "rtf" => Format::Rtf,
            "fb2" => Format::Fb2,
            "docx" => Format::Docx,
            "odt" => Format::Odt,
            "doc" => Format::Doc,
            "mobi" | "azw" | "azw3" | "pdb" => Format::Mobi,
            _ => return None,
        })
    }

    /// The format of a file, from its ending; [`Error::Unsupported`] for one this crate doesn't read.
    pub fn of_path(path: &std::path::Path) -> Result<Format> {
        path.file_name().and_then(|n| n.to_str()).and_then(formats::format_of).ok_or(Error::Unsupported)
    }

    /// True for a format that is converted rather than read as it is (everything but EPUB).
    pub fn is_converted(self) -> bool {
        self != Format::Epub
    }

    /// The source size this format may have.
    pub fn max_input(self) -> u64 {
        match self {
            Format::Txt | Format::Md | Format::Rtf | Format::Html | Format::Fb2 => limits::MAX_PLAIN_INPUT,
            _ => limits::MAX_INPUT,
        }
    }
}

/// One entry of the table of contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    /// The title, without indentation.
    pub title: String,
    /// The chapter's path as [`Info::spine`] has it, with a `#` part when it names a place in it.
    pub path: String,
    /// Entries under this one, up to [`limits::MAX_TOC_DEPTH`] levels in all.
    pub children: Vec<TocEntry>,
}

/// What a reader needs to lay a book out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Info {
    /// The chapters in reading order, as the paths [`Book::chapter`] takes.
    pub spine: Vec<String>,
    /// The table of contents.
    pub toc: Vec<TocEntry>,
    /// The words in each chapter of the spine, for "time left".
    pub words: Vec<u32>,
    /// The book's title ("" when it says none).
    pub title: String,
    /// The author ("" when none).
    pub author: String,
    /// The language ("" when none).
    pub language: String,
    /// What the book says about itself, in the package's own words ("" when none).
    pub description: String,
    /// The publication date as the book writes it ("" when none).
    pub date: String,
    /// The series the book belongs to ("" when none).
    pub series: String,
    /// The book's place in its series, as written ("" when none).
    pub series_index: String,
}

/// The year a date starts with, when its first four characters are digits and a fifth isn't.
fn year_of(date: &str) -> Option<i64> {
    let d = date.trim().as_bytes();
    let head = d.get(..4)?;
    if !head.iter().all(u8::is_ascii_digit) || d.get(4).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let y: i64 = std::str::from_utf8(head).ok()?.parse().ok()?;
    (1000..=9999).contains(&y).then_some(y)
}

impl Info {
    /// The year of [`Info::date`], when it starts with one of four digits.
    pub fn year(&self) -> Option<i64> {
        year_of(&self.date)
    }
}

/// What a book says about itself, read without opening the book (see [`details`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    /// The title ("" when none).
    pub title: String,
    /// The author ("" when none).
    pub author: String,
    /// The language ("" when none).
    pub language: String,
    /// What the book says about itself ("" when none).
    pub description: String,
    /// The publication date as the book writes it ("" when none).
    pub date: String,
    /// `rtl` when the book's pages turn right to left, else "".
    pub direction: &'static str,
    /// The series the book is in ("" when none).
    pub series: String,
    /// Its place in the series as the book writes it ("" when none).
    pub series_index: String,
    /// What it is about, as the book says it.
    pub subjects: Vec<String>,
    /// How many chapters it has; 0 when that takes reading all of it.
    pub chapters: usize,
}

impl Details {
    /// The year of [`Details::date`], when it starts with one of four digits.
    pub fn year(&self) -> Option<i64> {
        year_of(&self.date)
    }
}

/// A book's cover picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cover {
    /// Its media type: `image/jpeg`, `image/png`, `image/gif`, `image/webp` or `image/bmp`.
    pub mime: &'static str,
    /// Its bytes.
    pub data: Vec<u8>,
}

/// One match of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The index of the chapter in [`Info::spine`].
    pub chapter: usize,
    /// The match with some text around it.
    pub snippet: String,
    /// The matched text as written in the book.
    pub quote: String,
    /// A little of the text before it.
    pub prefix: String,
}

enum Kind {
    Epub(epub::Epub),
    Converted(convert::Conv),
}

/// An open book.
pub struct Book {
    src: Arc<dyn Source + Send + Sync>,
    kind: Kind,
    words: OnceLock<Vec<u32>>,
}

fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => Err(Error::Damaged),
    }
}

fn converted_name(i: usize) -> String {
    format!("c{:04}.xhtml", i + 1)
}

/// What a book says about itself, read with as little as the format allows, for a scan that may meet
/// thousands of books: an EPUB reads its archive directory and package; Word and OpenDocument files
/// their archive directory and one small document; MOBI, AZW, AZW3 and PDB books the first megabyte (the
/// record list and first record); FictionBook, Rich Text, Markdown, web pages and text the first
/// megabyte. Nothing is converted, so a book whose details aren't in what was read is
/// [`Error::TooBig`] (or [`Error::Unsupported`] for formats that keep none: Word 97, zipped
/// FictionBook), and the caller goes without them rather than reading the whole book.
pub fn details(source: &dyn Source, format: Format) -> Result<Details> {
    guarded(|| {
        if format == Format::Epub {
            let e = epub::Epub::open(source)?;
            return Ok(Details {
                title: e.title,
                author: e.author,
                language: e.language,
                description: e.description,
                date: e.date,
                direction: e.direction,
                series: e.series,
                series_index: e.series_index,
                subjects: e.subjects,
                chapters: e.spine.len(),
            });
        }
        let c = convert::details(source, format)?;
        Ok(Details {
            title: c.title,
            author: c.author,
            language: c.language,
            description: c.description,
            date: c.date,
            ..Details::default()
        })
    })
}

impl Book {
    /// Opens a book. An EPUB reads only its archive directory and package; any other format is read
    /// whole (up to [`limits::MAX_INPUT`], or [`limits::MAX_PLAIN_INPUT`] for the text formats) and
    /// converted. A book with copy protection is [`Error::Protected`]; one with a password,
    /// [`Error::Encrypted`].
    pub fn open(source: impl Source + Send + Sync + 'static, format: Format) -> Result<Book> {
        let src: Arc<dyn Source + Send + Sync> = Arc::new(source);
        let kind = guarded(|| {
            if format == Format::Epub {
                return Ok(Kind::Epub(epub::Epub::open(&*src)?));
            }
            let data = source::read_all(&*src, format.max_input())?;
            Ok(Kind::Converted(convert::convert(&data, format)?))
        })?;
        Ok(Book { src, kind, words: OnceLock::new() })
    }

    /// Converts a book's bytes into files in `dir`, for [`Book::from_converted`]: the part that costs the time
    /// and the memory, for a process that has bounds on both.
    #[cfg(feature = "library")]
    pub fn convert_into(data: &[u8], format: Format, dir: &std::path::Path) -> Result<()> {
        if !format.is_converted() || data.len() as u64 > format.max_input() {
            return Err(Error::TooBig);
        }
        convert::convert(data, format)?.save(dir).map_err(Error::from)
    }

    /// Opens what [`Book::convert_into`] wrote. `source` is the book's own file.
    #[cfg(feature = "library")]
    pub fn from_converted(source: impl Source + Send + Sync + 'static, dir: &std::path::Path) -> Result<Book> {
        let conv = convert::Conv::load(dir).ok_or(Error::Damaged)?;
        Ok(Book { src: Arc::new(source), kind: Kind::Converted(conv), words: OnceLock::new() })
    }

    /// Opens a book straight from a file, its format told by its ending: no library or scan is needed.
    pub fn open_path(path: &std::path::Path) -> Result<Book> {
        let format = Format::of_path(path)?;
        Book::open(FileSource::open(path)?, format)
    }

    /// [`Book::open`] on bytes in memory.
    pub fn open_bytes(bytes: Vec<u8>, format: Format) -> Result<Book> {
        Book::open(bytes, format)
    }

    /// The details, spine, contents and word counts. The first call reads every chapter's text (within
    /// [`limits::BOOK_BUDGET`]); later calls reuse the counts.
    pub fn info(&self) -> Info {
        let words = self.words().clone();
        match &self.kind {
            Kind::Epub(e) => Info { words, ..e.info() },
            Kind::Converted(c) => Info {
                spine: (0..c.chapters.len()).map(converted_name).collect(),
                toc: c
                    .chapters
                    .iter()
                    .enumerate()
                    .map(|(i, ch)| TocEntry { title: ch.title.clone(), path: converted_name(i), children: Vec::new() })
                    .collect(),
                words,
                title: c.title.clone(),
                author: c.author.clone(),
                language: c.language.clone(),
                description: c.description.clone(),
                date: c.date.clone(),
                series: String::new(),
                series_index: String::new(),
            },
        }
    }

    /// The book's cover, when it has one that is a picture a browser shows (never SVG) of at most
    /// `max` bytes: the cover an EPUB's package names, the picture a MOBI or AZW book's header points at,
    /// the cover page of a FictionBook, and the thumbnail of a Word or OpenDocument file. It reads
    /// only that picture.
    pub fn cover(&self, max: usize) -> Option<Cover> {
        let r = catch_unwind(AssertUnwindSafe(|| match &self.kind {
            Kind::Epub(e) => e.cover(&*self.src, max).map(|(mime, data)| Cover { mime, data }),
            Kind::Converted(c) => {
                let k = c.images.iter().position(|i| !c.cover.is_empty() && i.name == c.cover)?;
                let img = &c.images[k];
                (img.size <= max).then(|| c.image_data(k).map(|d| Cover { mime: img.mime, data: d.into_owned() }))?
            }
        }));
        r.unwrap_or_default()
    }

    fn spine_len(&self) -> usize {
        match &self.kind {
            Kind::Epub(e) => e.spine.len(),
            Kind::Converted(c) => c.chapters.len(),
        }
    }

    fn words(&self) -> &Vec<u32> {
        self.words.get_or_init(|| {
            let mut budget = limits::BOOK_BUDGET;
            (0..self.spine_len()).map(|i| reading::count_words(&self.text(i, &mut budget))).collect()
        })
    }

    /// The readable text of chapter `chapter` of the spine, as a search or a word count sees it: it
    /// takes what it reads off `budget` (bytes) and is empty once that has run out or the chapter
    /// can't be read. Share one budget (start it at [`limits::BOOK_BUDGET`]) across a request.
    pub fn text(&self, chapter: usize, budget: &mut i64) -> String {
        if *budget <= 0 {
            return String::new();
        }
        let r = catch_unwind(AssertUnwindSafe(|| match &self.kind {
            Kind::Epub(e) => {
                let Some(path) = e.spine.get(chapter) else { return String::new() };
                let Some(idx) = e.entry(path) else { return String::new() };
                let cap = reading::chapter_cap(*budget);
                let Ok(bytes) = e.zip.read_prefix(&*self.src, idx, cap) else { return String::new() };
                *budget -= bytes.len() as i64;
                reading::plain_text(&markup::decode_text(&bytes))
            }
            Kind::Converted(c) => {
                let Some(body) = c.body(chapter) else { return String::new() };
                let mut n = reading::chapter_cap(*budget).min(body.len());
                while !body.is_char_boundary(n) {
                    n -= 1;
                }
                *budget -= n as i64;
                reading::plain_text(&body[..n])
            }
        }));
        r.unwrap_or_default()
    }

    /// A chapter (a path of [`Info::spine`], or another document of an EPUB) as safe HTML: no
    /// script, frame, object, embed, event handler or `javascript:` link; its styles inline, and its
    /// pictures and fonts named `wkres:<path>` for the view to ask for with [`Book::resource`], so
    /// nothing is left out of a chapter for them. At most [`limits::MAX_CHAPTER_OUTPUT`] bytes of
    /// markup and styles. An EPUB chapter keeps its classes, ids, `lang`, `dir`, `epub:type`, `role`
    /// and inline styles, and its linked style sheets come first as one `<style>` block.
    pub fn chapter(&self, path: &str) -> Result<String> {
        guarded(|| match &self.kind {
            Kind::Epub(e) => e.chapter(&*self.src, path),
            Kind::Converted(c) => {
                let p = path.split('#').next().unwrap_or("");
                let i = (0..c.chapters.len()).find(|&i| converted_name(i) == p).ok_or(Error::NotFound)?;
                let mut env = ConvEnv { conv: c };
                let body = c.body(i).ok_or(Error::Damaged)?;
                Ok(sanitize::sanitize(&body, &mut env, limits::MAX_CHAPTER_OUTPUT))
            }
        })
    }

    /// Moves a converted book's chapters and pictures out of memory into files in `dir` (an EPUB is read from its file as it
    /// goes and has nothing to move). The folder is removed when the book is dropped.
    pub fn spill(&mut self, dir: &std::path::Path) -> std::io::Result<()> {
        match &mut self.kind {
            Kind::Converted(c) => c.spill(dir),
            Kind::Epub(_) => Ok(()),
        }
    }

    /// A picture or font of the book by the path a chapter names it with (`wkres:` without the
    /// scheme, percent-decoded): its type and bytes, at most [`limits::MAX_RESOURCE`].
    pub fn resource(&self, path: &str) -> Result<(&'static str, Vec<u8>)> {
        guarded(|| match &self.kind {
            Kind::Epub(e) => e.resource(&*self.src, path),
            Kind::Converted(c) => {
                let name = path.strip_prefix("images/").ok_or(Error::NotFound)?;
                let k = c.images.iter().position(|i| i.name == name).ok_or(Error::NotFound)?;
                if c.images[k].size > limits::MAX_RESOURCE {
                    return Err(Error::TooBig);
                }
                Ok((c.images[k].mime, c.image_data(k).ok_or(Error::Damaged)?.into_owned()))
            }
        })
    }

    /// Finds text in the book (case-insensitive), at most `max` hits (never more than
    /// [`limits::MAX_HITS`]). A query shorter than two characters finds nothing.
    pub fn search(&self, q: &str, max: usize) -> Vec<Hit> {
        let Some(q) = reading::clean_query(q) else { return Vec::new() };
        let max = max.min(limits::MAX_HITS);
        let mut hits = Vec::new();
        let mut budget = limits::BOOK_BUDGET;
        for ci in 0..self.spine_len() {
            if hits.len() >= max {
                break;
            }
            let text = self.text(ci, &mut budget);
            reading::search_text(ci, &text, &q, max, &mut hits);
        }
        hits
    }
}

/// A converted chapter's pictures, named by path when the chapter is asked for.
struct ConvEnv<'a> {
    conv: &'a convert::Conv,
}

impl sanitize::Env for ConvEnv<'_> {
    fn image(&mut self, src: &str) -> Option<String> {
        let name = src.strip_prefix("images/")?;
        self.conv.images.iter().find(|i| i.name == name)?;
        Some(format!("wkres:images/{}", util::percent_encode_path(name)))
    }
}

#[cfg(all(test, feature = "library"))]
mod converted_tests {
    use super::*;

    #[test]
    fn a_book_converted_elsewhere_opens_the_same() {
        let text = b"# One\n\nFirst words.\n\n# Two\n\nMore words.\n".to_vec();
        let format = Format::from_id("md").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("book");
        Book::convert_into(&text, format, &out).unwrap();
        let there = Book::from_converted(text.clone(), &out).unwrap();
        let here = Book::open_bytes(text, format).unwrap();
        assert_eq!(there.info().spine, here.info().spine);
        assert_eq!(there.info().words, here.info().words);
        drop(there);
        assert!(!out.exists(), "the folder goes with the book");
    }
}
