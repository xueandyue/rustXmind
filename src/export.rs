use crate::{
    document::{atomic_write, title, topics, Document},
    layout::{self, Box2, ImagePreview, Typography, COLORS},
    xml::{escape, Element},
};
use ab_glyph::{point, Font, PxScale, ScaleFont};
use anyhow::{bail, Result};
use image::{Rgba, RgbaImage};
use std::{collections::HashSet, io::Cursor, path::Path};
fn escape_outline_continuation(line: &str) -> String {
    let indent = line.len() - line.trim_start().len();
    let text = &line[indent..];
    let bytes = text.as_bytes();
    let hashes = bytes.iter().take_while(|byte| **byte == b'#').count();
    let heading = (1..=6).contains(&hashes)
        && (hashes == bytes.len() || text[hashes..].starts_with(char::is_whitespace));
    let bullet = bytes.len() >= 2
        && matches!(bytes[0], b'-' | b'*' | b'+')
        && bytes[1].is_ascii_whitespace();
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let ordered = digits > 0
        && bytes
            .get(digits)
            .is_some_and(|byte| matches!(byte, b'.' | b')'))
        && bytes.get(digits + 1).is_some_and(u8::is_ascii_whitespace);
    let marker = text.trim().as_bytes();
    let setext = !marker.is_empty() && marker.iter().all(|byte| matches!(byte, b'=' | b'-'));

    let escape_at = if heading || bullet || setext {
        Some(indent)
    } else if ordered {
        Some(indent + digits)
    } else {
        None
    };
    let mut escaped = line.to_owned();
    if let Some(index) = escape_at {
        escaped.insert(index, '\\');
    }
    escaped
}

/// Markdown has no way to escape whitespace at the edge of a list item, and the importer
/// trims every line, so encode the runs we would otherwise lose as numeric references
/// (`&#32;` / `&#9;`). The importer decodes them back before storing the title.
fn encode_edge_whitespace(line: &str) -> String {
    fn encode(segment: &str, out: &mut String) {
        for ch in segment.chars() {
            match ch {
                ' ' => out.push_str("&#32;"),
                '\t' => out.push_str("&#9;"),
                _ => out.push_str(&format!("&#{};", ch as u32)),
            }
        }
    }
    // A whitespace-only line would read back as a blank line and split the title, so
    // encode all of it; otherwise the risk is limited to the two edge runs.
    if line.trim().is_empty() {
        let mut out = String::new();
        encode(line, &mut out);
        return out;
    }
    let leading = line.len() - line.trim_start().len();
    let trailing = line.len() - line.trim_end().len();
    if leading == 0 && trailing == 0 {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len() + 8);
    encode(&line[..leading], &mut out);
    out.push_str(&line[leading..line.len() - trailing]);
    encode(&line[line.len() - trailing..], &mut out);
    out
}

