//! EPUB: the package, the table of contents, copy-protection checks and chapters made safe with
//! their styles and pictures inline.
//!
//! The Go server served an EPUB's files one by one (`handleEPUBFile`: chapters, styles, pictures)
//! under a content-security policy. Here a chapter is one answer: its markup is sanitised, the style
//! sheets it links are put in as one `<style>` block, and its pictures and fonts become `data:`
//! addresses (see [`Epub::chapter`]).

use std::collections::HashMap;

use crate::css::{clean_declarations, clean_sheet};
use crate::error::{Error, Result};
use crate::limits::*;
use crate::markup::{Lexer, Tok, attr_local, decode_text, local, unescape};
use crate::sanitize::{Env, sanitize};
use crate::source::Source;
use crate::util::{b64_encode, book_image_type, dir_of, ext_of, join_path, percent_decode};
use crate::zip::Zip;
use crate::{Info, TocEntry};

/// The most of a font put into one chapter, in bytes (as `data:` addresses).
pub const MAX_CHAPTER_FONTS: usize = 2 << 20;
/// One font put into a chapter, in bytes.
pub const MAX_CHAPTER_FONT: usize = 1 << 20;

/// An open EPUB.
pub(crate) struct Epub {
    pub zip: Zip,
    pub spine: Vec<String>,
    pub toc: Vec<TocEntry>,
    pub title: String,
    pub author: String,
    pub language: String,
    pub description: String,
    pub date: String,
    pub series: String,
    pub series_index: String,
    /// The archive path of the cover picture ("" when the package names none).
    pub cover: String,
}

#[derive(Default)]
struct Opf {
    titles: Vec<String>,
    creators: Vec<String>,
    language: String,
    description: String,
    date: String,
    series: String,
    series_index: String,
    /// The id a `<meta name="cover">` names.
    cover_meta: String,
    /// id, href, properties
    manifest: Vec<(String, String, String)>,
    toc_id: String,
    /// idref, linear
    itemrefs: Vec<(String, String)>,
}

fn xml_text_of(bytes: &[u8]) -> String {
    decode_text(bytes)
}

/// First `rootfile`'s `full-path`.
fn parse_container(raw: &[u8]) -> Option<String> {
    let text = xml_text_of(raw);
    for t in Lexer::new(&text, true) {
        if let Tok::Start { name, attrs, .. } = t {
            if local(name) == "rootfile" {
                return attr_local(&attrs, "full-path");
            }
        }
    }
    None
}

