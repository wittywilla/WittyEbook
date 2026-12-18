//! EPUB reading: contents, chapters with their styles, protection and limits.

use std::sync::atomic::Ordering::Relaxed;

use super::*;
use crate::css::{clean_declarations, clean_sheet};
use crate::limits::*;
use crate::zip::Zip;
use crate::{Book, Error, Format, Source};

#[test]
fn an_epub_has_its_spine_contents_and_details() {
    let book = Book::open_bytes(sample_epub(), Format::Epub).unwrap();
    let info = book.info();
    assert_eq!(info.spine, vec!["OEBPS/text/one.xhtml", "OEBPS/text/two%20b.xhtml"]);
    assert_eq!((info.title.as_str(), info.author.as_str(), info.language.as_str()), ("Made Up", "Some One", "en"));
    assert_eq!(info.toc.len(), 2);
    assert_eq!(info.toc[0].title, "Chapter one");
    assert_eq!(info.toc[0].path, "OEBPS/text/one.xhtml");
    assert_eq!(info.toc[0].children.len(), 1);
    assert_eq!(info.toc[0].children[0].path, "OEBPS/text/one.xhtml#sec");
    assert_eq!(info.words.len(), 2);
    assert!(info.words.iter().all(|&w| w > 0));
}

#[test]
fn a_chapter_keeps_the_publishers_look_and_loses_what_runs() {
    let book = Book::open_bytes(sample_epub(), Format::Epub).unwrap();
    let html = book.chapter("OEBPS/text/one.xhtml").unwrap();
    for bad in ["<script", "alert", "onclick", "onload", "evil.test", "@import", "<link", "<head"] {
        assert!(!html.contains(bad), "{bad} in {html}");
    }
    for want in [
        "epub:type=\"noteref\"",
        "class=\"note\"",
        "class=\"lead\"",
        "class=\"head\"",
        "id=\"sec\"",
        // A link to another document is the archive path of its target, as the spine has it.
        "href=\"OEBPS/text/two%20b.xhtml#n1\"",
        "style=\"color:blue;\"",
        "<img src=\"data:image/png;base64,",
        "alt=\"a pic\"",
        "<style>",
        ".own{color:red;}",
        ":host{margin:0;}",
        ".lead{background:url(data:image/png;base64,",
        "@font-face{font-family:Made;src:url(data:font/ttf;base64,",
    ] {
        assert!(html.contains(want), "no {want} in {html}");
    }
    assert!(!html.contains("Evil"), "a font from outside stays out: {html}");
    // A footnote in another chapter is read the same way, by its path.
    let two = book.chapter("OEBPS/text/two%20b.xhtml").unwrap();
    assert!(two.contains("id=\"n1\"") && two.contains("epub:type=\"footnote\"") && two.contains("A made-up note."), "{two}");
    assert_eq!(book.chapter("OEBPS/nothing.xhtml").unwrap_err(), Error::NotFound);
    assert_eq!(book.chapter("OEBPS/pic.png").unwrap_err(), Error::NotFound, "only documents are chapters");
}

#[test]
fn css_that_reaches_out_is_cleaned() {
    let mut pics = |u: &str, font: bool| (u == "p.png" && !font).then(|| "data:image/png;base64,AAAA".to_string());
    let sheet = "@import url(x.css); @charset \"x\"; body, html p{margin:0} a{background:url(p.png)} b{background:url(http://e.test/x)} \
        c{width:expression(alert(1))} d{behavior:url(x.htc)} e{-moz-binding:url(x)} f{position:fixed;top:0} g{content:\"</style><script>\"} \
        h{background:u\\72l(http://e.test)} @media print{i{color:red}} @font-face{font-family:X;src:url(http://e.test/f.woff)}";
    let out = clean_sheet(sheet, true, &mut pics);
    assert!(out.contains(":host{margin:0;}") || out.contains(":host p{margin:0;}") || out.contains(":host :host"), "{out}");
    for bad in ["@import", "@charset", "e.test", "expression", "behavior", "binding", "fixed", "</style", "u\\72l", "@font-face"] {
        assert!(!out.contains(bad), "{bad} in {out}");
    }
    for want in ["a{background:url(data:image/png;base64,AAAA);}", "@media print{i{color:red;}}", "\\3c /style"] {
        assert!(out.contains(want), "no {want} in {out}");
    }
    let attr = clean_declarations("color:red;background:url(//e.test/x);width:1px", &mut pics);
    assert_eq!(attr, "color:red;width:1px;");
}

