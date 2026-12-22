// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Tests. The server is a fake that holds made-up books (built here from bytes) and counts what is
//! read of them; nothing here touches a network, and no book is a real one.

use crate::books::Books;
use crate::define::{self, Cache, Dictionary, Entry, Meaning, Sense};
use crate::host::{FileId, FileRef, Hosting, ItemInfo, Put};
use crate::model::{Fail, Who};
use crate::store::Db;
use crate::{notes, prefs, reader, routes, scan};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::sync::{Arc, Mutex};
use witty::module::{Describe, Identify};

// ---- made-up books -------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A stored ZIP file.
fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        out.write_all(&0x0403_4b50u32.to_le_bytes()).unwrap();
        out.write_all(&[20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]).unwrap();
        out.write_all(&crc.to_le_bytes()).unwrap();
        out.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        out.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        out.write_all(&(name.len() as u16).to_le_bytes()).unwrap();
        out.write_all(&[0, 0]).unwrap();
        out.write_all(name.as_bytes()).unwrap();
        out.write_all(data).unwrap();
        central.write_all(&0x0201_4b50u32.to_le_bytes()).unwrap();
        central.write_all(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]).unwrap();
        central.write_all(&crc.to_le_bytes()).unwrap();
        central.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        central.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        central.write_all(&(name.len() as u16).to_le_bytes()).unwrap();
        central.write_all(&[0; 12]).unwrap();
        central.write_all(&offset.to_le_bytes()).unwrap();
        central.write_all(name.as_bytes()).unwrap();
    }
    let at = out.len() as u32;
    out.write_all(&central).unwrap();
    out.write_all(&0x0605_4b50u32.to_le_bytes()).unwrap();
    out.write_all(&[0, 0, 0, 0]).unwrap();
    out.write_all(&(entries.len() as u16).to_le_bytes()).unwrap();
    out.write_all(&(entries.len() as u16).to_le_bytes()).unwrap();
    out.write_all(&(central.len() as u32).to_le_bytes()).unwrap();
    out.write_all(&at.to_le_bytes()).unwrap();
    out.write_all(&[0, 0]).unwrap();
    out
}

/// A tiny valid PNG.
fn png() -> Vec<u8> {
    let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    // A small decoder: the module has no use for one.
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in b64.bytes().filter(|&c| c != b'=') {
        acc = (acc << 6) | table.iter().position(|&t| t == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// An EPUB 2 of two chapters with a table of contents, a picture and a cover, with `title` as its
/// title.
/// A made-up picture of each kind, drawn here.
fn some_gif() -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30])))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Gif)
        .unwrap();
    out
}

fn some_bmp() -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([30, 200, 30])))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Bmp)
        .unwrap();
    out
}

fn some_svg() -> Vec<u8> {
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="90"><rect width="60" height="90" fill="#336699"/><circle cx="30" cy="45" r="20" fill="#ffcc00"/></svg>"##.to_vec()
}

/// Noise that a PNG can't make small: `side` by `side`, from a fixed seed.
fn noise_png(side: u32) -> Vec<u8> {
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let img = image::RgbImage::from_fn(side, side, |_, _| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        image::Rgb([x as u8, (x >> 8) as u8, (x >> 16) as u8])
    });
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn epub_with_cover(title: &str, cover: Vec<u8>) -> Vec<u8> {
    epub(title, Some(&cover))
}

fn epub(title: &str, cover: Option<&[u8]>) -> Vec<u8> {
    epub_turning(title, cover, "")
}

/// The same, with more said on its spine.
fn epub_turning(title: &str, cover: Option<&[u8]>, spine: &str) -> Vec<u8> {
    let container = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let cover_item =
        if cover.is_some() { r#"<item id="cv" href="cover.png" media-type="image/png" properties="cover-image"/>"# } else { "" };
    let opf = format!(
        r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title><dc:creator>Some One</dc:creator><dc:language>en</dc:language><dc:date>2019-05-01</dc:date></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="c1" href="one.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="two.xhtml" media-type="application/xhtml+xml"/>{cover_item}</manifest><spine toc="ncx"{spine}><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#
    );
    let ncx = r##"<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap><navPoint id="a"><navLabel><text>Chapter one</text></navLabel><content src="one.xhtml"/><navPoint id="a2"><navLabel><text>A section</text></navLabel><content src="one.xhtml#sec"/></navPoint></navPoint><navPoint id="b"><navLabel><text>Chapter two</text></navLabel><content src="two.xhtml"/></navPoint></navMap></ncx>"##;
    let one = r##"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title><script>alert(1)</script></head><body onload="x()"><h1 id="sec">Chapter one</h1><p>Some made-up words about a lighthouse keeper, and the lantern.<a href="two.xhtml#n1">1</a></p><script>alert(2)</script></body></html>"##;
    let two = r##"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>The second chapter has the lantern again.</p><p id="n1">A made-up note.</p></body></html>"##;
    let mut files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", container),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/toc.ncx", ncx.as_bytes()),
        ("OEBPS/one.xhtml", one.as_bytes()),
        ("OEBPS/two.xhtml", two.as_bytes()),
    ];
    if let Some(c) = cover {
        files.push(("OEBPS/cover.png", c));
    }
    zip(&files)
}

// ---- the fake server -----------------------------------------------------------------------