pub fn markdown(doc: &Document) -> String {
    fn walk(e: &Element, d: usize, s: &mut String) {
        let raw = title(e);
        let safe = raw
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('\\', "\\\\")
            .replace('*', "\\*")
            .replace('_', "\\_")
            .replace('[', "\\[")
            .replace(']', "\\]")
            .replace(char::from(96), "&#96;");
        // 空行会结束 Markdown 列表，用实体保留标题中的空行和边界换行。
        let safe = safe.replace('\r', "&#13;");
        let safe = if safe.starts_with('\n') || safe.ends_with('\n') || safe.contains("\n\n") {
            safe.replace('\n', "&#10;")
        } else {
            safe
        };
        let mut lines = safe.split('\n');
        s.push_str(&format!(
            "{}- {}\n",
            "  ".repeat(d),
            encode_edge_whitespace(lines.next().unwrap_or(""))
        ));
        for line in lines {
            let line = escape_outline_continuation(&encode_edge_whitespace(line));
            s.push_str(&format!("{}  {}\n", "  ".repeat(d), line));
        }
        for k in ["attached", "summary", "detached"] {
            for c in topics(e, k) {
                walk(c, d + 1, s)
            }
        }
    }
    let mut s = String::new();
    walk(doc.root(), 0, &mut s);
    s
}
pub fn freemind(doc: &Document) -> String {
    fn walk(e: &Element, s: &mut String) {
        s.push_str(&format!(
            "<node ID=\"{}\" TEXT=\"{}\">",
            escape(e.attr("id").unwrap_or("")),
            escape(&title(e))
                .replace('\n', "&#10;")
                .replace('\t', "&#9;")
        ));
        for k in ["attached", "summary", "detached"] {
            for c in topics(e, k) {
                walk(c, s)
            }
        }
        s.push_str("</node>")
    }
    let mut s = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><map version=\"1.0.1\">".into();
    walk(doc.root(), &mut s);
    s.push_str("</map>");
    s
}
fn blend(im: &mut RgbaImage, x: i32, y: i32, c: [u8; 3], a: f32) {
    if x < 0 || y < 0 || x >= im.width() as i32 || y >= im.height() as i32 {
        return;
    }
    let p = im.get_pixel_mut(x as u32, y as u32);
    let a = a.clamp(0., 1.);
    for i in 0..3 {
        p[i] = (p[i] as f32 * (1. - a) + c[i] as f32 * a) as u8;
    }
}
fn rounded(im: &mut RgbaImage, b: Box2, r: f32, c: [u8; 3]) {
    let cx = b.x + b.w / 2.;
    let cy = b.y + b.h / 2.;
    for y in b.y.floor() as i32 - 1..b.bottom().ceil() as i32 + 1 {
        for x in b.x.floor() as i32 - 1..b.right().ceil() as i32 + 1 {
            let dx = ((x as f32 + 0.5 - cx).abs() - (b.w / 2. - r)).max(0.);
            let dy = ((y as f32 + 0.5 - cy).abs() - (b.h / 2. - r)).max(0.);
            let a = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0., 1.);
            blend(im, x, y, c, a)
        }
    }
}
fn line(im: &mut RgbaImage, a: (f32, f32), b: (f32, f32), c: [u8; 3], width: f32) {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len = (dx * dx + dy * dy).sqrt();
    let steps = (len * 1.5).ceil().max(1.) as usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = a.0 + dx * t;
        let y = a.1 + dy * t;
        rounded(
            im,
            Box2 {
                x: x - width / 2.,
                y: y - width / 2.,
                w: width,
                h: width,
            },
            width / 2.,
            c,
        );
    }
}
fn text(im: &mut RgbaImage, font: &Typography, s: &str, x: f32, y: f32, size: f32, color: [u8; 3]) {
    let scale = font.scale(size);
    let f = font.font.as_scaled(PxScale::from(scale));
    let mut x = x;
    for c in s.chars() {
        if c == '\t' {
            x += f.h_advance(f.glyph_id(' ')) * 4.;
            continue;
        }
        let id = f.glyph_id(c);
        let g = id.with_scale_and_position(scale, point(x, y + f.ascent()));
        if let Some(g) = font.font.outline_glyph(g) {
            let b = g.px_bounds();
            g.draw(|gx, gy, a| {
                blend(
                    im,
                    b.min.x as i32 + gx as i32,
                    b.min.y as i32 + gy as i32,
                    color,
                    a,
                )
            });
        }
        x += f.h_advance(id);
    }
}
pub fn png(doc: &Document, font: &Typography, path: &Path) -> Result<(u32, u32)> {
    let l = layout::compute(doc, font, &HashSet::new());
    let s = 2.0f32
        .min((48_000_000. / (l.bounds.w * l.bounds.h)).sqrt())
        .min(30000. / l.bounds.w.max(l.bounds.h));
    if s < 0.5 {
        bail!("整图过大，无法在内存限制内导出 PNG，请拆分导图")
    };
    let w = (l.bounds.w * s).ceil() as u32;
    let h = (l.bounds.h * s).ceil() as u32;
    let mut im = RgbaImage::from_pixel(w, h, Rgba([248, 249, 252, 255]));
    let tr = |b: Box2| Box2 {
        x: (b.x - l.bounds.x) * s,
        y: (b.y - l.bounds.y) * s,
        w: b.w * s,
        h: b.h * s,
    };
    let pt = |p: (f32, f32)| ((p.0 - l.bounds.x) * s, (p.1 - l.bounds.y) * s);
    for d in &l.decorations {
        let b = tr(d.rect);
        let c = COLORS[d.branch];
        if d.summary {
            let x = b.right() + 20. * s;
            line(&mut im, (x - 9. * s, b.y), (x, b.y), c, 1.5 * s);
            line(&mut im, (x, b.y), (x, b.bottom()), c, 1.5 * s);
            line(
                &mut im,
                (x, b.bottom()),
                (x - 9. * s, b.bottom()),
                c,
                1.5 * s,
            );
        } else {
            rounded(&mut im, b, 12. * s, c);
            rounded(&mut im, b.expand(-1.2 * s), 11. * s, [238, 241, 251]);
            if !d.label.is_empty() {
                text(
                    &mut im,
                    font,
                    &d.label,
                    b.x + 8. * s,
                    b.y - 20. * s,
                    13. * s,
                    c,
                )
            }
        }
    }
    for e in &l.edges {
        let a = pt(e.from);
        let b = pt(e.to);
        let mid = (a.0 + b.0) / 2.;
        let mut prev = a;
        for i in 1..=36 {
            let t = i as f32 / 36.;
            let u = 1. - t;
            let p = (
                u * u * u * a.0 + 3. * u * u * t * mid + 3. * u * t * t * mid + t * t * t * b.0,
                u * u * u * a.1 + 3. * u * u * t * a.1 + 3. * u * t * t * b.1 + t * t * t * b.1,
            );
            line(&mut im, prev, p, COLORS[e.branch], 1.8 * s);
            prev = p
        }
    }
    for n in &l.nodes {
        let b = tr(n.rect);
        let c = COLORS[n.branch];
        rounded(
            &mut im,
            Box2 {
                x: b.x,
                y: b.y + 3. * s,
                ..b
            },
            12. * s,
            [229, 232, 240],
        );
        rounded(
            &mut im,
            b,
            12. * s,
            if n.depth == 0 {
                [49, 57, 90]
            } else {
                [217, 223, 235]
            },
        );
        if n.depth > 0 {
            rounded(
                &mut im,
                b.expand(-s),
                11. * s,
                if n.summary {
                    [241, 238, 250]
                } else {
                    [255, 255, 255]
                },
            );
            rounded(
                &mut im,
                Box2 {
                    x: b.x + 1. * s,
                    y: b.y + 12. * s,
                    w: 3. * s,
                    h: b.h - 24. * s,
                },
                1.5 * s,
                c,
            )
        }
        let color = if n.depth == 0 {
            [255, 255, 255]
        } else {
            [46, 54, 76]
        };
        for (i, line) in n.lines.iter().enumerate() {
            text(
                &mut im,
                font,
                line,
                b.x + 16. * s,
                b.y + 12. * s + i as f32 * n.font_size * 1.45 * s,
                n.font_size * s,
                color,
            )
        }
        for (path, rect, preview) in &n.images {
            let image_rect = tr(*rect);
            let decoded = if *preview == ImagePreview::Ready {
                doc.entries()
                    .get(path)
                    .and_then(|bytes| image::load_from_memory(bytes).ok())
            } else {
                None
            };
            if let Some(img) = decoded {
                let resized = img
                    .resize_exact(
                        image_rect.w.max(1.) as u32,
                        image_rect.h.max(1.) as u32,
                        image::imageops::FilterType::Lanczos3,
                    )
                    .to_rgba8();
                image::imageops::overlay(
                    &mut im,
                    &resized,
                    image_rect.x as i64,
                    image_rect.y as i64,
                );
            } else {
                let label = match preview {
                    ImagePreview::TooLarge => "图片过大，未预览",
                    ImagePreview::Ready | ImagePreview::Unsupported => "图片无法预览",
                };
                rounded(&mut im, image_rect, 4. * s, [238, 240, 248]);
                let font_size = 12. * s;
                let text_width = font.width(label, font_size);
                text(
                    &mut im,
                    font,
                    label,
                    image_rect.x + ((image_rect.w - text_width) / 2.).max(2. * s),
                    image_rect.y + ((image_rect.h - font_size) / 2.).max(2. * s),
                    font_size,
                    [85, 91, 112],
                );
            }
        }
    }
    let mut data = Cursor::new(vec![]);
    image::DynamicImage::ImageRgba8(im).write_to(&mut data, image::ImageFormat::Png)?;
    atomic_write(path, &data.into_inner())?;
    Ok((w, h))
}