#[test]
fn a_chapter_over_budget_drops_pictures_not_text() {
    let mut big = png();
    big.resize(3 << 20, 0);
    let files: Vec<(String, Vec<u8>)> = (0..4).map(|i| (format!("p{i}.png"), big.clone())).collect();
    let chapter = format!(
        "<html><body><p>First words.</p>{}<p>Last words.</p></body></html>",
        (0..4).map(|i| format!("<img src=\"p{i}.png\" alt=\"\"/>")).collect::<String>()
    );
    let container = br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
    let opf = br#"<package><manifest><item id="c" href="c.xhtml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
    let mut entries: Vec<(&str, &[u8])> =
        vec![("META-INF/container.xml", container), ("content.opf", opf), ("c.xhtml", chapter.as_bytes())];
    for (n, d) in &files {
        entries.push((n, d));
    }
    let book = Book::open_bytes(zip_of(&entries, false), Format::Epub).unwrap();
    let html = book.chapter("c.xhtml").unwrap();
    assert!(html.len() <= MAX_CHAPTER_OUTPUT, "{} bytes", html.len());
    assert!(html.contains("First words.") && html.contains("Last words."));
    let pics = html.matches("<img ").count();
    assert!((1..4).contains(&pics), "{pics} pictures");
}

#[test]
fn a_book_is_read_with_few_reads() {
    let c = std::sync::Arc::new(Counting::new(sample_epub()));
    let total = c.data.len();
    let book = Book::open(c.clone(), Format::Epub).unwrap();
    // Opening reads the end, the directory and the package, not the book.
    assert!(c.reads.load(Relaxed) <= 8, "{} reads", c.reads.load(Relaxed));
    let before = c.bytes.load(Relaxed);
    let _ = book.chapter("OEBPS/text/two%20b.xhtml").unwrap();
    assert!(c.bytes.load(Relaxed) - before < total, "one chapter is not the whole file");
}

fn patch_central_flags(zip: &mut [u8], flags: u8) {
    let at = zip.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
    zip[at + 8] = flags;
}

#[test]
fn a_password_on_the_archive_is_refused() {
    let mut z = sample_epub();
    patch_central_flags(&mut z, 1);
    assert_eq!(Book::open_bytes(z, Format::Epub).err(), Some(Error::Encrypted));
}

#[test]
fn copy_protection_is_refused_but_font_scrambling_is_not() {
    let container = br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
    let opf = br#"<package><manifest><item id="c" href="c.xhtml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
    let enc = |algo: &str, uri: &str| {
        format!(
            "<encryption><EncryptedData><EncryptionMethod Algorithm=\"{algo}\"/><CipherData><CipherReference URI=\"{uri}\"/></CipherData></EncryptedData></encryption>"
        )
    };
    let make = |e: &str| {
        zip_of(
            &[
                ("META-INF/container.xml", container),
                ("META-INF/encryption.xml", e.as_bytes()),
                ("content.opf", opf),
                ("c.xhtml", b"<p>Words.</p>"),
            ],
            false,
        )
    };
    let font = make(&enc("http://www.idpf.org/2008/embedding", "fonts/a.otf"));
    assert!(Book::open_bytes(font, Format::Epub).is_ok(), "a scrambled font doesn't stop the book");
    let chapter = make(&enc("http://www.idpf.org/2008/embedding", "c.xhtml"));
    assert_eq!(Book::open_bytes(chapter, Format::Epub).err(), Some(Error::Protected));
    let drm = make(&enc("http://www.w3.org/2001/04/xmlenc#aes128-cbc", "c.xhtml"));
    assert_eq!(Book::open_bytes(drm, Format::Epub).err(), Some(Error::Protected));
    // A list that can't be read, beside a licence.
    let lcp = zip_of(
        &[("META-INF/container.xml", container), ("META-INF/license.lcpl", b"{}"), ("content.opf", opf), ("c.xhtml", b"<p>Words.</p>")],
        false,
    );
    assert!(Book::open_bytes(lcp, Format::Epub).is_ok(), "a licence alone is not an encryption list");
    // Chapters that are not text, behind a list that is not XML.
    let mut garbled = vec![0xC3u8, 0x28, 0, 0xA0, 0xA1];
    garbled.extend_from_slice(&[0xFE; 64]);
    let locked = zip_of(
        &[("META-INF/container.xml", container), ("META-INF/encryption.xml", &[0xFF; 8]), ("content.opf", opf), ("c.xhtml", &garbled)],
        false,
    );
    assert_eq!(Book::open_bytes(locked, Format::Epub).err(), Some(Error::Protected));
}

