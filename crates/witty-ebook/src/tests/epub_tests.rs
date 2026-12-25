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
        "<img src=\"wkres:OEBPS/pic.png\"",
        "alt=\"a pic\"",
        "<style>",
        ".own{color:red;}",
        ":host{margin:0;}",
        ".lead{background:url(wkres:OEBPS/pic.png)",
        "@font-face{font-family:Made;src:url(wkres:OEBPS/font.ttf)",
    ] {
        assert!(html.contains(want), "no {want} in {html}");
    }
    assert!(!html.contains("Evil"), "a font from outside stays out: {html}");
    assert!(!html.contains("data:"), "nothing of the book is put inline: {html}");
    // The pictures and the font are asked for by their paths, one by one.
    assert_eq!(book.resource("OEBPS/pic.png").unwrap(), ("image/png", png()));
    assert_eq!(book.resource("OEBPS/font.ttf").unwrap().0, "font/ttf");
    assert_eq!(book.resource("OEBPS/text/one.xhtml").unwrap_err(), Error::NotFound, "a document is no resource");
    assert_eq!(book.resource("OEBPS/missing.png").unwrap_err(), Error::NotFound);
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
fn a_chapter_with_many_large_pictures_loses_nothing() {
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
    assert!(html.len() < 4096, "only the markup counts: {} bytes", html.len());
    assert!(html.contains("First words.") && html.contains("Last words."));
    assert_eq!(html.matches("<img ").count(), 4, "{html}");
    for i in 0..4 {
        assert!(html.contains(&format!("src=\"wkres:p{i}.png\"")), "{html}");
        assert_eq!(book.resource(&format!("p{i}.png")).unwrap().1.len(), 3 << 20, "a 3 MB picture is answered whole");
    }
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

/// A made-up EPUB 3 of two chapters: no NCX, a navigation document, a cover, and a series.
fn epub3(cover_by_meta: bool) -> Vec<u8> {
    let container = br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/package.opf"/></rootfiles></container>"#;
    let cover_item = if cover_by_meta {
        r#"<item id="img" href="art/front.png" media-type="image/png"/>"#
    } else {
        r#"<item id="img" href="art/front.png" media-type="image/png" properties="cover-image"/>"#
    };
    let cover_meta = if cover_by_meta { r#"<meta name="cover" content="img"/>"# } else { "" };
    let opf = format!(
        r##"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Three</dc:title><dc:creator>Some One</dc:creator><dc:language>en</dc:language><dc:description> A made-up tale. </dc:description><dc:date>2019-05-01T00:00:00Z</dc:date><meta property="belongs-to-collection" id="s">A Made Series</meta><meta refines="#s" property="group-position">2</meta>{cover_meta}</metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>{cover_item}<item id="c1" href="text/one.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="text/two.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"##
    );
    let nav = r##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="landmarks"><ol><li><a href="text/two.xhtml">Elsewhere</a></li></ol></nav><nav epub:type="toc" id="toc"><h1>Contents</h1><ol><li><a href="text/one.xhtml">One</a><ol><li><a href="text/one.xhtml#s">Sec <i>A</i></a></li></ol></li><li><span>Part</span><ol><li><a href="text/two.xhtml">Two &amp; more</a></li></ol></li></ol></nav></body></html>"##;
    let png = png();
    zip_of(
        &[
            ("META-INF/container.xml", container),
            ("OEBPS/package.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/text/one.xhtml", b"<html><body><h1 id=\"s\">One</h1><p>First words.</p></body></html>"),
            ("OEBPS/text/two.xhtml", b"<html><body><p>Second words.</p></body></html>"),
            ("OEBPS/art/front.png", &png),
        ],
        true,
    )
}

#[test]
fn an_epub_3_without_an_ncx_has_its_contents_from_the_navigation_document() {
    let book = Book::open_bytes(epub3(false), Format::Epub).unwrap();
    let toc = book.info().toc;
    // Only the `toc` navigation counts (not the landmarks), and a heading with no link passes its entries up.
    assert_eq!(toc.len(), 2, "{toc:?}");
    assert_eq!((toc[0].title.as_str(), toc[0].path.as_str()), ("One", "OEBPS/text/one.xhtml"));
    assert_eq!(toc[0].children.len(), 1);
    assert_eq!((toc[0].children[0].title.as_str(), toc[0].children[0].path.as_str()), ("Sec A", "OEBPS/text/one.xhtml#s"));
    assert_eq!((toc[1].title.as_str(), toc[1].path.as_str()), ("Two & more", "OEBPS/text/two.xhtml"));
    // Every path is one the reader can open.
    for e in [&toc[0], &toc[1]] {
        assert!(book.chapter(&e.path).is_ok());
    }
}

#[test]
fn the_navigation_document_is_used_before_the_ncx() {
    let container = br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/package.opf"/></rootfiles></container>"#;
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Both</dc:title></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="b" href="b.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
    let ncx = br#"<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap><navPoint id="x"><navLabel><text>From the old list</text></navLabel><content src="a.xhtml"/></navPoint></navMap></ncx>"#;
    let nav = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="a.xhtml">Part one</a><ol><li><a href="b.xhtml">Part two</a></li></ol></li></ol></nav></body></html>"#;
    let zip = zip_of(
        &[
            ("META-INF/container.xml", container),
            ("OEBPS/package.opf", opf),
            ("OEBPS/toc.ncx", ncx),
            ("OEBPS/nav.xhtml", nav),
            ("OEBPS/a.xhtml", b"<html><body><p>A.</p></body></html>"),
            ("OEBPS/b.xhtml", b"<html><body><p>B.</p></body></html>"),
        ],
        true,
    );
    let toc = Book::open_bytes(zip, Format::Epub).unwrap().info().toc;
    assert_eq!(toc.len(), 1, "{toc:?}");
    assert_eq!(toc[0].title, "Part one");
    assert_eq!(toc[0].children.len(), 1);
    assert_eq!((toc[0].children[0].title.as_str(), toc[0].children[0].path.as_str()), ("Part two", "OEBPS/b.xhtml"));
}

#[test]
fn a_book_with_neither_ncx_nor_navigation_document_has_a_spine_and_no_contents() {
    let book = Book::open_bytes(minimal_epub(b"<html><body><p>Some words.</p></body></html>", true), Format::Epub).unwrap();
    let info = book.info();
    assert_eq!(info.spine, vec!["c.xhtml"]);
    assert!(info.toc.is_empty());
}

#[test]
fn an_epub_says_its_series_description_year_and_cover() {
    for by_meta in [false, true] {
        let book = Book::open_bytes(epub3(by_meta), Format::Epub).unwrap();
        let info = book.info();
        assert_eq!(info.description, "A made-up tale.");
        assert_eq!((info.series.as_str(), info.series_index.as_str()), ("A Made Series", "2"));
        assert_eq!(info.date, "2019-05-01T00:00:00Z");
        assert_eq!(info.year(), Some(2019));
        let cover = book.cover(2 << 20).expect("a cover");
        assert_eq!((cover.mime, cover.data), ("image/png", png()), "by meta: {by_meta}");
        // Over the limit it is left out rather than cut.
        assert!(book.cover(10).is_none());
    }
    // A book with no cover, and no picture on a first page of its own, has none.
    let plain = minimal_epub(b"<html><body><p>Words.</p></body></html>", true);
    assert!(Book::open_bytes(plain, Format::Epub).unwrap().cover(2 << 20).is_none());
}

#[test]
fn years_are_read_only_from_four_digits() {
    let year = |d: &str| crate::Info { date: d.into(), ..Default::default() }.year();
    assert_eq!(year("2001"), Some(2001));
    assert_eq!(year(" 1999-12-31 "), Some(1999));
    assert_eq!((year(""), year("99"), year("12345"), year("abcd"), year("0999")), (None, None, None, None, None));
}

#[test]
fn a_cover_only_the_first_page_holds_is_found() {
    let container = br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="p.opf"/></rootfiles></container>"#;
    let opf = br#"<package version="2.0"><metadata/><manifest><item id="a" href="t/first.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let book = |page: &str| {
        let bytes = zip_of(
            &[("META-INF/container.xml", container), ("p.opf", opf), ("t/first.xhtml", page.as_bytes()), ("art/front.png", &png())],
            true,
        );
        Book::open_bytes(bytes, Format::Epub).unwrap().cover(2 << 20).map(|c| c.mime)
    };
    let picture = r#"<html><body><div><img src="../art/front.png"/></div></body></html>"#;
    assert_eq!(book(picture), Some("image/png"));
    let drawing = r#"<html><body><svg><image xlink:href="../art/front.png"/></svg></body></html>"#;
    assert_eq!(book(drawing), Some("image/png"));
    // A page of words with a picture in it is no cover.
    let words = format!(r#"<html><body><img src="../art/front.png"/><p>{}</p></body></html>"#, "word ".repeat(60));
    assert_eq!(book(&words), None);
}

#[test]
fn a_title_page_drawn_as_a_picture_shows_it_whatever_its_case() {
    let container = br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="p.opf"/></rootfiles></container>"#;
    let opf = br#"<package version="2.0"><metadata/><manifest><item id="a" href="t/a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let page = br#"<html><body><svg viewBox="0 0 6 9"><image width="6" height="9" xlink:href="../Art/front.PNG"/></svg><img src="none.png" alt="Gone"/></body></html>"#;
    let bytes = zip_of(&[("META-INF/container.xml", container), ("p.opf", opf), ("t/a.xhtml", page), ("art/front.png", &png())], true);
    let html = Book::open_bytes(bytes, Format::Epub).unwrap().chapter("t/a.xhtml").unwrap();
    assert!(html.contains(r#"<img src="wkres:art/front.png""#), "{html}");
    assert!(html.contains("Gone") && !html.contains("none.png"), "{html}");
}
