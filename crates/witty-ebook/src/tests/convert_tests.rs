//! Ports of the Go server's `internal/ebook/ebook_test.go`.

use super::*;
use crate::convert::{convert, mobi::palm_decompress};
use crate::markup::decode_text;
use crate::sanitize::{Plain, sanitize};
use crate::{Book, Error, Format};

fn conv(data: &[u8], f: Format) -> crate::convert::Conv {
    convert(data, f).unwrap()
}

#[test]
fn plain_text() {
    let b = conv(b"Chapter 1\n\nFirst <b>not bold</b> para\nsame para.\n\nChapter 2\n\nSecond.", Format::Txt);
    assert_eq!(b.chapters.len(), 2);
    assert_eq!(b.chapters[0].title, "Chapter 1");
    assert!(all_text(&b).contains("First &lt;b&gt;not bold&lt;/b&gt; para same para."), "{}", all_text(&b));
    // The same through the public calls.
    let book = Book::open_bytes(b"Chapter 1\n\nWords.".to_vec(), Format::Txt).unwrap();
    assert_eq!(book.info().toc[0].title, "Chapter 1");
}

#[test]
fn text_encodings() {
    let mut utf16 = vec![0xFF, 0xFE];
    for u in "Café".encode_utf16() {
        utf16.extend_from_slice(&u.to_le_bytes());
    }
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("utf-8", "Café".as_bytes().to_vec()),
        ("bom", b"\xEF\xBB\xBFCaf\xC3\xA9".to_vec()),
        ("cp1252", b"Caf\xE9".to_vec()),
        ("utf-16", utf16),
    ];
    for (name, input) in cases {
        assert_eq!(decode_text(&input), "Café", "{name}");
    }
    let mut named = b"<?xml version=\"1.0\" encoding=\"windows-1251\"?>".to_vec();
    named.extend_from_slice(b"\xCF\xF0\xE8");
    assert!(decode_text(&named).contains("При"));
}

#[test]
fn markdown_cant_inject() {
    let src = "# Title\n\n<script>alert(1)</script>\n\n[bad](javascript:alert(1)) [good](https://example.test/x)\n\n**bold** and *it*\n\n- one\n- two\n\n> quoted\n\n```\ncode <x>\n```\n![pic](http://evil.test/x.png)\n";
    let book = Book::open_bytes(src.as_bytes().to_vec(), Format::Md).unwrap();
    let info = book.info();
    let s: String = info.spine.iter().map(|p| book.chapter(p).unwrap()).collect();
    for bad in ["<script", "javascript:alert(1)\"", "evil.test", "<img"] {
        assert!(!s.contains(bad), "{bad} in {s}");
    }
    for want in [
        "&lt;script&gt;",
        "<a href=\"https://example.test/x\">good</a>",
        "<strong>bold</strong>",
        "<em>it</em>",
        "<li>one</li>",
        "<blockquote>",
        "code &lt;x&gt;",
    ] {
        assert!(s.contains(want), "no {want} in {s}");
    }
    assert_eq!(info.title, "Title");
}

#[test]
fn sanitizer() {
    let input = "<p onclick=\"x()\">Hi<script>alert(1)</script><style>@import url(http://evil.test)</style>\n\
        <a href=\"javascript:alert(1)\">a</a><a href=\"https://ok.test/\">b</a><a href=\"data:text/html,x\">c</a>\n\
        <img src=\"http://evil.test/x.png\"><iframe src=\"http://evil.test\"></iframe><svg onload=\"x()\"><script>y</script></svg>\n\
        <object data=\"x\"></object><form action=\"http://evil.test\"><input name=\"p\"></form><video src=\"x\"></video>\n\
        <table><tr><td colspan=\"2\" onmouseover=\"x\">cell</td></tr></table><unknown>kept</unknown></p>";
    let out = sanitize(input, &mut Plain, usize::MAX);
    for bad in [
        "script",
        "onclick",
        "onmouseover",
        "javascript",
        "evil.test",
        "iframe",
        "<svg",
        "object",
        "<form",
        "input",
        "video",
        "data:",
        "<style",
        "<img",
    ] {
        assert!(!out.contains(bad), "{bad} in {out}");
    }
    for want in ["<a href=\"https://ok.test/\">b</a>", "colspan=\"2\"", "kept", "Hi"] {
        assert!(out.contains(want), "no {want} in {out}");
    }
    let deep = "<div>".repeat(200_000) + "x";
    assert!(sanitize(&deep, &mut Plain, usize::MAX).len() <= 1 << 20, "deep nesting should be cut off");
}

