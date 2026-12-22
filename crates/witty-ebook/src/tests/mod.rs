//! Tests. Every book in them is made here from bytes, with made-up text.

use std::io::Write;

mod convert_tests;
mod epub_tests;
mod format_tests;
mod fuzz;
mod reading_tests;

/// CRC-32 of the ZIP format.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A ZIP file of entries, stored or deflated.
pub(crate) fn zip_of(entries: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let (method, body): (u16, Vec<u8>) = if deflate { (8, miniz_oxide::deflate::compress_to_vec(data, 6)) } else { (0, data.to_vec()) };
        let offset = out.len() as u32;
        let crc = crc32(data);
        out.write_all(&0x0403_4b50u32.to_le_bytes()).unwrap();
        out.write_all(&[20, 0, 0, 0]).unwrap();
        out.write_all(&method.to_le_bytes()).unwrap();
        out.write_all(&[0, 0, 0x21, 0]).unwrap();
        out.write_all(&crc.to_le_bytes()).unwrap();
        out.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
        out.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        out.write_all(&(name.len() as u16).to_le_bytes()).unwrap();
        out.write_all(&[0, 0]).unwrap();
        out.write_all(name.as_bytes()).unwrap();
        out.write_all(&body).unwrap();
        central.write_all(&0x0201_4b50u32.to_le_bytes()).unwrap();
        central.write_all(&[20, 0, 20, 0, 0, 0]).unwrap();
        central.write_all(&method.to_le_bytes()).unwrap();
        central.write_all(&[0, 0, 0x21, 0]).unwrap();
        central.write_all(&crc.to_le_bytes()).unwrap();
        central.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
        central.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        central.write_all(&(name.len() as u16).to_le_bytes()).unwrap();
        central.write_all(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        central.write_all(&offset.to_le_bytes()).unwrap();
        central.write_all(name.as_bytes()).unwrap();
    }
    let cd_off = out.len() as u32;
    out.write_all(&central).unwrap();
    out.write_all(&0x0605_4b50u32.to_le_bytes()).unwrap();
    out.write_all(&[0, 0, 0, 0]).unwrap();
    out.write_all(&(entries.len() as u16).to_le_bytes()).unwrap();
    out.write_all(&(entries.len() as u16).to_le_bytes()).unwrap();
    out.write_all(&(central.len() as u32).to_le_bytes()).unwrap();
    out.write_all(&cd_off.to_le_bytes()).unwrap();
    out.write_all(&[0, 0]).unwrap();
    out
}

/// A stored ZIP file from text entries.
pub(crate) fn zip_map(entries: &[(&str, &str)]) -> Vec<u8> {
    let e: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
    zip_of(&e, false)
}

/// The text of every chapter of a converted book, joined.
pub(crate) fn all_text(c: &crate::convert::Conv) -> String {
    c.chapters.iter().map(|ch| ch.body.as_str()).collect()
}

/// A tiny valid PNG, as base64.
pub(crate) const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

pub(crate) fn png() -> Vec<u8> {
    crate::util::b64_decode(PNG_B64).unwrap()
}

/// A Palm database: a header record and records.
pub(crate) fn palm(kind: &str, header: &[u8], records: &[&[u8]]) -> Vec<u8> {
    let mut all: Vec<&[u8]> = vec![header];
    all.extend_from_slice(records);
    let mut head = vec![0u8; 78];
    head[60..60 + kind.len()].copy_from_slice(kind.as_bytes());
    head[76..78].copy_from_slice(&(all.len() as u16).to_be_bytes());
    let mut at = 78 + all.len() * 8 + 2;
    let mut dir = Vec::new();
    for r in &all {
        let mut d = vec![0u8; 8];
        d[..4].copy_from_slice(&(at as u32).to_be_bytes());
        dir.extend_from_slice(&d);
        at += r.len();
    }
    let mut out = head;
    out.extend_from_slice(&dir);
    out.extend_from_slice(&[0, 0]);
    for r in &all {
        out.extend_from_slice(r);
    }
    out
}

