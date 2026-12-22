//! Word (DOCX) and OpenDocument (ODT).

use std::collections::HashMap;

use super::{Conv, attr_or_empty, strip_angle, xml_events};
use crate::error::{Error, Result};
use crate::limits::*;
use crate::markup::{Tok, decode_text, local, push_xml_text, unescape, xml_text};
use crate::sanitize::{Pass, sanitize};
use crate::source::Source;
use crate::util::{clean_path, join_path};
use crate::zip::Zip;

/// The text of a paragraph that is being built is held to this many bytes.
const MAX_PARA: usize = 1 << 24;

/// A ZIP-based format's archive, with the limits of a converted book.
pub(super) fn open_zip(data: &[u8]) -> Result<Zip> {
    let src: &dyn Source = &data;
    Zip::open(src, MAX_CONVERT_ZIP_ENTRIES)
}

/// An entry by name in any case, with the limit of an entry.
pub(super) fn zip_bytes(zip: &Zip, data: &[u8], name: &str) -> Result<Vec<u8>> {
    let i = zip.find_ci(name).ok_or(Error::NotABook)?;
    let src: &dyn Source = &data;
    zip.read(src, i, MAX_ENTRY)
}

/// Runs a chapter's text through the sanitiser, where its pictures already are stored.
fn finish(b: &mut Conv) {
    for c in &mut b.chapters {
        c.body = sanitize(&c.body, &mut Pass, MAX_BOOK_TEXT);
    }
}

fn img_tag(name: &str) -> String {
    format!("<img src=\"images/{}\" alt=\"\"/>", xml_text(name))
}

// ---------------------------------------------------------------- Word (DOCX)

fn read_rels(zip: &Zip, data: &[u8], name: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(raw) = zip_bytes(zip, data, name) else { return out };
    let text = decode_text(&raw);
    for t in xml_events(&text) {
        if let Tok::Start { name, attrs, .. } = t
            && local(name) == "Relationship"
        {
            let id = attr_or_empty(&attrs, "Id");
            let target = attr_or_empty(&attrs, "Target");
            let ext = attr_or_empty(&attrs, "TargetMode") == "External";
            if out.len() < MAX_ZIP_ENTRIES {
                out.insert(id, if ext { format!("ext:{target}") } else { target });
            }
        }
    }
    out
}

fn heading_level(style: &str) -> usize {
    let low = style.to_lowercase();
    if !low.starts_with("heading") && !low.starts_with("titel") && low != "title" {
        return 0;
    }
    if low == "title" || low == "titel" {
        return 1;
    }
    let mut n = 0usize;
    for c in low.chars() {
        if let Some(d) = c.to_digit(10) {
            n = (n * 10 + d as usize).min(1000);
        }
    }
    if n == 0 || n > 9 { 0 } else { n }
}

/// The title, author and description in a Word file's `docProps/core.xml`.
fn docx_core(raw: &[u8], b: &mut Conv) {
    let text = decode_text(raw);
    let (mut title, mut creator, mut desc) = (String::new(), String::new(), String::new());
    let mut depth = 0usize;
    let mut cur = "";
    for t in xml_events(&text) {
        match t {
            Tok::Start { name, .. } => {
                depth += 1;
                if depth == 2 {
                    cur = match local(name) {
                        "title" => "title",
                        "creator" => "creator",
                        "description" => "description",
                        _ => "",
                    };
                }
            }
            Tok::End { .. } => {
                if depth == 2 {
                    cur = "";
                }
                depth = depth.saturating_sub(1);
            }
            Tok::Text(r) => match cur {
                "title" if title.len() < 4096 => title.push_str(&unescape(r)),
                "creator" if creator.len() < 4096 => creator.push_str(&unescape(r)),
                "description" if desc.len() < 65536 => desc.push_str(&unescape(r)),
                _ => {}
            },
            Tok::CData(_) => {}
        }
    }
    b.title = title.trim().to_string();
    b.author = creator.trim().to_string();
    b.description = desc.trim().to_string();
}