#[test]
fn html_book() {
    let page = format!(
        "<!doctype html><html><head><title>A Page</title><meta name=\"author\" content=\"Someone\"><script>x</script></head><body><h1>Head</h1><p>Words</p><img src=\"data:image/png;base64,{PNG_B64}\"><img src=\"data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=\"></body></html>"
    );
    let b = conv(page.as_bytes(), Format::Html);
    assert_eq!((b.title.as_str(), b.author.as_str()), ("A Page", "Someone"));
    assert_eq!(b.images.len(), 1);
    assert_eq!(b.images[0].mime, "image/png");
    assert!(all_text(&b).contains("src=\"images/00001.png\""), "{}", all_text(&b));
    // Asked for, the picture is named by its path, and answered by it.
    let book = Book::open_bytes(page.into_bytes(), Format::Html).unwrap();
    let html = book.chapter("c0001.xhtml").unwrap();
    assert!(html.contains("src=\"wkres:images/00001.png\""), "{html}");
    assert_eq!(book.resource("images/00001.png").unwrap().0, "image/png");
    assert!(book.resource("images/none.png").is_err());
}

#[test]
fn rtf() {
    let src = r#"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Arial;}}{\colortbl;\red0\green0\blue0;}{\info{\title My Title}{\author Me}}\f0 Plain \b bold\b0  and \i it\i0 .\par Caf\'e9 \u233? done\par{\pict\pngblip 89504e47}{\*\fldinst HYPERLINK "http://evil.test"}end}"#;
    let b = conv(src.as_bytes(), Format::Rtf);
    assert_eq!((b.title.as_str(), b.author.as_str()), ("My Title", "Me"));
    let s = all_text(&b);
    for want in ["Plain <b>bold</b>", "<i>it</i>", "Café é done"] {
        assert!(s.contains(want), "no {want} in {s}");
    }
    for bad in ["Arial", "evil.test", "89504e47"] {
        assert!(!s.contains(bad), "{bad} in {s}");
    }
    // Unbalanced and nested for ever: still ends.
    let deep = "{".repeat(1 << 20) + "x";
    let _ = convert(deep.as_bytes(), Format::Rtf);
}

#[test]
fn fb2() {
    let src = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
    <description><title-info><author><first-name>A.</first-name><last-name>Writer</last-name></author><book-title>Tale</book-title><annotation><p>About it</p></annotation><lang>en</lang><coverpage><image l:href="#c.png"/></coverpage></title-info></description>
    <body><section><title><p>One</p></title><p>First <emphasis>word</emphasis>.</p><image l:href="#c.png"/></section><section><title><p>Two</p></title><p>Second.</p></section></body>
    <binary id="c.png" content-type="image/png">{PNG_B64}</binary></FictionBook>"##
    );
    let b = conv(src.as_bytes(), Format::Fb2);
    assert_eq!((b.title.as_str(), b.author.as_str(), b.language.as_str()), ("Tale", "A. Writer", "en"));
    assert!(b.description.contains("About it"));
    assert_eq!(b.chapters.len(), 2);
    assert_eq!(b.chapters[1].title, "Two");
    assert!(!b.cover.is_empty());
    assert_eq!(b.images.len(), 1);
    assert!(b.chapters[0].body.contains("<em>word</em>") && b.chapters[0].body.contains("<img"), "{}", b.chapters[0].body);
}

#[test]
fn docx() {
    let d = zip_map(&[
        (
            "docProps/core.xml",
            r#"<cp:coreProperties xmlns:cp="x" xmlns:dc="y"><dc:title>Doc Title</dc:title><dc:creator>Me</dc:creator></cp:coreProperties>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="w"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Head</w:t></w:r></w:p><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r><w:r><w:t xml:space="preserve"> plain &lt;x&gt;</w:t></w:r></w:p></w:body></w:document>"#,
        ),
    ]);
    let b = conv(&d, Format::Docx);
    assert_eq!((b.title.as_str(), b.author.as_str()), ("Doc Title", "Me"));
    let s = all_text(&b);
    for want in ["<h1>Head</h1>", "<b>Bold</b> plain &lt;x&gt;"] {
        assert!(s.contains(want), "no {want} in {s}");
    }
}

#[test]
fn odt() {
    let d = zip_map(&[
        (
            "meta.xml",
            r#"<office:document-meta xmlns:office="o" xmlns:dc="d"><office:meta><dc:title>Odt Title</dc:title></office:meta></office:document-meta>"#,
        ),
        (
            "content.xml",
            r#"<office:document-content xmlns:office="o" xmlns:text="t"><office:body><office:text><text:h text:outline-level="1">Head</text:h><text:p>Words <text:span>here</text:span></text:p></office:text></office:body></office:document-content>"#,
        ),
    ]);
    let b = conv(&d, Format::Odt);
    let s = all_text(&b);
    assert!(b.title == "Odt Title" && s.contains("<h1>Head</h1>") && s.contains("Words here"), "{} {s}", b.title);
}