#[derive(Default)]
struct World {
    items: HashMap<String, (ItemInfo, Vec<u8>)>,
    /// What each read asked for: (item, start, len).
    reads: Vec<(String, u64, u64)>,
    /// The items the person may open.
    visible: HashSet<String>,
    posters: Vec<(String, String, usize)>,
    put: Option<Put>,
    settings: BTreeMap<String, Value>,
    mine: BTreeMap<String, Value>,
    /// What WittyInk keeps (`reader.ink`); none when it isn't installed.
    ink: Option<BTreeMap<String, Value>>,
    scan_reads: usize,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn add(&self, id: &str, kind: &str, name: &str, title: &str, bytes: Vec<u8>) {
        let info = ItemInfo {
            id: id.into(),
            library: "7".into(),
            kind: kind.into(),
            title: title.into(),
            files: vec![FileRef { index: 0, name: name.into(), path: format!("shelf/{name}"), size: bytes.len() as u64 }],
            has_poster: false,
            updated: "2026-01-01T00:00:00Z".into(),
        };
        let mut w = self.0.lock().unwrap();
        w.visible.insert(id.into());
        w.items.insert(id.into(), (info, bytes));
    }

    fn reads(&self) -> Vec<(String, u64, u64)> {
        self.0.lock().unwrap().reads.clone()
    }

    fn total_read(&self) -> u64 {
        self.reads().iter().map(|r| r.2).sum()
    }
}

impl Hosting for Fake {
    async fn item(&self, id: &str) -> Result<ItemInfo, Fail> {
        self.0.lock().unwrap().items.get(id).map(|(i, _)| i.clone()).ok_or_else(Fail::not_found)
    }

    async fn visible(&self, id: &str) -> Result<(), Fail> {
        if self.0.lock().unwrap().visible.contains(id) { Ok(()) } else { Err(Fail::not_found()) }
    }

    async fn read(&self, file: &FileId, start: u64, len: u64) -> Result<Vec<u8>, Fail> {
        let mut w = self.0.lock().unwrap();
        assert!(len <= 4 << 20, "a read of {len} bytes is more than the server gives in one call");
        w.reads.push((file.item.clone(), start, len));
        if file.scan.is_some() {
            w.scan_reads += 1;
        }
        let bytes = &w.items.get(&file.item).ok_or_else(Fail::not_found)?.1;
        let from = (start as usize).min(bytes.len());
        Ok(bytes[from..(from + len as usize).min(bytes.len())].to_vec())
    }

    async fn put_poster(&self, item: &str, mime: &str, data: Vec<u8>) -> Result<Put, Fail> {
        let mut w = self.0.lock().unwrap();
        let put = w.put.unwrap_or(Put::Done);
        if put == Put::Done {
            w.posters.push((item.into(), mime.into(), data.len()));
            if let Some((i, _)) = w.items.get_mut(item) {
                i.has_poster = true;
            }
        }
        Ok(put)
    }

    async fn settings(&self) -> Result<BTreeMap<String, Value>, Fail> {
        Ok(self.0.lock().unwrap().settings.clone())
    }

    async fn my_settings(&self) -> Result<BTreeMap<String, Value>, Fail> {
        Ok(self.0.lock().unwrap().mine.clone())
    }

    async fn set_my_settings(&self, values: BTreeMap<String, Value>) -> Result<(), Fail> {
        self.0.lock().unwrap().mine.extend(values);
        Ok(())
    }

    async fn ink_fetch(&self) -> Option<BTreeMap<String, Value>> {
        self.0.lock().unwrap().ink.as_ref().map(witty_ink::complete)
    }

    async fn ink_store(&self, values: BTreeMap<String, Value>) -> Result<Option<BTreeMap<String, Value>>, Fail> {
        let mut w = self.0.lock().unwrap();
        let Some(ink) = w.ink.as_mut() else { return Ok(None) };
        if values.is_empty() {
            return Ok(None);
        }
        // What WittyInk does: a value it refuses is refused whole.
        let clean = witty_ink::clean(&values).map_err(|m| Fail::bad(&m))?;
        ink.extend(clean);
        Ok(Some(witty_ink::complete(ink)))
    }
}

async fn chapter_html(books: &Books, host: &Fake, id: &str, path: &str) -> Result<String, Fail> {
    match reader::document(books, host, id, path).await? {
        reader::Document::Html(h) => Ok(h),
        reader::Document::Resource(..) => Err(Fail::bad("a resource")),
    }
}

fn code(r: &Result<impl std::fmt::Debug, Fail>) -> (u16, &'static str) {
    let f = r.as_ref().unwrap_err();
    (f.status, f.code)
}

// ---- the host's routes: info, page, chapter, search ----------------------------------------

#[tokio::test(flavor = "current_thread")]
async fn info_says_what_a_book_has() {
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "The Item Title", epub("A Made-up Tale", None));
    let books = Books::default();
    let v = reader::info(&books, &host, "5").await.unwrap();
    assert_eq!(v["spine"], json!(["OEBPS/one.xhtml", "OEBPS/two.xhtml"]));
    // Two spaces of indentation a level, as the reader draws it, and the path with its fragment.
    assert_eq!(v["toc"][0], json!({"title": "Chapter one", "href": "OEBPS/one.xhtml"}));
    assert_eq!(v["toc"][1], json!({"title": "  A section", "href": "OEBPS/one.xhtml#sec"}));
    assert_eq!(v["toc"][2]["title"], "Chapter two");
    assert_eq!(v["words"].as_array().unwrap().len(), 2);
    assert!(v["words"][0].as_u64().unwrap() > 5);
    assert_eq!((v["title"].as_str(), v["author"].as_str(), v["language"].as_str()), (Some("A Made-up Tale"), Some("Some One"), Some("en")));
}