/// The title and author in an OpenDocument file's `meta.xml`.
fn odt_meta(raw: &[u8], b: &mut Conv) {
    let text = decode_text(raw);
    let (mut title, mut creator) = (String::new(), String::new());
    let mut stack: Vec<String> = Vec::new();
    for t in xml_events(&text) {
        match t {
            Tok::Start { name, .. } => {
                if stack.len() < MAX_XML_DEPTH {
                    stack.push(local(name).to_string());
                }
            }
            Tok::End { .. } => {
                stack.pop();
            }
            Tok::Text(r) => {
                // meta > title and meta > creator, under the document's root.
                if stack.len() == 3 && stack[1] == "meta" {
                    match stack[2].as_str() {
                        "title" if title.len() < 4096 => title.push_str(&unescape(r)),
                        "creator" if creator.len() < 4096 => creator.push_str(&unescape(r)),
                        _ => {}
                    }
                }
            }
            Tok::CData(_) => {}
        }
    }
    b.title = title.trim().to_string();
    b.author = creator.trim().to_string();
}

pub(super) fn from_docx(data: &[u8]) -> Result<Conv> {
    let zip = match open_zip(data) {
        Ok(z) => z,
        Err(e) => {
            if data.starts_with(b"\xD0\xCF\x11\xE0") {
                return Err(Error::Encrypted); // a password-protected DOCX is an encrypted Office container
            }
            return Err(e);
        }
    };
    let doc = zip_bytes(&zip, data, "word/document.xml")?;
    let mut b = Conv::default();
    if let Ok(raw) = zip_bytes(&zip, data, "docProps/core.xml") {
        docx_core(&raw, &mut b);
    }
    let rels = read_rels(&zip, data, "word/_rels/document.xml.rels");
    if let Ok(raw) = zip_bytes(&zip, data, "docProps/thumbnail.jpeg") {
        b.cover = b.add_image(raw);
    }
    let mut images: HashMap<String, String> = HashMap::new();
    let doc_text = decode_text(&doc);
    drop(doc);
    let mut body = String::new();
    let mut para = String::new();
    let mut style = String::new();
    let (mut bold, mut italic, mut in_rpr) = (false, false, false);
    let mut depth = 0usize;
    let mut chapter_title = String::new();

    for t in xml_events(&doc_text) {
        match t {
            Tok::Start { name, attrs, .. } => {
                depth += 1;
                if depth > MAX_XML_DEPTH {
                    return Err(Error::TooBig);
                }
                match local(name) {
                    "pStyle" => style = attr_or_empty(&attrs, "val"),
                    "rPr" => {
                        in_rpr = true;
                        bold = false;
                        italic = false;
                    }
                    "b" => {
                        let v = attr_or_empty(&attrs, "val");
                        if in_rpr && v != "0" && v != "false" {
                            bold = true;
                        }
                    }
                    "i" => {
                        let v = attr_or_empty(&attrs, "val");
                        if in_rpr && v != "0" && v != "false" {
                            italic = true;
                        }
                    }
                    "br" | "cr" => para.push_str("<br/>"),
                    "tab" => {
                        if !in_rpr {
                            para.push(' ');
                        }
                    }
                    "blip" => {
                        let rid = attr_or_empty(&attrs, "embed");
                        let n = match images.get(&rid) {
                            Some(n) => n.clone(),
                            None => {
                                let mut n = String::new();
                                if let Some(target) = rels.get(&rid)
                                    && !target.is_empty()
                                    && !target.starts_with("ext:")
                                {
                                    let p = clean_path(&join_path("word", target));
                                    if let Ok(raw) = zip_bytes(&zip, data, &p) {
                                        n = b.add_image(raw);
                                    }
                                }
                                images.insert(rid, n.clone());
                                n
                            }
                        };
                        if !n.is_empty() {
                            para.push_str(&img_tag(&n));
                        }
                    }
                    "r" => {
                        bold = false;
                        italic = false;
                    }
                    _ => {}
                }
            }
            Tok::End { name } => {
                depth = depth.saturating_sub(1);
                match local(name) {
                    "rPr" => in_rpr = false,
                    "p" => {
                        let text = para.trim().to_string();
                        para.clear();
                        let lvl = heading_level(&style);
                        style.clear();
                        if !text.is_empty() {
                            match lvl {
                                1 => {
                                    b.add_chapter(&chapter_title, &body);
                                    body.clear();
                                    chapter_title = strip_angle(&text).trim().to_string();
                                    body.push_str(&format!("<h1>{text}</h1>"));
                                }
                                l if l > 1 => {
                                    let tag = format!("h{}", l.min(6));
                                    body.push_str(&format!("<{tag}>{text}</{tag}>"));
                                }
                                _ => body.push_str(&format!("<p>{text}</p>")),
                            }
                        }
                    }
                    "r" => {
                        bold = false;
                        italic = false;
                    }
                    _ => {}
                }
            }
            Tok::Text(raw) => {
                if in_rpr || raw.is_empty() {
                    continue;
                }
                let un = unescape(raw);
                let mut text = xml_text(&un);
                if text.trim().is_empty() && !un.contains(' ') {
                    continue;
                }
                if bold {
                    text = format!("<b>{text}</b>");
                }
                if italic {
                    text = format!("<i>{text}</i>");
                }
                if para.len() < MAX_PARA {
                    para.push_str(&text);
                }
            }
            Tok::CData(c) => {
                if !in_rpr && para.len() < MAX_PARA {
                    push_xml_text(&mut para, c);
                }
            }
        }
    }
    b.add_chapter(&chapter_title, &body);
    finish(&mut b);
    Ok(b)
}

