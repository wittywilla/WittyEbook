//! Books in formats a reader can't show directly, turned into chapters it can: MOBI, AZW,
//! AZW3 and PDB books, FictionBook, Word (DOCX and DOC), OpenDocument, Rich Text, Markdown, web
//! pages and plain text.
//!
//! Every input is treated as hostile. Sizes are checked against what was really read, allocations
//! are bounded, every archive entry has a limit, and everything that ends up in a chapter has been
//! through the sanitiser: no scripts, no styles that can reach out, no links but to the web, no
//! images but the book's own. Books with copy protection are refused with
//! [`Error::Protected`](crate::Error::Protected). Nothing here removes it.
//!
//! The Go server wrote the result out as an EPUB (`WriteEPUB`); here the chapters are served
//! directly.

use crate::error::{Error, Result};
use crate::limits::*;
use crate::markup::{Lexer, Tok, unescape};
use crate::util::image_type;
use crate::{Format, markup};

mod doc;
mod fb2;
pub(crate) mod mobi;
mod office;
mod rtf;
mod text;

/// One file of the book: `body` is sanitised XHTML, the inside of a body tag.
#[derive(Debug, Clone)]
pub(crate) struct Chapter {
    pub title: String,
    pub body: String,
    /// The length of `body` once it is spilled to disk.
    pub size: usize,
}

/// A picture of the book, stored under `images/<name>`.
#[derive(Debug, Clone)]
pub(crate) struct Image {
    pub name: String,
    pub mime: &'static str,
    pub data: Vec<u8>,
    /// The length of `data` once it is spilled to disk.
    pub size: usize,
}

/// What a conversion produces.
#[derive(Debug, Default)]
pub(crate) struct Conv {
    pub title: String,
    pub author: String,
    pub language: String,
    pub description: String,
    pub date: String,
    pub chapters: Vec<Chapter>,
    pub images: Vec<Image>,
    /// Names the image that is the book's cover ("" = none).
    pub cover: String,
    image_bytes: usize,
    /// The folder the chapters' markup and the pictures were written to (see [`Conv::spill`]); they are not in memory then.
    spilled: Option<Folder>,
}

/// A folder that goes when this does.
#[derive(Debug)]
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Conv {
    /// Writes every chapter's markup and every picture to files in `dir` (made new) and frees them from memory, so a big
    /// converted book costs memory only while it is converted. The folder goes when the book does.
    pub fn spill(&mut self, dir: &std::path::Path) -> std::io::Result<()> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)?;
        self.spilled = Some(Folder(dir.to_path_buf()));
        for (i, c) in self.chapters.iter_mut().enumerate() {
            std::fs::write(dir.join(format!("c{i:05}.html")), c.body.as_bytes())?;
            c.size = c.body.len();
            c.body = String::new();
        }
        for (i, im) in self.images.iter_mut().enumerate() {
            std::fs::write(dir.join(format!("i{i:05}.bin")), &im.data)?;
            im.size = im.data.len();
            im.data = Vec::new();
        }
        Ok(())
    }

    /// A chapter's markup, read from disk when it was spilled.
    pub fn body(&self, i: usize) -> Option<std::borrow::Cow<'_, str>> {
        let c = self.chapters.get(i)?;
        match &self.spilled {
            None => Some(std::borrow::Cow::Borrowed(&c.body)),
            Some(Folder(d)) => {
                Some(std::borrow::Cow::Owned(String::from_utf8_lossy(&std::fs::read(d.join(format!("c{i:05}.html"))).ok()?).into_owned()))
            }
        }
    }

    /// The bytes of the picture at position `i` of `images`, read from disk when it was spilled.
    pub fn image_data(&self, i: usize) -> Option<std::borrow::Cow<'_, [u8]>> {
        let im = self.images.get(i)?;
        match &self.spilled {
            None => Some(std::borrow::Cow::Borrowed(&im.data)),
            Some(Folder(d)) => Some(std::borrow::Cow::Owned(std::fs::read(d.join(format!("i{i:05}.bin"))).ok()?)),
        }
    }

    /// Keeps a picture if its bytes really are one of the kinds a browser shows, and returns its
    /// stored name ("" when it was refused). SVG never qualifies: as a picture in a chapter it
    /// could carry a script.
    pub fn add_image(&mut self, data: Vec<u8>) -> String {
        let Some((mime, ext)) = image_type(&data) else { return String::new() };
        if data.len() > MAX_IMAGE || self.images.len() >= MAX_IMAGES || self.image_bytes + data.len() > MAX_IMAGES_SUM {
            return String::new();
        }
        let name = format!("{:05}{}", self.images.len() + 1, ext);
        self.image_bytes += data.len();
        self.images.push(Image { name: name.clone(), mime, size: data.len(), data });
        name
    }

    /// Adds a chapter when it holds anything.
    pub fn add_chapter(&mut self, title: &str, body: &str) {
        if body.trim().is_empty() || self.chapters.len() >= MAX_CHAPTERS {
            return;
        }
        let mut title = title.to_string();
        if title.is_empty() {
            title = first_heading(body);
        }
        if title.is_empty() {
            title = format!("Part {}", self.chapters.len() + 1);
        }
        self.chapters.push(Chapter { title, size: body.len(), body: body.to_string() });
    }
}