#[tokio::test(flavor = "current_thread")]
async fn a_book_with_no_title_has_the_items() {
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "The Item Title", epub("", None));
    let v = reader::info(&Books::default(), &host, "5").await.unwrap();
    assert_eq!(v["title"], "The Item Title");
}

#[tokio::test(flavor = "current_thread")]
async fn chapters_are_safe_and_search_finds_words() {
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", None));
    let books = Books::default();
    let html = chapter_html(&books, &host, "5", "OEBPS/one.xhtml").await.unwrap();
    assert!(html.contains("lighthouse keeper"), "{html}");
    assert!(!html.contains("<script") && !html.contains("alert") && !html.contains("onload"), "{html}");
    // A link to another chapter is its path in the book, with the part after the #.
    assert!(html.contains("OEBPS/two.xhtml#n1"), "{html}");
    assert_eq!(code(&chapter_html(&books, &host, "5", "OEBPS/none.xhtml").await), (404, "EBOOK404"));
    assert_eq!(code(&chapter_html(&books, &host, "5", "").await).0, 400);

    let v = reader::search(&books, &host, "5", "lantern").await.unwrap();
    let hits = v["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["chapter"], 0);
    assert!(hits[0]["snippet"].as_str().unwrap().contains("lantern"));
    assert_eq!(hits[0]["quote"], "lantern");
    assert_eq!(reader::search(&books, &host, "5", "  ").await.unwrap()["hits"], json!([]));
    assert_eq!(reader::search(&books, &host, "5", "zebra").await.unwrap()["hits"], json!([]));
}

#[tokio::test(flavor = "current_thread")]
async fn a_chapters_pictures_are_asked_for_by_path() {
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", Some(&png())));
    let books = Books::default();
    match reader::document(&books, &host, "5", "OEBPS/cover.png").await.unwrap() {
        reader::Document::Resource(mime, bytes) => assert_eq!((mime, bytes), ("image/png", png())),
        reader::Document::Html(_) => panic!("a picture is no chapter"),
    }
    // Chapters are still chapters, and what isn't in the book is not found.
    assert!(matches!(reader::document(&books, &host, "5", "OEBPS/one.xhtml").await.unwrap(), reader::Document::Html(_)));
    assert_eq!(code(&reader::document(&books, &host, "5", "OEBPS/nothing.png").await), (404, "EBOOK404"));
}

#[tokio::test(flavor = "current_thread")]
async fn a_search_gives_at_most_200_hits() {
    let host = Fake::default();
    let words = "needle ".repeat(500);
    host.add("5", "book", "many.txt", "Many", words.into_bytes());
    let v = reader::search(&Books::default(), &host, "5", "needle").await.unwrap();
    assert_eq!(v["hits"].as_array().unwrap().len(), 200);
}

#[tokio::test(flavor = "current_thread")]
async fn a_book_of_text_has_no_page_pictures() {
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", None));
    assert_eq!(code(&reader::page(&host, "5").await), (409, "WM4016"));
}

#[tokio::test(flavor = "current_thread")]
async fn what_is_not_a_book_this_reader_reads_is_said() {
    let host = Fake::default();
    host.add("1", "movie", "film.epub", "F", epub("F", None));
    host.add("2", "book", "scan.pdf", "P", b"%PDF-1.4".to_vec());
    let books = Books::default();
    assert_eq!(code(&reader::info(&books, &host, "1").await), (404, "WM4019"));
    assert_eq!(code(&reader::info(&books, &host, "2").await), (404, "WM4019"));
    assert_eq!(code(&reader::info(&books, &host, "99").await), (404, "EBOOK404"));
}

#[tokio::test(flavor = "current_thread")]
async fn every_format_the_crate_converts_is_read() {
    let host = Fake::default();
    host.add("1", "book", "a.txt", "A", b"Chapter 1\n\nSome plain words here.".to_vec());
    host.add("2", "book", "b.md", "B", b"# Heading\n\nSome *marked* words.".to_vec());
    host.add(
        "3",
        "book",
        "c.html",
        "C",
        b"<html><head><title>Page</title></head><body><h1>Head</h1><p>Words in a page.</p></body></html>".to_vec(),
    );
    host.add(
        "4",
        "book",
        "d.fb2",
        "D",
        br#"<?xml version="1.0"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0"><description><title-info><book-title>Tale</book-title></title-info></description><body><section><p>Words of a tale.</p></section></body></FictionBook>"#.to_vec(),
    );
    host.add("5", "book", "e.rtf", "E", br"{\rtf1\ansi Words in rich text.\par}".to_vec());
    let books = Books::default();
    for id in ["1", "2", "3", "4", "5"] {
        let v = reader::info(&books, &host, id).await.unwrap();
        let spine = v["spine"].as_array().unwrap();
        assert!(!spine.is_empty(), "book {id}");
        let html = chapter_html(&books, &host, id, spine[0].as_str().unwrap()).await.unwrap();
        assert!(html.contains("ords"), "book {id}: {html}");
    }
    assert!(books.count() <= 3, "only a few books are kept");
}

#[tokio::test(flavor = "current_thread")]
async fn a_locked_book_is_refused_in_words() {
    let host = Fake::default();
    let d = zip(&[
        ("mimetype", b"application/epub+zip"),
        ("META-INF/encryption.xml", br#"<encryption><EncryptedData/></encryption>"#),
        ("META-INF/rights.xml", b"<rights/>"),
    ]);
    host.add("5", "book", "locked.epub", "L", d);
    let r = reader::info(&Books::default(), &host, "5").await;
    assert_eq!(r.as_ref().unwrap_err().status, 422);
}

// ---- reading the file a part at a time -----------------------------------------------------

#[tokio::test(flavor = "current_thread")]
async fn a_book_is_read_in_ranges_and_not_whole() {
    let host = Fake::default();
    // An EPUB with a large picture the reader never asks for: it isn't read.
    let big = vec![7u8; 3 << 20];
    let container = br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#;
    let opf = br#"<package><manifest><item id="c" href="c.xhtml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
    let d = zip(&[
        ("META-INF/container.xml", container),
        ("c.opf", opf),
        ("big.bin", &big),
        ("c.xhtml", b"<html><body><p>Short words.</p></body></html>"),
    ]);
    let size = d.len() as u64;
    host.add("5", "book", "big.epub", "Big", d);
    let books = Books::default();
    reader::info(&books, &host, "5").await.unwrap();
    chapter_html(&books, &host, "5", "c.xhtml").await.unwrap();
    assert!(host.total_read() < size / 4, "read {} of {size}", host.total_read());
    assert!(host.reads().iter().all(|r| r.2 <= 4 << 20));
}

#[tokio::test(flavor = "current_thread")]
async fn books_are_kept_and_read_again_when_they_change() {
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", None));
    let books = Books::default();
    reader::info(&books, &host, "5").await.unwrap();
    let first = host.reads().len();
    reader::info(&books, &host, "5").await.unwrap();
    chapter_html(&books, &host, "5", "OEBPS/two.xhtml").await.unwrap();
    // The second info reads nothing more; the chapter reads only its own entry.
    let after_chapter = host.reads().len();
    assert!(after_chapter > first);
    chapter_html(&books, &host, "5", "OEBPS/two.xhtml").await.unwrap();
    // The server says the book changed: it is another book, opened afresh.
    host.0.lock().unwrap().items.get_mut("5").unwrap().0.updated = "2026-02-02T00:00:00Z".into();
    let before = host.reads().len();
    reader::info(&books, &host, "5").await.unwrap();
    assert!(host.reads().len() > before);
    assert_eq!(books.count(), 1, "the old copy is let go");
    // More than three books: the oldest go.
    for i in 10..16 {
        host.add(&i.to_string(), "book", "t.txt", "T", format!("Chapter {i}\n\nWords.").into_bytes());
        reader::info(&books, &host, &i.to_string()).await.unwrap();
    }
    assert_eq!(books.count(), 3);
}

#[tokio::test(flavor = "current_thread")]
async fn a_big_converted_book_opens_and_its_text_is_kept_off_memory() {
    let dir = tempfile::tempdir().unwrap();
    let host = Fake::default();
    // A text book of about 30 MiB: no limit of the module turns it away.
    let words = "A line of made-up words for a long book.\n".repeat(750_000);
    host.add("5", "book", "huge.txt", "H", words.into_bytes());
    let books = Books::new(Some(dir.path().join("cache")));
    let info = reader::info(&books, &host, "5").await.unwrap();
    assert!(!info["spine"].as_array().unwrap().is_empty());
    let first = info["spine"][0].as_str().unwrap().to_owned();
    let html = chapter_html(&books, &host, "5", &first).await.unwrap();
    assert!(html.contains("made-up words"));
    // Its chapters are files in the cache folder while it is open, and gone when it is let go.
    let files = || std::fs::read_dir(dir.path().join("cache")).unwrap().flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap()).count();
    assert!(files() > 0, "the chapters are on disk");
    drop(books);
    assert_eq!(files(), 0, "and go with the book");
}

// ---- notes ---------------------------------------------------------------------------------

fn db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap().with_clock(|| 1_700_000_000);
    (dir, db)
}