#[test]
fn what_is_not_an_epub_says_so() {
    assert_eq!(Book::open_bytes(b"not a zip at all".to_vec(), Format::Epub).err(), Some(Error::NotABook));
    assert_eq!(Book::open_bytes(zip_map(&[("a.txt", "x")]), Format::Epub).err(), Some(Error::NotABook));
    let no_spine = zip_map(&[
        ("META-INF/container.xml", "<container><rootfiles><rootfile full-path=\"o.opf\"/></rootfiles></container>"),
        ("o.opf", "<package><spine/></package>"),
    ]);
    assert_eq!(Book::open_bytes(no_spine, Format::Epub).err(), Some(Error::NoText));
}

#[test]
fn a_zip_bomb_costs_its_limit() {
    let zeros = vec![0u8; 8 << 20];
    let z = zip_of(&[("big.xhtml", &zeros)], true);
    assert!(z.len() < 100_000, "{} bytes packed", z.len());
    let zip = Zip::open(&z, MAX_ZIP_ENTRIES).unwrap();
    assert_eq!(zip.read(&z, 0, 1 << 20).unwrap_err(), Error::TooBig);
    assert_eq!(zip.read_prefix(&z, 0, 1 << 20).unwrap().len(), 1 << 20);
}

#[test]
fn a_books_directory_is_limited() {
    // Entries with names thousands of folders deep.
    for entries in [300usize, 40] {
        let names: Vec<String> = (0..entries).map(|i| format!("d{i}{}", "/a".repeat(32000))).collect();
        let list: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
        let z = zip_of(&list, false);
        assert_eq!(Book::open_bytes(z, Format::Epub).err(), Some(Error::TooBig), "{entries} entries");
    }
    let many: Vec<String> = (0..11).map(|i| format!("f{i}")).collect();
    let list: Vec<(&str, &[u8])> = many.iter().map(|n| (n.as_str(), &b""[..])).collect();
    assert_eq!(Zip::open(&zip_of(&list, false), 10).err(), Some(Error::TooBig));
}

#[test]
fn a_large_comic_still_opens() {
    let names: Vec<String> = (0..5000).map(|i| format!("Volume 1/Chapter 2/page{i}.jpg")).collect();
    let list: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    let z = zip_of(&list, false);
    assert_eq!(Zip::open(&z, MAX_ZIP_ENTRIES).unwrap().entries.len(), 5000);
}

#[test]
fn a_source_that_answers_short_or_fails_is_handled() {
    struct Short(Vec<u8>);
    impl Source for Short {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(7);
            self.0.as_slice().read_at(off, &mut buf[..n])
        }
    }
    let book = Book::open(Short(sample_epub()), Format::Epub).unwrap();
    assert!(book.chapter("OEBPS/text/one.xhtml").unwrap().contains("Chapter one"));
    struct Failing;
    impl Source for Failing {
        fn len(&self) -> u64 {
            1000
        }
        fn read_at(&self, _: u64, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("no"))
        }
    }
    assert!(matches!(Book::open(Failing, Format::Epub).err(), Some(Error::Io(_))));
}

#[test]
fn errors_have_stable_codes_and_no_book_text() {
    for (e, code) in [
        (Error::Protected, "protected"),
        (Error::Encrypted, "encrypted"),
        (Error::TooBig, "too_big"),
        (Error::NotABook, "not_a_book"),
        (Error::Damaged, "damaged"),
        (Error::Unsupported, "unsupported"),
        (Error::NoText, "no_text"),
        (Error::NotFound, "not_found"),
        (Error::Io(std::io::ErrorKind::NotFound), "io"),
    ] {
        assert_eq!(e.code(), code);
        assert!(!e.to_string().is_empty());
    }
}