pub(crate) fn mobi_header(compression: u16, encryption: u16, text_records: u16, title: &str) -> Vec<u8> {
    let mut h = vec![0u8; 16 + 232];
    h[0..2].copy_from_slice(&compression.to_be_bytes());
    h[8..10].copy_from_slice(&text_records.to_be_bytes());
    h[10..12].copy_from_slice(&4096u16.to_be_bytes());
    h[12..14].copy_from_slice(&encryption.to_be_bytes());
    h[16..20].copy_from_slice(b"MOBI");
    h[20..24].copy_from_slice(&232u32.to_be_bytes());
    h[28..32].copy_from_slice(&65001u32.to_be_bytes());
    h[36..40].copy_from_slice(&6u32.to_be_bytes());
    let len = h.len() as u32;
    h[84..88].copy_from_slice(&len.to_be_bytes());
    h[88..92].copy_from_slice(&(title.len() as u32).to_be_bytes());
    h.extend_from_slice(title.as_bytes());
    h
}

/// A counting source, to see how little is read. It answers short, as a host may.
pub(crate) struct Counting {
    pub data: Vec<u8>,
    pub reads: std::sync::atomic::AtomicUsize,
    pub bytes: std::sync::atomic::AtomicUsize,
}

impl Counting {
    pub fn new(data: Vec<u8>) -> Self {
        Counting { data, reads: 0.into(), bytes: 0.into() }
    }
}

impl crate::Source for Counting {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::sync::atomic::Ordering::Relaxed;
        let want = buf.len().min(1 << 20);
        let n = self.data.as_slice().read_at(offset, &mut buf[..want])?;
        self.reads.fetch_add(1, Relaxed);
        self.bytes.fetch_add(n, Relaxed);
        Ok(n)
    }
}

/// A made-up EPUB of two chapters, a style sheet, a picture and a font, with a contents list.
pub(crate) fn sample_epub() -> Vec<u8> {
    let png = png();
    let container = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let opf = r#"<?xml version="1.0"?><package version="2.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title> Made Up </dc:title><dc:creator>Some One</dc:creator><dc:language>en</dc:language></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="c1" href="text/one.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="text/two%20b.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#;
    let ncx = r##"<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap><navPoint id="a"><navLabel><text>Chapter one</text></navLabel><content src="text/one.xhtml"/><navPoint id="a2"><navLabel><text>A section</text></navLabel><content src="text/one.xhtml#sec"/></navPoint></navPoint><navPoint id="b"><navLabel><text>Chapter two</text></navLabel><content src="text/two%20b.xhtml"/></navPoint></navMap></ncx>"##;
    let one = r##"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>One</title><link rel="stylesheet" type="text/css" href="../style.css"/><style>.own{color:red}</style><script>alert(1)</script></head><body onload="x()"><h1 id="sec" class="head">Chapter one</h1><p class="lead">Some made-up words<a epub:type="noteref" href="two%20b.xhtml#n1" class="note" onclick="x()">1</a>.</p><p style="color:blue; background:url(http://evil.test/x.png)">Blue</p><p><img src="../pic.png" alt="a pic"/></p></body></html>"##;
    let two = r##"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Second chapter words.</p><aside epub:type="footnote" id="n1"><p>A made-up note.</p></aside></body></html>"##;
    let css = "@import url(http://evil.test/a.css);\nbody{margin:0}\n.lead{background:url(\"pic.png\"); font-family:Made}\n.bad{background:url(http://evil.test/y.png)}\n@font-face{font-family:Made;src:url(font.ttf)}\n@font-face{font-family:Evil;src:url(http://evil.test/f.woff)}";
    let font: Vec<u8> = [&[0u8, 1, 0, 0][..], &[7u8; 60][..]].concat();
    zip_of(
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container.as_bytes()),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/toc.ncx", ncx.as_bytes()),
            ("OEBPS/text/one.xhtml", one.as_bytes()),
            ("OEBPS/text/two b.xhtml", two.as_bytes()),
            ("OEBPS/style.css", css.as_bytes()),
            ("OEBPS/pic.png", &png),
            ("OEBPS/font.ttf", &font),
        ],
        true,
    )
}

/// A made-up EPUB with one chapter, `c.xhtml`, at the top of the archive.
pub(crate) fn minimal_epub(chapter: &[u8], deflate: bool) -> Vec<u8> {
    let container = br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
    let opf = br#"<package><manifest><item id="c" href="c.xhtml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
    zip_of(&[("META-INF/container.xml", container), ("content.opf", opf), ("c.xhtml", chapter)], deflate)
}