fn who(id: i64) -> Who {
    Who { id: id.to_string() }
}

#[tokio::test(flavor = "current_thread")]
async fn notes_are_added_listed_changed_and_removed() {
    let (_d, db) = db();
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", None));
    let me = who(1);
    let body = json!({"kind": "highlight", "chapter": 1, "pos": 1.25, "quote": "the lantern", "prefix": "about ", "suffix": ", and", "color": "#ff8800", "note": "nice"});
    let added = notes::add(&host, &db, &me, "5", body.to_string().as_bytes()).await.unwrap();
    let id = added["annotation"]["id"].as_i64().unwrap();
    assert_eq!(added["annotation"]["itemId"], "5");
    assert_eq!(added["annotation"]["created"], 1_700_000_000);
    notes::add(&host, &db, &me, "5", br#"{"kind":"bookmark","chapter":0,"pos":0.5,"data":"ignored"}"#).await.unwrap();
    let list = notes::list(&host, &db, &me, "5").await.unwrap();
    let list = list["annotations"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["kind"], "bookmark", "in reading order");
    assert!(list[0].get("data").is_none(), "a bookmark keeps no data");
    assert_eq!(list[1]["quote"], "the lantern");
    // Only the colour and the words change.
    notes::update(&host, &db, &me, "5", &id.to_string(), br##"{"color":"green","note":"better","quote":"x"}"##).await.unwrap();
    let list = notes::list(&host, &db, &me, "5").await.unwrap();
    assert_eq!(
        (list["annotations"][1]["color"].as_str(), list["annotations"][1]["note"].as_str(), list["annotations"][1]["quote"].as_str()),
        (Some("green"), Some("better"), Some("the lantern"))
    );
    // Someone else's notes aren't mine, and aren't theirs to change.
    let other = who(2);
    assert_eq!(notes::list(&host, &db, &other, "5").await.unwrap()["annotations"], json!([]));
    assert_eq!(code(&notes::update(&host, &db, &other, "5", &id.to_string(), br#"{"color":"blue"}"#).await), (404, "EBOOK404"));
    assert_eq!(code(&notes::remove(&host, &db, &other, "5", &id.to_string()).await).0, 404);
    notes::remove(&host, &db, &me, "5", &id.to_string()).await.unwrap();
    assert_eq!(notes::list(&host, &db, &me, "5").await.unwrap()["annotations"].as_array().unwrap().len(), 1);
    assert_eq!(code(&notes::remove(&host, &db, &me, "5", &id.to_string()).await).0, 404, "already gone");
}

#[tokio::test(flavor = "current_thread")]
async fn notes_are_checked() {
    let (_d, db) = db();
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", None));
    let me = who(1);
    let add = |v: Value| {
        let (host, db, me) = (host.clone(), &db, &me);
        async move { notes::add(&host, db, me, "5", v.to_string().as_bytes()).await }
    };
    assert_eq!(code(&add(json!({"kind": "note"})).await), (400, "EBOOK400"));
    assert_eq!(code(&add(json!({"kind": "highlight", "color": "purple"})).await).0, 400);
    assert_eq!(code(&add(json!({"kind": "highlight", "color": "#12345"})).await).0, 400);
    // Ink is JSON, at most 256 KB.
    assert_eq!(code(&add(json!({"kind": "ink", "data": "{not json"})).await).0, 400);
    let big = format!("[{}0]", "0,".repeat(crate::notes::MOST_INK / 2));
    assert_eq!(code(&add(json!({"kind": "ink", "data": big})).await), (413, "WM4018"));
    let ink = add(json!({"kind": "ink", "chapter": 2, "pos": 2.5, "data": "{\"pts\":[1,2,3]}"})).await.unwrap();
    assert_eq!(ink["annotation"]["data"], "{\"pts\":[1,2,3]}");
    // Long words are cut: a quote at 4000 characters, the words around it at 200, a note at 10000.
    let long = add(json!({"kind": "highlight", "quote": "q".repeat(5000), "prefix": "p".repeat(300), "suffix": "s".repeat(300), "note": "n".repeat(11000)})).await.unwrap();
    let a = &long["annotation"];
    assert_eq!(
        (
            a["quote"].as_str().unwrap().len(),
            a["prefix"].as_str().unwrap().len(),
            a["suffix"].as_str().unwrap().len(),
            a["note"].as_str().unwrap().len()
        ),
        (4000, 200, 200, 10_000)
    );
    // A book the person can't open has no notes of theirs.
    host.0.lock().unwrap().visible.clear();
    assert_eq!(code(&add(json!({"kind": "bookmark"})).await), (404, "EBOOK404"));
    assert_eq!(code(&notes::list(&host, &db, &me, "5").await).0, 404);
    assert_eq!(code(&notes::list(&host, &db, &me, "nope").await).0, 404);
}

#[tokio::test(flavor = "current_thread")]
async fn a_book_holds_20000_notes() {
    let (_d, db) = db();
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", None));
    assert_eq!(notes::MOST_NOTES, 20_000);
    // One note short of the most: put in directly, as the route would 20,000 times.
    {
        let n = crate::store::Note { item_id: "5".into(), kind: "bookmark".into(), ..Default::default() };
        let c = db.count("1", "5").unwrap();
        assert_eq!(c, 0);
        db.add_many("1", &n, notes::MOST_NOTES).unwrap();
    }
    let r = notes::add(&host, &db, &who(1), "5", br#"{"kind":"bookmark"}"#).await;
    assert_eq!(code(&r), (413, "WM4018"));
    assert_eq!(r.unwrap_err().message, "this book has as many notes as it can hold");
    // Another person, or another book, has room.
    notes::add(&host, &db, &who(2), "5", br#"{"kind":"bookmark"}"#).await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn an_account_that_goes_takes_its_notes_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::state::State::new(Some(dir.path().to_path_buf()));
    let host = Fake::default();
    host.add("5", "book", "tale.epub", "T", epub("Tale", None));
    let db = state.db().unwrap();
    notes::add(&host, &db, &who(1), "5", br#"{"kind":"bookmark"}"#).await.unwrap();
    notes::add(&host, &db, &who(2), "5", br#"{"kind":"bookmark"}"#).await.unwrap();
    prefs::put(&host, &db, &who(1), br#"{"values":{"pen":1}}"#).await.unwrap();
    state.heard(witty::events::USER_DELETED, &json!({"user": "1"})).unwrap();
    assert_eq!(db.count("1", "5").unwrap(), 0);
    assert_eq!(db.count("2", "5").unwrap(), 1, "somebody else's stay");
    assert_eq!(prefs::get(&host, &db, &who(1)).await.unwrap()["values"], json!({}));
    // A backup, a quiet and a restore leave the folder whole.
    state.flush().unwrap();
    state.quiesce().unwrap();
    assert_eq!(state.db().err().unwrap().status, 503);
    state.restore();
    assert_eq!(state.db().unwrap().count("2", "5").unwrap(), 1);
}

// ---- settings ------------------------------------------------------------------------------

#[tokio::test(flavor = "current_thread")]
async fn settings_are_the_pages_rows_and_what_the_reader_keeps() {
    let (_d, db) = db();
    let host = Fake::default();
    host.0.lock().unwrap().mine = BTreeMap::from([("layout".to_owned(), json!("auto")), ("textSize".to_owned(), json!(100))]);
    let me = who(1);
    let saved = json!({"values": {"layout": "book", "textSize": 400, "font": "nonsense", "wittyink": {"pen": 3}, "books": {"abc": {"textSize": 120}}}});
    prefs::put(&host, &db, &me, saved.to_string().as_bytes()).await.unwrap();
    let got = prefs::get(&host, &db, &me).await.unwrap()["values"].clone();
    assert_eq!(got["layout"], "book", "the page's rows are the server's");
    assert_eq!(got["textSize"], 250, "brought into range");
    assert!(got.get("font").is_none(), "what doesn't fit is dropped");
    assert_eq!(got["wittyink"]["pen"], 3);
    assert_eq!(got["books"]["abc"]["textSize"], 120, "choices for one book, by its key");
    // The page and the reader are one place.
    assert_eq!(host.0.lock().unwrap().mine["layout"], "book");
    // It replaces what was kept.
    prefs::put(&host, &db, &me, br#"{"values":{"other":true}}"#).await.unwrap();
    let got = prefs::get(&host, &db, &me).await.unwrap()["values"].clone();
    assert!(got.get("wittyink").is_none() && got["other"] == true);
    // At most 16 KB written out.
    let big = json!({"values": {"x": "a".repeat(17 * 1024)}});
    assert_eq!(code(&prefs::put(&host, &db, &me, big.to_string().as_bytes()).await), (413, "WM4018"));
    assert_eq!(code(&prefs::put(&host, &db, &me, b"[]").await).0, 400);
    // Another person has their own.
    assert_eq!(prefs::get(&host, &db, &who(2)).await.unwrap()["values"].get("other"), None);
}

#[tokio::test(flavor = "current_thread")]
async fn the_study_tools_are_wittyinks_and_the_reader_works_without_it() {
    let (_d, db) = db();
    let host = Fake::default();
    let me = who(1);
    // Without WittyInk nothing of the study tools is kept or said, and nothing fails.
    let put = json!({"values": {"layout": "book", "pressure": false, "meaningYellow": "key"}});
    let got = prefs::put(&host, &db, &me, put.to_string().as_bytes()).await.unwrap();
    assert_eq!(got["values"]["layout"], "book");
    assert!(got["values"].get("pressure").is_none());
    assert!(db.settings("1").unwrap().unwrap().find("pressure").is_none(), "the module keeps none of them");
    // With it, they go there and come back with the module's own, and are not kept here.
    host.0.lock().unwrap().ink = Some(BTreeMap::new());
    let got = prefs::put(&host, &db, &me, put.to_string().as_bytes()).await.unwrap();
    assert_eq!((got["values"]["pressure"].clone(), got["values"]["meaningYellow"].clone()), (json!(false), json!("key")));
    assert_eq!(got["values"]["snap"], true, "the defaults of the rest");
    assert!(db.settings("1").unwrap().unwrap().find("meaningYellow").is_none());
    let read = prefs::get(&host, &db, &me).await.unwrap();
    assert_eq!(read["values"]["pressure"], false);
    assert_eq!(read["values"]["layout"], "book");
    assert_eq!(read["define"], true, "the module has a dictionary");
    // A refused value is refused whole: nothing of that save is kept, and it is the reader's own 400.
    let bad = json!({"values": {"layout": "scroll", "meaningGreen": "x".repeat(41)}});
    assert_eq!(code(&prefs::put(&host, &db, &me, bad.to_string().as_bytes()).await).0, 400);
    assert_eq!(prefs::get(&host, &db, &me).await.unwrap()["values"]["layout"], "book");
    // The administrator's switch is the module's `define`.
    host.0.lock().unwrap().settings.insert("dictionary".into(), json!(false));
    assert_eq!(prefs::get(&host, &db, &me).await.unwrap()["define"], false);
}

// ---- definitions ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeDictionary {
    asked: Mutex<Vec<String>>,
    answer: Mutex<Option<Result<Vec<Entry>, Fail>>>,
}

impl Dictionary for FakeDictionary {
    async fn fetch(&self, word: &str) -> Result<Vec<Entry>, Fail> {
        self.asked.lock().unwrap().push(word.to_owned());
        self.answer.lock().unwrap().clone().unwrap_or(Ok(vec![]))
    }
}

fn entry(senses: usize) -> Entry {
    let definitions = (0..senses).map(|i| Sense { definition: format!("sense {i}"), example: String::new() }).collect();
    Entry { word: "lantern".into(), phonetic: "/x/".into(), meanings: vec![Meaning { part_of_speech: "noun".into(), definitions }] }
}

#[tokio::test(flavor = "current_thread")]
async fn definitions_are_looked_up_once_and_kept_short() {
    let host = Fake::default();
    let dict = FakeDictionary::default();
    let cache = Cache::default();
    *dict.answer.lock().unwrap() = Some(Ok(vec![entry(5)]));
    let v = routes::do_define(&host, &dict, &cache, "  \"Lantern,\"").await.unwrap();
    assert_eq!(v["definitions"][0]["meanings"][0]["definitions"].as_array().unwrap().len(), 3);
    assert_eq!(v["definitions"][0]["meanings"][0]["partOfSpeech"], "noun");
    routes::do_define(&host, &dict, &cache, "LANTERN").await.unwrap();
    assert_eq!(*dict.asked.lock().unwrap(), vec!["lantern".to_owned()], "asked once, in lower case, without the marks around it");
    // A word it doesn't know is an empty list.
    *dict.answer.lock().unwrap() = Some(Ok(vec![]));
    assert_eq!(routes::do_define(&host, &dict, &cache, "zzyzx").await.unwrap(), json!({"definitions": []}));
    // Not one word.
    assert_eq!(code(&routes::do_define(&host, &dict, &cache, "...").await), (400, "EBOOK400"));
    assert_eq!(code(&routes::do_define(&host, &dict, &cache, &"a".repeat(41)).await).0, 400);
    assert_eq!(define::clean("don't-").unwrap(), "don't-");
    // The dictionary doesn't answer.
    *dict.answer.lock().unwrap() = Some(Err(Fail::new(502, "EBOOK502", "the dictionary did not answer")));
    assert_eq!(code(&routes::do_define(&host, &dict, &cache, "other").await).0, 502);
}

#[tokio::test(flavor = "current_thread")]
async fn definitions_are_off_when_the_administrator_says() {
    let host = Fake::default();
    let dict = FakeDictionary::default();
    host.0.lock().unwrap().settings.insert("dictionary".into(), json!(false));
    assert_eq!(code(&routes::do_define(&host, &dict, &Cache::default(), "lantern").await), (404, "WM4017"));
    assert!(dict.asked.lock().unwrap().is_empty(), "nothing was sent");
}

// ---- the scan ------------------------------------------------------------------------------

fn identify(path: &str) -> witty::module::Identified {
    scan::identify(&Identify { library: "7".into(), kind: "books".into(), path: path.into(), ..Identify::default() })
}

#[test]
fn every_book_format_is_claimed_and_nothing_else() {
    for ext in crate::formats::extensions() {
        let r = identify(&format!("Fiction/Series/Some Tale{ext}"));
        assert!(r.claim, "{ext}");
        assert_eq!(r.kind.as_deref(), Some("book"));
        assert_eq!(r.title.as_deref(), Some("Some Tale"));
        assert_eq!(r.group.as_deref(), Some("Fiction/Series/Some Tale"));
    }
    assert!(identify("a/B.MOBI").claim, "endings are read in any case");
    for no in ["a/b.pdf", "a/b.cbz", "a/b.jpg", "a/noending", "a/.epub", "a/b.epub.bak"] {
        assert!(!identify(no).claim, "{no}");
    }
}

async fn described(host: &Fake, id: &str) -> witty::module::Described {
    scan::describe(
        &Books::default(),
        host,
        &Describe { item: id.into(), library: "7".into(), kind: "book".into(), path: "book.epub".into(), ..Default::default() },
    )
    .await
    .unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn a_book_describes_itself_from_its_start() {
    let host = Fake::default();
    host.add("1", "book", "tale.epub", "tale", epub("A Made-up Tale", None));
    let d = described(&host, "1").await;
    assert_eq!(d.title.as_deref(), Some("A Made-up Tale"));
    assert_eq!(d.year, Some(2019));
    assert_eq!(d.fields["author"], "Some One");
    assert_eq!(d.fields["language"], "en");
    {
        let w = host.0.lock().unwrap();
        assert!(w.scan_reads > 0, "the scan's own way in is asked first");
    }
    // Pages that turn right to left are said so.
    assert!(!d.fields.contains_key("reading"));
    let turned = epub_turning("A Made-up Tale", None, r#" page-progression-direction="rtl""#);
    host.add("9", "book", "back.epub", "back", turned);
    assert_eq!(described(&host, "9").await.fields["reading"], "rtl");
    // A text book keeps no details but its words: nothing to say, and the file's name stays.
    host.add("2", "book", "plain.txt", "plain", b"Some words.".to_vec());
    let d = described(&host, "2").await;
    assert_eq!((d.title, d.year, d.fields.len()), (None, None, 0));
    // A converted book whose details aren't in the first reads is skipped, not read whole.
    let mut heavy = vec![0u8; 82];
    heavy[60..68].copy_from_slice(b"BOOKMOBI");
    heavy[76..78].copy_from_slice(&1u16.to_be_bytes());
    heavy[78..82].copy_from_slice(&(5u32 << 20).to_be_bytes());
    heavy.resize(6 << 20, 0);
    host.add("3", "book", "late.mobi", "late", heavy);
    let before = host.total_read();
    let d = described(&host, "3").await;
    assert_eq!((d.title, d.fields.len()), (None, 0));
    assert!(host.total_read() - before <= 1 << 20, "read {}", host.total_read() - before);
    // Reads go in calls of at most 1 MiB for a scan.
    assert!(host.reads().iter().all(|r| r.2 <= 4 << 20));
}

#[tokio::test(flavor = "current_thread")]
async fn a_cover_becomes_the_poster() {
    let host = Fake::default();
    let books = Books::default();
    host.add("1", "book", "tale.epub", "T", epub("Tale", Some(&png())));
    assert_eq!(scan::cover(&books, &host, "1").await.unwrap(), scan::Cover::Set);
    assert_eq!(host.0.lock().unwrap().posters, vec![("1".to_owned(), "image/png".to_owned(), png().len())]);
    // Now it has one, and nothing more is done: the item event this causes ends here.
    assert_eq!(scan::cover(&books, &host, "1").await.unwrap(), scan::Cover::HasPoster);
    assert_eq!(host.0.lock().unwrap().posters.len(), 1);
    // No cover, a text book, and what isn't a book of ours.
    host.add("2", "book", "nocover.epub", "N", epub("No cover", None));
    assert_eq!(scan::cover(&books, &host, "2").await.unwrap(), scan::Cover::None);
    host.add("3", "book", "plain.txt", "P", b"Words.".to_vec());
    assert_eq!(scan::cover(&books, &host, "3").await.unwrap(), scan::Cover::None);
    host.add("4", "movie", "film.epub", "F", epub("F", Some(&png())));
    assert_eq!(scan::cover(&books, &host, "4").await.unwrap(), scan::Cover::NotMine);
    // A picture that can't be read is left.
    let broken = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec();
    host.add("5", "book", "gif.epub", "G", epub("Gif", Some(&broken)));
    assert_eq!(scan::cover(&books, &host, "5").await.unwrap(), scan::Cover::None);
    // A GIF, a BMP and an SVG are drawn again as JPEGs; one over 2 MB is made to fit.
    for (id, name, bytes) in [("g", "gif", some_gif()), ("b", "bmp", some_bmp()), ("v", "svg", some_svg())] {
        host.add(id, "book", &format!("{name}.epub"), name, epub_with_cover(name, bytes));
        assert_eq!(scan::cover(&books, &host, id).await.unwrap(), scan::Cover::Set, "{name}");
    }
    let noise = noise_png(1500);
    assert!(noise.len() > crate::cover::MOST_COVER, "the picture is over 2 MB: {}", noise.len());
    host.add("n", "book", "noise.epub", "N", epub_with_cover("noise", noise));
    assert_eq!(scan::cover(&books, &host, "n").await.unwrap(), scan::Cover::Set);
    {
        let w = host.0.lock().unwrap();
        for (id, mime, len) in w.posters.iter().filter(|p| ["g", "b", "v", "n"].contains(&p.0.as_str())).map(|p| (&p.0, &p.1, p.2)) {
            assert_eq!(mime, "image/jpeg", "{id}");
            assert!(len <= crate::cover::MOST_COVER && len > 100, "{id}: {len}");
        }
    }
    // An administrator's picture is kept; and a server that doesn't let the module set it (the
    // revision of the Host API that lets a module set the pictures of the items it claims) is said.
    host.add("7", "book", "kept.epub", "K", epub("Kept", Some(&png())));
    host.0.lock().unwrap().put = Some(Put::Kept);
    assert_eq!(scan::cover(&books, &host, "7").await.unwrap(), scan::Cover::Kept);
    host.0.lock().unwrap().put = Some(Put::Refused);
    assert_eq!(scan::cover(&books, &host, "7").await.unwrap(), scan::Cover::Refused);
    // The event says which item.
    host.0.lock().unwrap().put = None;
    host.add("8", "book", "ev.epub", "E", epub("Ev", Some(&png())));
    assert_eq!(scan::on_item(&books, &host, &json!({"item": "8", "library": "7", "kind": "book"})).await.unwrap(), scan::Cover::Set);
    assert_eq!(scan::on_item(&books, &host, &json!({"item": "9", "kind": "movie"})).await.unwrap(), scan::Cover::NotMine);
    // A server may call an item in a books library a video until it is described: the item is still looked at.
    host.0.lock().unwrap().put = None;
    host.add("10", "book", "new.epub", "N", epub("New", Some(&png())));
    assert_eq!(scan::on_item(&books, &host, &json!({"item": "10", "kind": "video"})).await.unwrap(), scan::Cover::Set);
    assert_eq!(scan::on_item(&books, &host, &json!({})).await.unwrap(), scan::Cover::NotMine);
}

// ---- the manifest and the routes agree ------------------------------------------------------

fn json_file(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn api_json_has_the_routes_and_no_others() {
    let api = json_file("api.json");
    let mut found = Vec::new();
    for (path, item) in api["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            found.push((method.to_uppercase(), path.clone(), op["operationId"].as_str().unwrap().to_owned()));
            let host = matches!(op["operationId"].as_str().unwrap(), "readerInfo" | "readerPage" | "readerChapter" | "readerSearch");
            assert_eq!(op["x-witty-auth"] == "host", host, "{path}");
        }
    }
    let mut want: Vec<_> = routes::ROUTES.iter().map(|(m, p, o)| (m.to_string(), p.to_string(), o.to_string())).collect();
    found.sort();
    want.sort();
    assert_eq!(found, want);
}

#[test]
fn the_manifest_names_every_format_and_ending() {
    let m = json_file("witty.json");
    let readers = &m["extends"]["readers"][0];
    let formats: Vec<&str> = readers["formats"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    assert_eq!(formats, crate::formats::ids());
    assert_eq!(readers["view"], "read");
    let ext: Vec<&str> = m["extends"]["scan"]["extensions"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    assert_eq!(ext, crate::formats::extensions());
    assert_eq!(m["extends"]["scan"]["identify"], true);
    assert_eq!(m["extends"]["scan"]["describe"], true);
    let hosts = &m["permissions"].as_array().unwrap().iter().find(|p| p["capability"] == "network").unwrap()["hosts"];
    assert_eq!(hosts, &json!([define::HOST]));
}

#[test]
fn settings_json_has_the_pages_rows() {
    let s = json_file("settings.json");
    let props = s["properties"].as_object().unwrap();
    for (key, _) in [
        ("layout", 0),
        ("pageColour", 0),
        ("font", 0),
        ("textSize", 0),
        ("lineSpacing", 0),
        ("margins", 0),
        ("justify", 0),
        ("brightness", 0),
        ("warmth", 0),
        ("readAloudSpeed", 0),
    ] {
        assert!(prefs::is_row(key), "{key}");
        assert_eq!(props[key]["x-witty-scope"], "person", "{key}");
    }
    assert_eq!(props["dictionary"]["default"], true);
    assert!(props["dictionary"].get("x-witty-scope").is_none(), "the dictionary is the administrator's");
}