fn parse_opf(raw: &[u8]) -> Opf {
    let text = xml_text_of(raw);
    let mut opf = Opf::default();
    let mut stack: Vec<String> = Vec::new();
    let mut capture: Option<(&'static str, String)> = None;
    for t in Lexer::new(&text, true) {
        match t {
            Tok::Start { name, attrs, self_closing } => {
                let n = local(name).to_string();
                let depth = stack.len();
                let in_meta = depth >= 2 && stack[1] == "metadata";
                if depth == 2 && in_meta {
                    match n.as_str() {
                        "title" => capture = Some(("title", String::new())),
                        "creator" => capture = Some(("creator", String::new())),
                        "language" => capture = Some(("language", String::new())),
                        "description" => capture = Some(("description", String::new())),
                        "date" => capture = Some(("date", String::new())),
                        "meta" => {
                            let content = attr_local(&attrs, "content").unwrap_or_default();
                            match attr_local(&attrs, "name").unwrap_or_default().as_str() {
                                "cover" => opf.cover_meta = content.trim().to_string(),
                                "calibre:series" if opf.series.is_empty() => opf.series = content.trim().to_string(),
                                "calibre:series_index" if opf.series_index.is_empty() => opf.series_index = content.trim().to_string(),
                                _ => {}
                            }
                            match attr_local(&attrs, "property").unwrap_or_default().as_str() {
                                "belongs-to-collection" => capture = Some(("series", String::new())),
                                "group-position" => capture = Some(("series_index", String::new())),
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                } else if depth == 2 && stack[1] == "manifest" && n == "item" {
                    if opf.manifest.len() < MAX_ZIP_ENTRIES {
                        opf.manifest.push((
                            attr_local(&attrs, "id").unwrap_or_default(),
                            attr_local(&attrs, "href").unwrap_or_default(),
                            attr_local(&attrs, "properties").unwrap_or_default(),
                        ));
                    }
                } else if depth == 1 && n == "spine" {
                    opf.toc_id = attr_local(&attrs, "toc").unwrap_or_default();
                } else if depth == 2 && stack[1] == "spine" && n == "itemref" {
                    if opf.itemrefs.len() < MAX_ZIP_ENTRIES {
                        opf.itemrefs
                            .push((attr_local(&attrs, "idref").unwrap_or_default(), attr_local(&attrs, "linear").unwrap_or_default()));
                    }
                }
                if !self_closing {
                    if stack.len() >= MAX_XML_DEPTH {
                        return opf;
                    }
                    stack.push(n);
                } else if let Some((k, v)) = capture.take() {
                    finish_capture(&mut opf, k, v);
                }
            }
            Tok::End { .. } => {
                stack.pop();
                if stack.len() == 2 {
                    if let Some((k, v)) = capture.take() {
                        finish_capture(&mut opf, k, v);
                    }
                }
            }
            Tok::Text(raw) => {
                if let Some((_, v)) = capture.as_mut() {
                    if v.len() < 4096 {
                        v.push_str(&unescape(raw));
                    }
                }
            }
            Tok::CData(c) => {
                if let Some((_, v)) = capture.as_mut() {
                    if v.len() < 4096 {
                        v.push_str(c);
                    }
                }
            }
        }
    }
    opf
}

fn finish_capture(opf: &mut Opf, kind: &str, v: String) {
    let v = v.trim().to_string();
    match kind {
        "title" => opf.titles.push(v),
        "creator" => opf.creators.push(v),
        "description" if opf.description.is_empty() => opf.description = v,
        "date" if opf.date.is_empty() => opf.date = v,
        "series" if opf.series.is_empty() => opf.series = v,
        "series_index" if opf.series_index.is_empty() => opf.series_index = v,
        "description" | "date" | "series" | "series_index" => {}
        _ => {
            if opf.language.is_empty() {
                opf.language = v;
            }
        }
    }
}

/// The navigation map of an NCX, nested, three levels deep.
fn parse_ncx(raw: &[u8], base: &str) -> Vec<TocEntry> {
    let text = xml_text_of(raw);
    // Open nav points: the entry being built, and whether it is kept (too deep ones are not).
    let mut open: Vec<Option<TocEntry>> = Vec::new();
    let mut roots: Vec<TocEntry> = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut in_text = false;
    let mut total = 0usize;
    for t in Lexer::new(&text, true) {
        match t {
            Tok::Start { name, attrs, self_closing } => {
                let n = local(name);
                match n {
                    "navPoint" => {
                        let keep = open.len() < MAX_TOC_DEPTH && total < MAX_TOC_ENTRIES;
                        if keep {
                            total += 1;
                        }
                        open.push(keep.then(|| TocEntry { title: String::new(), path: String::new(), children: Vec::new() }));
                        if self_closing {
                            close_point(&mut open, &mut roots);
                        }
                    }
                    "text" if stack.last().is_some_and(|p| local(p) == "navLabel") => in_text = true,
                    "content" if stack.last().is_some_and(|p| local(p) == "navPoint") => {
                        if let Some(Some(e)) = open.last_mut() {
                            if e.path.is_empty() {
                                let src = attr_local(&attrs, "src").unwrap_or_default();
                                e.path = href_path(base, &src);
                            }
                        }
                    }
                    _ => {}
                }
                if !self_closing {
                    if stack.len() >= MAX_XML_DEPTH {
                        break;
                    }
                    stack.push(n.to_string());
                }
            }
            Tok::End { name } => {
                stack.pop();
                match local(name) {
                    "navPoint" => close_point(&mut open, &mut roots),
                    "text" => in_text = false,
                    _ => {}
                }
            }
            Tok::Text(r) => {
                if in_text && stack.iter().rev().nth(1).is_some_and(|p| local(p) == "navLabel") {
                    if let Some(Some(e)) = open.last_mut() {
                        if e.title.len() < 1000 && stack.len() >= 2 {
                            e.title.push_str(&unescape(r));
                        }
                    }
                }
            }
            Tok::CData(_) => {}
        }
    }
    while !open.is_empty() {
        close_point(&mut open, &mut roots);
    }
    roots
}

fn close_point(open: &mut Vec<Option<TocEntry>>, roots: &mut Vec<TocEntry>) {
    let Some(done) = open.pop() else { return };
    let Some(mut e) = done else { return };
    e.title = e.title.trim().to_string();
    match open.last_mut() {
        Some(Some(parent)) => parent.children.push(e),
        Some(None) => {}
        None => roots.push(e),
    }
}

/// The contents of an EPUB 3 navigation document: the list in its `toc` navigation (or, with none
/// marked, its first), nested three levels deep. Entries with no address are dropped and their
/// children move up.
fn parse_nav(raw: &[u8], base: &str) -> Vec<TocEntry> {
    let text = xml_text_of(raw);
    let mut open: Vec<Option<TocEntry>> = Vec::new();
    let mut roots: Vec<TocEntry> = Vec::new();
    // Inside the navigation that is wanted, and the one that is, once found.
    let (mut inside, mut found) = (false, false);
    // The element whose text is the title of the entry being built.
    let mut title_in: Option<String> = None;
    let mut total = 0usize;
    for t in Lexer::new(&text, false) {
        match t {
            Tok::Start { name, attrs, self_closing } => {
                let n = local(name).to_ascii_lowercase();
                if n == "nav" && !found && !inside {
                    let kind = attr_local(&attrs, "type").unwrap_or_default();
                    let toc = kind.split_whitespace().any(|k| k == "toc") || kind.is_empty();
                    if toc && !self_closing {
                        inside = true;
                    }
                } else if inside {
                    match n.as_str() {
                        "li" if !self_closing => {
                            let keep = open.len() < MAX_TOC_DEPTH && total < MAX_TOC_ENTRIES;
                            if keep {
                                total += 1;
                            }
                            open.push(keep.then(|| TocEntry { title: String::new(), path: String::new(), children: Vec::new() }));
                        }
                        "a" | "span" if title_in.is_none() => {
                            if let Some(Some(e)) = open.last_mut() {
                                if e.title.is_empty() {
                                    if n == "a" && e.path.is_empty() {
                                        if let Some(h) = attr_local(&attrs, "href") {
                                            e.path = href_path(base, &h);
                                        }
                                    }
                                    if !self_closing {
                                        title_in = Some(n.clone());
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Tok::End { name } => {
                let n = local(name).to_ascii_lowercase();
                if inside && n == "nav" {
                    inside = false;
                    found = true;
                    continue;
                }
                if inside {
                    match n.as_str() {
                        "li" => close_nav_point(&mut open, &mut roots),
                        "a" | "span" if title_in.as_deref() == Some(n.as_str()) => {
                            title_in = None;
                            if let Some(Some(e)) = open.last_mut() {
                                e.title = e.title.split_whitespace().collect::<Vec<_>>().join(" ");
                                if e.title.is_empty() {
                                    // An empty link names nothing; a later one may.
                                    e.path.clear();
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Tok::Text(r) => {
                if title_in.is_some() {
                    if let Some(Some(e)) = open.last_mut() {
                        if e.title.len() < 1000 {
                            e.title.push_str(&unescape(r));
                        }
                    }
                }
            }
            Tok::CData(_) => {}
        }
        if found {
            break;
        }
    }
    while !open.is_empty() {
        close_nav_point(&mut open, &mut roots);
    }
    roots
}

/// Ends a list item of a navigation document: an entry with no address passes its children up.
fn close_nav_point(open: &mut Vec<Option<TocEntry>>, roots: &mut Vec<TocEntry>) {
    let Some(done) = open.pop() else { return };
    let Some(mut e) = done else { return };
    e.title = e.title.trim().to_string();
    let target: &mut Vec<TocEntry> = match open.last_mut() {
        Some(Some(parent)) => &mut parent.children,
        Some(None) => return,
        None => roots,
    };
    if e.path.is_empty() {
        target.append(&mut e.children);
    } else {
        target.push(e);
    }
}

/// An address inside the book, from a document in `base`: cleaned, with its `#` part kept.
fn href_path(base: &str, href: &str) -> String {
    let (p, frag) = match href.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (href, None),
    };
    let mut out = join_path(base, p);
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

fn font_file(name: &str) -> bool {
    matches!(ext_of(name).as_str(), ".otf" | ".ttf" | ".ttc" | ".woff" | ".woff2" | ".eot" | ".pfb" | ".pfa" | ".dfont" | ".cff" | ".odttf")
}

fn book_document(name: &str) -> bool {
    matches!(ext_of(name).as_str(), ".xhtml" | ".xht" | ".html" | ".htm" | ".opf" | ".ncx" | ".xml")
}

/// The two ways a publisher scrambles an embedded font so it can't simply be copied out. The
/// book's own text isn't touched, so a book with only this reads as it should.
const FONT_OBFUSCATION: [&str; 2] = ["http://www.idpf.org/2008/embedding", "http://ns.adobe.com/pdf/enc#RC"];

/// Finds copy protection, so that a book is refused with a plain message instead of showing
/// unreadable chapters. Nothing here removes it or reads what it protects.
fn protection(zip: &Zip, src: &dyn Source) -> Result<()> {
    if zip.any_encrypted() {
        return Err(Error::Encrypted);
    }
    let Some(i) = zip.find_ci("META-INF/encryption.xml") else { return Ok(()) };
    let Ok(raw) = zip.read(src, i, MAX_META) else { return looks_locked(zip, src) };
    let text = decode_text(&raw);
    struct Data {
        algo: String,
        uri: String,
    }
    let mut data: Vec<Data> = Vec::new();
    let mut cur: Option<Data> = None;
    let mut elements = 0usize;
    for t in Lexer::new(&text, true) {
        match t {
            Tok::Start { name, attrs, .. } => {
                elements += 1;
                match local(name) {
                    "EncryptedData" => cur = Some(Data { algo: String::new(), uri: String::new() }),
                    "EncryptionMethod" => {
                        if let Some(c) = cur.as_mut() {
                            c.algo = attr_local(&attrs, "Algorithm").unwrap_or_default();
                        }
                    }
                    "CipherReference" => {
                        if let Some(c) = cur.as_mut() {
                            c.uri = attr_local(&attrs, "URI").unwrap_or_default();
                        }
                    }
                    _ => {}
                }
            }
            Tok::End { name } if local(name) == "EncryptedData" => {
                if let Some(c) = cur.take() {
                    if data.len() < MAX_ZIP_ENTRIES {
                        data.push(c);
                    }
                }
            }
            _ => {}
        }
    }
    if elements == 0 {
        // Not XML at all: a list that can't be read.
        return looks_locked(zip, src);
    }
    for d in data {
        let target = percent_decode(&d.uri);
        if FONT_OBFUSCATION.contains(&d.algo.trim()) {
            // A chapter under it doesn't read, whatever it's called.
            if book_document(&target) {
                return Err(Error::Protected);
            }
        } else if !font_file(&target) {
            // A font on its own locked away doesn't stop the book reading.
            return Err(Error::Protected);
        }
    }
    Ok(())
}

/// Decides when encryption.xml can't be read: a licence beside it, or chapters that aren't text,
/// are what a locked book looks like. Otherwise it's only a damaged list.
fn looks_locked(zip: &Zip, src: &dyn Source) -> Result<()> {
    for n in ["META-INF/rights.xml", "META-INF/license.lcpl", "META-INF/sinf.xml"] {
        if zip.find_ci(n).is_some() {
            return Err(Error::Protected);
        }
    }
    for (i, e) in zip.entries.iter().enumerate() {
        if dir_of(&e.name).eq_ignore_ascii_case("META-INF") || !book_document(&e.name) || e.name.to_ascii_lowercase().ends_with(".opf") {
            continue;
        }
        let Ok(head) = zip.read_prefix(src, i, 4096) else { continue };
        return unreadable_text(&head);
    }
    Ok(())
}

/// Any chapter is text, and encrypted data can't look like it for long.
fn unreadable_text(b: &[u8]) -> Result<()> {
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        return Ok(());
    }
    // The last few bytes may be part of a character cut off by the 4096.
    for cut in 0..4 {
        if cut > b.len() {
            break;
        }
        let s = &b[..b.len() - cut];
        if std::str::from_utf8(s).is_ok() && !s.contains(&0) {
            return Ok(());
        }
    }
    Err(Error::Protected)
}

impl Epub {
    /// Opens an EPUB: reads its archive directory and package, and stops at a book that is locked.
    pub fn open(src: &dyn Source) -> Result<Epub> {
        let zip = Zip::open(src, MAX_ZIP_ENTRIES)?;
        protection(&zip, src)?;
        let ci = zip.find_ci("META-INF/container.xml").ok_or(Error::NotABook)?;
        let cont = zip.read(src, ci, MAX_META)?;
        let opf_path = parse_container(&cont).ok_or(Error::NotABook)?;
        let oi = Self::lookup(&zip, &opf_path).ok_or(Error::NotABook)?;
        let opf = parse_opf(&zip.read(src, oi, MAX_META)?);
        let base = dir_of(&opf_path);
        let by_id: HashMap<&str, &str> = opf.manifest.iter().map(|(i, h, _)| (i.as_str(), h.as_str())).collect();
        let resolve = |href: &str| -> String {
            let p = href.split('#').next().unwrap_or("");
            join_path(&base, p)
        };
        let mut spine = Vec::new();
        for (idref, linear) in &opf.itemrefs {
            if let Some(h) = by_id.get(idref.as_str()).filter(|h| !h.is_empty()) {
                if linear != "no" {
                    spine.push(resolve(h));
                }
            }
        }
        if spine.is_empty() {
            return Err(Error::NoText);
        }
        // Contents: the EPUB 2 NCX (most books, EPUB 3 included, still ship one).
        let mut toc = Vec::new();
        if let Some(ncx) = by_id.get(opf.toc_id.as_str()).filter(|h| !h.is_empty()) {
            let ncx_path = resolve(ncx);
            if let Some(ni) = Self::lookup(&zip, &ncx_path) {
                if let Ok(b) = zip.read(src, ni, MAX_META) {
                    toc = parse_ncx(&b, &dir_of(&ncx_path));
                }
            }
        }
        // EPUB 3 books may have no NCX: the navigation document is the contents.
        if toc.is_empty() {
            let nav = opf.manifest.iter().find(|(_, h, p)| !h.is_empty() && p.split_whitespace().any(|t| t == "nav"));
            if let Some((_, h, _)) = nav {
                let nav_path = resolve(h);
                if let Some(ni) = Self::lookup(&zip, &nav_path) {
                    if let Ok(b) = zip.read(src, ni, MAX_META) {
                        toc = parse_nav(&b, &dir_of(&nav_path));
                    }
                }
            }
        }
        // The cover: the item marked `cover-image`, or the one a `cover` meta names.
        let marked = opf
            .manifest
            .iter()
            .find(|(_, h, p)| !h.is_empty() && p.split_whitespace().any(|t| t == "cover-image"))
            .map(|(_, h, _)| h.as_str());
        let named = if opf.cover_meta.is_empty() { None } else { by_id.get(opf.cover_meta.as_str()).copied().filter(|h| !h.is_empty()) };
        let cover = marked.or(named).map(&resolve).unwrap_or_default();
        Ok(Epub {
            zip,
            spine,
            toc,
            title: opf.titles.first().map(|t| t.trim().to_string()).unwrap_or_default(),
            author: opf.creators.first().map(|t| t.trim().to_string()).unwrap_or_default(),
            language: opf.language,
            description: opf.description,
            date: opf.date,
            series: opf.series,
            series_index: opf.series_index,
            cover,
        })
    }

    /// An archive entry by the path a document names: as written, or with `%20` and the like decoded.
    fn lookup(zip: &Zip, path: &str) -> Option<usize> {
        let p = path.split('#').next().unwrap_or("");
        zip.find(p).or_else(|| {
            let d = percent_decode(p);
            if d != p { zip.find(&d) } else { None }
        })
    }

    pub(crate) fn entry(&self, path: &str) -> Option<usize> {
        Self::lookup(&self.zip, path)
    }

    /// The contents, spine and details of the book (words are added by the caller).
    pub fn info(&self) -> Info {
        Info {
            spine: self.spine.clone(),
            toc: self.toc.clone(),
            words: Vec::new(),
            title: self.title.clone(),
            author: self.author.clone(),
            language: self.language.clone(),
            description: self.description.clone(),
            date: self.date.clone(),
            series: self.series.clone(),
            series_index: self.series_index.clone(),
        }
    }

    /// The cover picture, when the package names one and it is a picture a browser shows (not SVG)
    /// of at most `max` bytes: its media type and bytes.
    pub fn cover(&self, src: &dyn Source, max: usize) -> Option<(&'static str, Vec<u8>)> {
        if self.cover.is_empty() {
            return None;
        }
        let idx = self.entry(&self.cover)?;
        let bytes = self.zip.read(src, idx, max).ok()?;
        let (mime, _) = crate::util::image_type(&bytes)?;
        Some((mime, bytes))
    }

    /// A chapter (or any other document of the book) as safe HTML: scripts, frames, objects, forms,
    /// event handlers and `javascript:` links are gone; its classes, ids, `lang`, `dir`, `epub:type`,
    /// `role` and inline styles stay; the style sheets it links come first as one `<style>` block
    /// (with `html` and `body` selectors turned into `:host`, for a shadow root); pictures and
    /// fonts of the book are `data:` addresses. Links to other documents of the book are rewritten
    /// to the archive path of their target (with their `#` part). The whole answer is at most
    /// [`MAX_CHAPTER_OUTPUT`] bytes: past it fonts are dropped first, then pictures, then the text
    /// is cut where it is.
    ///
    /// Difference from the Go server: it sent the chapter's file as it was with a policy header,
    /// and the browser fetched the styles and pictures one by one (`handleEPUBFile`).
    pub fn chapter(&self, src: &dyn Source, path: &str) -> Result<String> {
        let idx = self.entry(path).ok_or(Error::NotFound)?;
        let in_spine = self.spine.iter().any(|s| s == path.split('#').next().unwrap_or(""));
        if !in_spine && !book_document(&self.zip.entries[idx].name) {
            return Err(Error::NotFound);
        }
        let raw = self.zip.read_prefix(src, idx, MAX_CHAPTER_TEXT as usize)?;
        let text = decode_text(&raw);
        let name = self.zip.entries[idx].name.clone();
        let dir = dir_of(&name);
        let mut out = self.render(src, &text, &dir, true);
        if out.over_cap && out.fonts_used {
            out = self.render(src, &text, &dir, false);
        }
        Ok(out.html)
    }

    fn render(&self, src: &dyn Source, text: &str, dir: &str, fonts: bool) -> Rendered {
        let styles_cap = MAX_CHAPTER_STYLES + if fonts { MAX_CHAPTER_FONTS } else { 0 };
        let body_cap = MAX_CHAPTER_OUTPUT - styles_cap;
        let mut env = EpubEnv {
            epub: self,
            src,
            dir: dir.to_string(),
            css: String::new(),
            sheets: 0,
            pictures: 0,
            fonts_on: fonts,
            font_bytes: 0,
            css_extra: 0,
            body_cap,
        };
        let body = sanitize(text, &mut env, body_cap);
        let mut html = String::with_capacity(env.css.len() + body.len() + 16);
        if !env.css.is_empty() {
            html.push_str("<style>");
            html.push_str(&env.css);
            html.push_str("</style>");
        }
        html.push_str(&body);
        Rendered { over_cap: body.len() + 64 >= body_cap, fonts_used: env.font_bytes > 0, html }
    }
}

struct Rendered {
    html: String,
    over_cap: bool,
    fonts_used: bool,
}

struct EpubEnv<'a> {
    epub: &'a Epub,
    src: &'a dyn Source,
    /// The folder of the document being read.
    dir: String,
    css: String,
    sheets: usize,
    pictures: usize,
    fonts_on: bool,
    font_bytes: usize,
    /// Bytes of `data:` addresses counted against the style allowance.
    css_extra: usize,
    body_cap: usize,
}

fn font_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"wOFF") {
        Some("font/woff")
    } else if b.starts_with(b"wOF2") {
        Some("font/woff2")
    } else if b.starts_with(b"OTTO") {
        Some("font/otf")
    } else if b.starts_with(&[0, 1, 0, 0]) || b.starts_with(b"true") || b.starts_with(b"ttcf") {
        Some("font/ttf")
    } else {
        None
    }
}

impl EpubEnv<'_> {
    /// The bytes of a file the markup or style names, relative to `base`: only the book's own.
    fn file(&self, base: &str, reference: &str, max: usize) -> Option<Vec<u8>> {
        let r = reference.trim();
        let path_part = r.split(['#', '?']).next().unwrap_or("");
        if path_part.is_empty() || path_part.starts_with("//") {
            return None;
        }
        let low = path_part.to_ascii_lowercase();
        if low.contains(':') && low.find(':') < low.find('/').or(Some(usize::MAX)) {
            return None; // an address with a scheme is not the book's
        }
        let full = join_path(base, &percent_decode(path_part));
        let i = self.epub.entry(&full)?;
        let e = &self.epub.zip.entries[i];
        if e.size > max as u64 {
            return None;
        }
        self.epub.zip.read(self.src, i, max).ok()
    }

    /// A picture or font as a `data:` address; `used` is what the output has taken already and
    /// `cap` what it may take.
    fn data_url(&mut self, base: &str, reference: &str, font: bool, used: usize, cap: usize) -> Option<String> {
        let r = reference.trim();
        if let Some(rest) = r.strip_prefix("data:") {
            if font {
                return None;
            }
            // Only a picture of a kind a browser shows, base64 with nothing odd in it.
            let (head, payload) = rest.split_once(',')?;
            let head = head.to_ascii_lowercase();
            let kinds = ["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/avif"];
            let (mime, enc) = head.split_once(';')?;
            if !kinds.contains(&mime) || enc != "base64" {
                return None;
            }
            if payload.len() > MAX_CHAPTER_PICTURE * 4 / 3 + 8
                || !payload.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
            {
                return None;
            }
            let url = format!("data:{mime};base64,{payload}");
            return (used + url.len() <= cap).then_some(url);
        }
        let max = if font { MAX_CHAPTER_FONT } else { MAX_CHAPTER_PICTURE };
        let bytes = self.file(base, r, max)?;
        let mime = if font { font_type(&bytes)? } else { book_image_type(&bytes)? };
        let url = format!("data:{mime};base64,{}", b64_encode(&bytes));
        (used + url.len() <= cap).then_some(url)
    }

    /// A reference inside a style: counted against the style allowance.
    fn css_url(&mut self, base: &str, reference: &str, font: bool) -> Option<String> {
        if font && (!self.fonts_on || self.font_bytes >= MAX_CHAPTER_FONTS) {
            return None;
        }
        let used = self.css.len() + self.css_extra;
        let cap = if font { used + (MAX_CHAPTER_FONTS - self.font_bytes) } else { MAX_CHAPTER_STYLES };
        let url = self.data_url(base, reference, font, used, cap)?;
        if font {
            self.font_bytes += url.len();
        } else {
            self.css_extra += url.len();
        }
        Some(url)
    }

    fn add_css(&mut self, css: String) {
        // The style's own text is held to MAX_CHAPTER_STYLES; fonts are counted separately.
        let own = self.css.len().saturating_sub(self.font_bytes);
        if css.is_empty() || own + css.len() > MAX_CHAPTER_STYLES + self.font_bytes + MAX_CHAPTER_FONTS {
            return;
        }
        self.css.push_str(&css);
    }
}

impl Env for EpubEnv<'_> {
    fn image(&mut self, src: &str, used: usize) -> Option<String> {
        if self.pictures >= MAX_CHAPTER_PICTURES {
            return None;
        }
        let dir = self.dir.clone();
        let url = self.data_url(&dir, src, false, used, self.body_cap)?;
        self.pictures += 1;
        Some(url)
    }
    fn link(&mut self, href: &str) -> Option<String> {
        Some(href_path(&self.dir, href))
    }
    fn rich(&self) -> bool {
        true
    }
    fn stylesheet(&mut self, href: &str) {
        if self.sheets >= MAX_STYLESHEETS || self.css.len() >= MAX_CHAPTER_STYLES + MAX_CHAPTER_FONTS {
            return;
        }
        let Some(bytes) = self.file(&self.dir.clone(), href, MAX_STYLESHEET) else { return };
        self.sheets += 1;
        let text = decode_text(&bytes);
        let sheet_dir = {
            let full = join_path(&self.dir, &percent_decode(href.split(['#', '?']).next().unwrap_or("")));
            dir_of(&full)
        };
        let css = clean_sheet(&text, true, &mut |u, font| self.css_url(&sheet_dir, u, font));
        self.add_css(css);
    }
    fn style_block(&mut self, css: &str) {
        if self.css.len() >= MAX_CHAPTER_STYLES + MAX_CHAPTER_FONTS || css.len() > MAX_STYLESHEET {
            return;
        }
        let dir = self.dir.clone();
        let cleaned = clean_sheet(css, true, &mut |u, font| self.css_url(&dir, u, font));
        self.add_css(cleaned);
    }
    fn style_attr(&mut self, css: &str) -> Option<String> {
        let dir = self.dir.clone();
        Some(clean_declarations(css, &mut |u, font| if font { None } else { self.css_url(&dir, u, false) }))
    }
}