#[test]
fn mobi() {
    let text = b"<html><body><h1>One</h1><p>First.</p><mbp:pagebreak/><h1>Two</h1><p>Second.</p><script>x</script></body></html>";
    let b = conv(&palm("BOOKMOBI", &mobi_header(1, 0, 1, "A Title"), &[text]), Format::Mobi);
    assert_eq!(b.title, "A Title");
    assert_eq!(b.chapters.len(), 2, "{:?}", b.chapters);
    let s = all_text(&b);
    assert!(s.contains("<h1>Two</h1>") && !s.contains("script"), "{s}");
}

#[test]
fn protected_books_are_refused() {
    for enc in [1u16, 2] {
        let d = palm("BOOKMOBI", &mobi_header(2, enc, 1, "x"), &[b"garbled"]);
        assert_eq!(convert(&d, Format::Mobi).unwrap_err(), Error::Protected, "encryption {enc}");
    }
    assert_eq!(convert(b"\xEADRMION\xEE...", Format::Mobi).unwrap_err(), Error::Protected);
}

#[test]
fn palm_decompress_cases() {
    // Literals, a copied run, a space-plus-letter pair, and a back reference.
    let input = [b'a', b'b', 0x02, 0xF0, 0xF1, 0xC1, b'x', 0x80, 0x19];
    let got = palm_decompress(&input).unwrap();
    assert!(got.starts_with(&[b'a', b'b', 0xF0, 0xF1, b' ', b'A']), "{got:?}");
    // A reference to before the start is damage, not a crash.
    assert!(palm_decompress(&[0x80, 0xFF]).is_err());
}

#[test]
fn epub_output_reads() {
    // Odd text can't break what is served: a chapter's markup is escaped.
    let book = Book::open_bytes(b"Chapter 1\n\nWords <&> here.".to_vec(), Format::Txt).unwrap();
    let html = book.chapter("c0001.xhtml").unwrap();
    assert!(html.contains("Words &lt;&amp;&gt; here."), "{html}");
    let info = book.info();
    assert_eq!(info.spine, vec!["c0001.xhtml".to_string()]);
    assert_eq!(info.words, vec![5]);
}

#[test]
fn limits() {
    assert_eq!(convert(b"", Format::Txt).unwrap_err(), Error::NoText, "nothing to read should say so");
    assert_eq!(Format::from_id("nonsense"), None, "an unknown format should say so");
    // A record table that points past the end, or backwards.
    let mut bad = vec![0u8; 100];
    bad[60..68].copy_from_slice(b"BOOKMOBI");
    bad[76..78].copy_from_slice(&2u16.to_be_bytes());
    bad[78..82].copy_from_slice(&0xFFFF_FFFFu32.to_be_bytes());
    assert!(convert(&bad, Format::Mobi).is_err(), "a bad record table should say so");
}

#[test]
fn doc_with_a_bad_container_is_damage() {
    let mut d = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
    d.resize(600, 0);
    assert!(convert(&d, Format::Doc).is_err());
    assert_eq!(convert(b"PK\x03\x04", Format::Docx).unwrap_err(), Error::NotABook);
}

#[test]
fn converted_books_give_their_cover_and_details() {
    let src = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink"><description><title-info><author><first-name>A.</first-name><last-name>Writer</last-name></author><book-title>Tale</book-title><annotation><p>About it</p></annotation><lang>en</lang><coverpage><image l:href="#c.png"/></coverpage></title-info></description><body><section><title><p>One</p></title><p>First.</p></section></body><binary id="c.png" content-type="image/png">{PNG_B64}</binary></FictionBook>"##
    );
    let book = Book::open_bytes(src.into_bytes(), Format::Fb2).unwrap();
    let info = book.info();
    assert_eq!((info.title.as_str(), info.author.as_str(), info.language.as_str()), ("Tale", "A. Writer", "en"));
    assert!(info.description.contains("About it"));
    let cover = book.cover(1 << 20).expect("the cover page");
    assert_eq!((cover.mime, cover.data), ("image/png", png()));
    assert!(book.cover(5).is_none(), "over the limit it is left out");
    // A Word file's thumbnail is its cover; a plain text book has none.
    let thumb: Vec<u8> = [&b"\xFF\xD8\xFF\xE0"[..], &[1u8; 40][..]].concat();
    let docx = zip_of(
        &[
            ("word/document.xml", br#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>Hi there</w:t></w:r></w:p></w:body></w:document>"#),
            ("docProps/thumbnail.jpeg", &thumb),
        ],
        false,
    );
    let book = Book::open_bytes(docx, Format::Docx).unwrap();
    assert_eq!(book.cover(1 << 20).map(|c| (c.mime, c.data)), Some(("image/jpeg", thumb)));
    assert!(Book::open_bytes(b"Plain words.".to_vec(), Format::Txt).unwrap().cover(1 << 20).is_none());
}