// ---------------------------------------------------------------- OpenDocument

pub(super) fn from_odt(data: &[u8]) -> Result<Conv> {
    let zip = open_zip(data)?;
    let content = zip_bytes(&zip, data, "content.xml")?;
    let mut b = Conv::default();
    if let Ok(raw) = zip_bytes(&zip, data, "meta.xml") {
        odt_meta(&raw, &mut b);
    }
    let text = decode_text(&content);
    drop(content);
    let mut body = String::new();
    let mut para = String::new();
    let mut chapter_title = String::new();
    let mut in_text = false;
    let mut depth = 0usize;
    let mut head_level = 0usize;
    for t in xml_events(&text) {
        match t {
            Tok::Start { name, attrs, .. } => {
                depth += 1;
                if depth > MAX_XML_DEPTH {
                    return Err(Error::TooBig);
                }
                match local(name) {
                    "text" => in_text = true,
                    "h" => {
                        head_level = 1;
                        let v = attr_or_empty(&attrs, "outline-level");
                        if let Some(c) = v.bytes().next()
                            && (b'1'..=b'6').contains(&c)
                        {
                            head_level = usize::from(c - b'0');
                        }
                        para.clear();
                    }
                    "p" => para.clear(),
                    "line-break" => para.push_str("<br/>"),
                    "s" | "tab" => para.push(' '),
                    "image" => {
                        let href = attr_or_empty(&attrs, "href");
                        if let Ok(raw) = zip_bytes(&zip, data, &clean_path(&href)) {
                            let n = b.add_image(raw);
                            if !n.is_empty() {
                                para.push_str(&img_tag(&n));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Tok::End { name } => {
                depth = depth.saturating_sub(1);
                match local(name) {
                    "h" => {
                        let t = para.trim().to_string();
                        if !t.is_empty() {
                            if head_level == 1 {
                                b.add_chapter(&chapter_title, &body);
                                body.clear();
                                chapter_title = strip_angle(&t).trim().to_string();
                            }
                            let tag = format!("h{head_level}");
                            body.push_str(&format!("<{tag}>{t}</{tag}>"));
                        }
                        head_level = 0;
                        para.clear();
                    }
                    "p" => {
                        let t = para.trim();
                        if !t.is_empty() {
                            body.push_str(&format!("<p>{t}</p>"));
                        }
                        para.clear();
                    }
                    _ => {}
                }
            }
            Tok::Text(raw) => {
                if in_text && para.len() < MAX_PARA {
                    push_xml_text(&mut para, &unescape(raw));
                }
            }
            Tok::CData(c) => {
                if in_text && para.len() < MAX_PARA {
                    push_xml_text(&mut para, c);
                }
            }
        }
    }
    b.add_chapter(&chapter_title, &body);
    finish(&mut b);
    Ok(b)
}

/// A Word or OpenDocument file's details, read from its archive directory and one small document
/// (not the text): for the scan, which reads books a part at a time.
pub(super) fn details(src: &dyn Source, odt: bool) -> Result<Conv> {
    let zip = Zip::open(src, MAX_CONVERT_ZIP_ENTRIES)?;
    let mut b = Conv::default();
    let name = if odt { "meta.xml" } else { "docProps/core.xml" };
    let i = zip.find_ci(name).ok_or(Error::NotFound)?;
    let raw = zip.read(src, i, MAX_META)?;
    if odt {
        odt_meta(&raw, &mut b);
    } else {
        docx_core(&raw, &mut b);
    }
    Ok(b)
}
