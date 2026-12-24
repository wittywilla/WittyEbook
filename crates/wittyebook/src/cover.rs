// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A cover fitted to what the server takes as a poster: a PNG, JPEG or WebP of at most 2 MB goes as it is; any other
//! picture (GIF, BMP, SVG) and any larger one is drawn and written as a JPEG that fits, at most 1600 pixels on a side.

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageReader, Limits, RgbImage, RgbaImage};
use std::io::Cursor;

/// The largest poster the server takes, in bytes.
pub const MOST_COVER: usize = 2_000_000;

/// The longest side of a cover that is drawn again, in pixels.
const SIDE: u32 = 1600;

/// The most memory decoding a cover may take, in bytes.
const MOST_DECODE: u64 = 96 << 20;

/// The largest vector cover that is drawn, in bytes.
const MOST_SVG: usize = 512 << 10;
/// The most elements it may have.
const MOST_ELEMENTS: usize = 4000;

/// Whether a drawing is small enough to draw in a moment. What repeats other parts of itself can cost far more
/// than its size says, so it isn't drawn.
fn simple(data: &[u8]) -> bool {
    let text = String::from_utf8_lossy(data).to_ascii_lowercase();
    text.matches('<').count() <= MOST_ELEMENTS
        && !["use", "filter", "pattern", "mask", "marker", "!entity"]
            .iter()
            .any(|t| text.contains(&format!("<{t}")) || text.contains(&format!(":{t}")))
}

/// The cover as the poster to put: its type and bytes. Nothing when it can't be read or drawn: a damaged picture
/// would show as a broken one.
pub fn fit(mime: &str, data: Vec<u8>) -> Option<(&'static str, Vec<u8>)> {
    let kept = match mime {
        "image/png" => Some("image/png"),
        "image/jpeg" => Some("image/jpeg"),
        "image/webp" => Some("image/webp"),
        _ => None,
    };
    if let Some(m) = kept
        && data.len() <= MOST_COVER
    {
        decode(&data)?;
        return Some((m, data));
    }
    let img = if mime == "image/svg+xml" { draw_svg(&data)? } else { decode(&data)? };
    jpeg(img)
}

fn decode(data: &[u8]) -> Option<DynamicImage> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(MOST_DECODE);
    let mut r = ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
    r.limits(limits);
    r.decode().ok()
}

/// A vector picture drawn on white, at most [`SIDE`] pixels on a side. Nothing in it runs and nothing outside it is read.
fn draw_svg(data: &[u8]) -> Option<DynamicImage> {
    use resvg::{tiny_skia, usvg};
    if data.len() > MOST_SVG || !simple(data) {
        return None;
    }
    // Nothing a picture names is fetched: not a file, not one written into it.
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _, _| None), resolve_string: Box::new(|_, _, _| None) },
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let scale = (SIDE as f32 / w.max(h)).min(8.0);
    let (tw, th) = (((w * scale).ceil() as u32).clamp(1, SIDE), ((h * scale).ceil() as u32).clamp(1, SIDE));
    let mut pixmap = tiny_skia::Pixmap::new(tw, th)?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(tw as f32 / w, th as f32 / h), &mut pixmap.as_mut());
    RgbaImage::from_raw(tw, th, pixmap.take()).map(DynamicImage::ImageRgba8)
}

/// The picture on white (where it is clear), with no alpha.
fn flatten(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = u32::from(p[3]);
        let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        out.put_pixel(x, y, image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])]));
    }
    out
}

/// A JPEG of at most [`MOST_COVER`] bytes: smaller by a quarter of the side until it fits.
fn jpeg(mut img: DynamicImage) -> Option<(&'static str, Vec<u8>)> {
    if img.width().max(img.height()) > SIDE {
        img = img.thumbnail(SIDE, SIDE);
    }
    for _ in 0..8 {
        let rgb = flatten(&img);
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 85).encode_image(&rgb).ok()?;
        if out.len() <= MOST_COVER {
            return Some(("image/jpeg", out));
        }
        let (w, h) = (img.width() * 3 / 4, img.height() * 3 / 4);
        if w < 16 || h < 16 {
            return None;
        }
        img = img.thumbnail(w, h);
    }
    None
}

#[cfg(test)]
mod svg_tests {
    use super::*;

    #[test]
    fn a_damaged_picture_is_no_cover() {
        assert!(fit("image/png", b"\x89PNG\r\n\x1a\nnot a picture".to_vec()).is_none());
        let mut good = Vec::new();
        image::RgbImage::new(4, 6).write_to(&mut Cursor::new(&mut good), image::ImageFormat::Png).unwrap();
        assert_eq!(fit("image/png", good.clone()), Some(("image/png", good)));
    }

    #[test]
    fn a_drawing_reads_no_file_and_repeats_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("red.png");
        image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0])).save(&file).unwrap();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image href="{}" width="8" height="8"/></svg>"#,
            file.display()
        );
        let drawn = draw_svg(svg.as_bytes()).unwrap().to_rgb8();
        assert!(drawn.pixels().all(|p| p.0 == [255, 255, 255]), "the file was read");
        assert!(draw_svg(br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><use href="#a"/></svg>"##).is_none());
    }
}