#[test]
fn details_are_read_from_the_start_and_not_from_the_whole_book() {
    use std::sync::atomic::Ordering::Relaxed;
    // A Kindle book of 3 MiB of text: its title is in the first record, and nothing else is read.
    let big = vec![b'x'; 3 << 20];
    let src = Counting::new(palm("BOOKMOBI", &mobi_header(1, 0, 1, "A Title"), &[&big]));
    let d = crate::details(&src, Format::Mobi).unwrap();
    assert_eq!(d.title, "A Title");
    assert!(src.bytes.load(Relaxed) <= 1 << 20, "read {} bytes", src.bytes.load(Relaxed));
    // A first record that isn't in the first megabyte is skipped, not read to the end.
    let long_header = [mobi_header(1, 0, 1, "A Title"), vec![0u8; 2 << 20]].concat();
    let src = Counting::new(palm("BOOKMOBI", &long_header, &[b"text"]));
    assert_eq!(crate::details(&src, Format::Mobi).unwrap_err(), Error::TooBig);
    assert!(src.bytes.load(Relaxed) <= 1 << 20);
    // Copy protection is said, and a book with no text records at all is no Kindle book.
    let protected = palm("BOOKMOBI", &mobi_header(2, 2, 1, "x"), &[b"garbled"]);
    assert_eq!(crate::details(&protected, Format::Mobi).unwrap_err(), Error::Protected);
    assert_eq!(crate::details(&b"too short".to_vec(), Format::Mobi).unwrap_err(), Error::NotABook);

    // Word and OpenDocument: the archive's directory and one small document, however long the text.
    let core =
        r#"<cp:coreProperties xmlns:cp="x" xmlns:dc="y"><dc:title>Doc Title</dc:title><dc:creator>Me</dc:creator></cp:coreProperties>"#;
    let long = "<w:document xmlns:w=\"w\"><w:body>".to_string()
        + &"<w:p><w:r><w:t>words</w:t></w:r></w:p>".repeat(100_000)
        + "</w:body></w:document>";
    let src = Counting::new(zip_map(&[("docProps/core.xml", core), ("word/document.xml", long.as_str())]));
    let d = crate::details(&src, Format::Docx).unwrap();
    assert_eq!((d.title.as_str(), d.author.as_str()), ("Doc Title", "Me"));
    assert!(src.bytes.load(Relaxed) < 20_000, "read {} bytes", src.bytes.load(Relaxed));
    let meta = r#"<office:document-meta xmlns:office="o" xmlns:dc="d" xmlns:meta="m"><office:meta><dc:title>Odt Title</dc:title><dc:creator>You</dc:creator></office:meta></office:document-meta>"#;
    let d = crate::details(&zip_map(&[("meta.xml", meta), ("content.xml", "<x/>")]), Format::Odt).unwrap();
    assert_eq!((d.title.as_str(), d.author.as_str()), ("Odt Title", "You"));

    // Markup and text books: the first megabyte is enough.
    let page =
        b"<html><head><title>A Page</title><meta name=\"author\" content=\"Someone\"></head><body><p>Words.</p></body></html>".to_vec();
    let d = crate::details(&page, Format::Html).unwrap();
    assert_eq!((d.title.as_str(), d.author.as_str()), ("A Page", "Someone"));
    let fb2 = br#"<?xml version="1.0"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0"><description><title-info><author><first-name>A.</first-name><last-name>Writer</last-name></author><book-title>Tale</book-title><lang>en</lang></title-info></description><body><section><p>Words.</p></section></body></FictionBook>"#.to_vec();
    let d = crate::details(&fb2, Format::Fb2).unwrap();
    assert_eq!((d.title.as_str(), d.author.as_str(), d.language.as_str()), ("Tale", "A. Writer", "en"));
    assert_eq!(crate::details(&b"Just words.".to_vec(), Format::Txt).unwrap(), crate::Details::default());
    // What keeps no details, or keeps them out of reach, is said so.
    assert_eq!(crate::details(&b"x".to_vec(), Format::Doc).unwrap_err(), Error::Unsupported);
    assert_eq!(crate::details(&zip_map(&[("a.fb2", "<x/>")]), Format::Fb2).unwrap_err(), Error::Unsupported);
    // An EPUB reads its package.
    let d = crate::details(&sample_epub(), Format::Epub).unwrap();
    assert_eq!((d.title.as_str(), d.author.as_str(), d.language.as_str()), ("Made Up", "Some One", "en"));
}