/// The text of the first `<h1>` to `<h3>`, without its tags, at most 120 bytes.
pub(crate) fn first_heading(body: &str) -> String {
    let b = body.as_bytes();
    let mut i = 0;
    let start = loop {
        let Some(k) = b[i..].iter().position(|&c| c == b'<') else { return String::new() };
        let at = i + k;
        if b.len() > at + 2 && (b[at + 1] | 0x20) == b'h' && (b'1'..=b'3').contains(&b[at + 2]) {
            break at;
        }
        i = at + 1;
    };
    let Some(gt) = b[start..].iter().position(|&c| c == b'>') else { return String::new() };
    let inner_start = start + gt + 1;
    // The closing tag: "</h" and 1, 2 or 3, then ">".
    let mut j = inner_start;
    let inner_end = loop {
        let Some(k) = b[j..].iter().position(|&c| c == b'<') else { return String::new() };
        let at = j + k;
        if b.len() > at + 4 && b[at + 1] == b'/' && (b[at + 2] | 0x20) == b'h' && (b'1'..=b'3').contains(&b[at + 3]) && b[at + 4] == b'>' {
            break at;
        }
        j = at + 1;
    };
    let t = unescape(&strip_angle(&body[inner_start..inner_end])).trim().to_string();
    let mut n = t.len().min(120);
    while !t.is_char_boundary(n) {
        n -= 1;
    }
    t[..n].to_string()
}

/// Takes out everything between `<` and `>`.
pub(crate) fn strip_angle(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        match rest[lt..].find('>') {
            Some(gt) => rest = &rest[lt + gt + 1..],
            None => {
                out.push_str(&rest[lt..]);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Converts the bytes of a book of a format. A panic from a decoder costs this book, not the host.
pub(crate) fn convert(data: &[u8], format: Format) -> Result<Conv> {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| convert_inner(data, format)));
    match r {
        Ok(r) => r,
        Err(_) => Err(Error::Damaged),
    }
}

fn convert_inner(data: &[u8], format: Format) -> Result<Conv> {
    let book = match format {
        Format::Txt => text::from_text(data),
        Format::Md => text::from_markdown(data),
        Format::Html => text::from_html(data),
        Format::Rtf => rtf::from_rtf(data),
        Format::Fb2 => fb2::from_fb2(data)?,
        Format::Docx => office::from_docx(data)?,
        Format::Odt => office::from_odt(data)?,
        Format::Doc => doc::from_doc(data)?,
        Format::Mobi => mobi::from_mobi(data)?,
        Format::Epub => return Err(Error::Unsupported),
    };
    if book.chapters.is_empty() {
        return Err(Error::NoText);
    }
    Ok(book)
}

/// What is read from the start of a book for its details: the record list and first record of a
/// MOBI book, the head of a text or markup book.
const PROBE: u64 = 1 << 20;

/// A converted book's details, read from `src` with as little as the format allows (see
/// [`crate::details`]). Only the title, author, language, description and date are filled in.
pub(crate) fn details(src: &dyn crate::Source, format: Format) -> Result<Conv> {
    let head = || -> Result<Vec<u8>> {
        let n = usize::try_from(src.len().min(PROBE)).map_err(|_| Error::TooBig)?;
        crate::source::read_range(src, 0, n)
    };
    match format {
        Format::Epub | Format::Doc => Err(Error::Unsupported),
        Format::Docx => office::details(src, false),
        Format::Odt => office::details(src, true),
        Format::Mobi => mobi::details(&head()?),
        Format::Fb2 | Format::Txt | Format::Md | Format::Html | Format::Rtf => {
            let d = head()?;
            // A zipped book keeps its directory at the end.
            if d.starts_with(b"PK\x03\x04") {
                return Err(Error::Unsupported);
            }
            Ok(match format {
                Format::Fb2 => fb2::from_fb2(&d)?,
                Format::Txt => text::from_text(&d),
                Format::Md => text::from_markdown(&d),
                Format::Html => text::from_html(&d),
                _ => rtf::from_rtf(&d),
            })
        }
    }
}

/// XML events where an empty element is a start followed by an end, as Go's decoder gave them.
pub(crate) struct XmlEvents<'a> {
    lx: Lexer<'a>,
    pending: Option<&'a str>,
}

/// Reads XML (however it is broken) as events; a book keeps what was read before a damage.
pub(crate) fn xml_events(text: &str) -> XmlEvents<'_> {
    XmlEvents { lx: Lexer::new(text, true), pending: None }
}

impl<'a> Iterator for XmlEvents<'a> {
    type Item = Tok<'a>;
    fn next(&mut self) -> Option<Tok<'a>> {
        if let Some(name) = self.pending.take() {
            return Some(Tok::End { name });
        }
        match self.lx.next()? {
            Tok::Start { name, attrs, self_closing: true } => {
                self.pending = Some(name);
                Some(Tok::Start { name, attrs, self_closing: false })
            }
            t => Some(t),
        }
    }
}

/// An attribute by local name, as a string ("" if none).
pub(crate) fn attr_or_empty(attrs: &[markup::Attr<'_>], name: &str) -> String {
    markup::attr_local(attrs, name).unwrap_or_default()
}

/// The list of a converted book's parts, beside them in its folder.
#[cfg(feature = "library")]
const INDEX: &str = "book.json";

#[cfg(feature = "library")]
#[derive(serde::Serialize, serde::Deserialize)]
struct Index {
    title: String,
    author: String,
    language: String,
    description: String,
    date: String,
    cover: String,
    /// Each chapter's title and length.
    chapters: Vec<(String, usize)>,
    /// Each picture's name and length.
    images: Vec<(String, usize)>,
}

#[cfg(feature = "library")]
impl Conv {
    /// Writes the whole book into `dir`, for [`Conv::load`] to read.
    pub fn save(&mut self, dir: &std::path::Path) -> std::io::Result<()> {
        self.spill(dir)?;
        let index = Index {
            title: self.title.clone(),
            author: self.author.clone(),
            language: self.language.clone(),
            description: self.description.clone(),
            date: self.date.clone(),
            cover: self.cover.clone(),
            chapters: self.chapters.iter().map(|c| (c.title.clone(), c.size)).collect(),
            images: self.images.iter().map(|i| (i.name.clone(), i.size)).collect(),
        };
        std::fs::write(dir.join(INDEX), serde_json::to_vec(&index).map_err(std::io::Error::other)?)?;
        // The folder is the reader's now.
        std::mem::forget(self.spilled.take());
        Ok(())
    }

    /// Reads a book [`Conv::save`] wrote. The folder goes when the book does.
    pub fn load(dir: &std::path::Path) -> Option<Conv> {
        let folder = Folder(dir.to_path_buf());
        let index: Index = serde_json::from_slice(&std::fs::read(dir.join(INDEX)).ok()?).ok()?;
        if index.chapters.len() > MAX_CHAPTERS || index.images.len() > MAX_IMAGES {
            return None;
        }
        let images = index.images.into_iter().enumerate().map(|(n, (name, size))| {
            let mut start = [0; 16];
            let mut f = std::fs::File::open(dir.join(format!("i{n:05}.bin"))).ok()?;
            let read = std::io::Read::read(&mut f, &mut start).ok()?;
            let (mime, _) = image_type(&start[..read])?;
            Some(Image { name, mime, data: Vec::new(), size })
        });
        Some(Conv {
            title: index.title,
            author: index.author,
            language: index.language,
            description: index.description,
            date: index.date,
            cover: index.cover,
            chapters: index.chapters.into_iter().map(|(title, size)| Chapter { title, body: String::new(), size }).collect(),
            images: images.collect::<Option<_>>()?,
            spilled: Some(folder),
            ..Conv::default()
        })
    }
}
