use crate::{
    document::{groups, title, topics, Document},
    xml::Element,
};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::{collections::HashSet, io::Cursor};
pub const MAX_IMAGE_PIXELS: u32 = 25_000_000;
#[derive(Clone, Copy, Debug, Default)]
pub struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Box2 {
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn cy(self) -> f32 {
        self.y + self.h / 2.
    }
    pub fn union(self, b: Self) -> Self {
        let x = self.x.min(b.x);
        let y = self.y.min(b.y);
        Self {
            x,
            y,
            w: self.right().max(b.right()) - x,
            h: self.bottom().max(b.bottom()) - y,
        }
    }
    pub fn expand(self, p: f32) -> Self {
        Self {
            x: self.x - p,
            y: self.y - p,
            w: self.w + 2. * p,
            h: self.h + 2. * p,
        }
    }
}
#[derive(Clone)]
pub struct Placed {
    pub id: String,
    pub rect: Box2,
    pub lines: Vec<String>,
    pub font_size: f32,
    pub branch: usize,
    pub depth: usize,
    pub images: Vec<(String, Box2, ImagePreview)>,
    pub child_count: usize,
    pub summary: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImagePreview {
    Ready,
    TooLarge,
    Unsupported,
}
#[derive(Clone)]
pub struct Edge {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub branch: usize,
}
#[derive(Clone)]
pub struct Decoration {
    pub rect: Box2,
    pub label: String,
    pub summary: bool,
    pub branch: usize,
}
#[derive(Clone, Default)]
pub struct Layout {
    pub nodes: Vec<Placed>,
    pub edges: Vec<Edge>,
    pub decorations: Vec<Decoration>,
    pub bounds: Box2,
}
pub const COLORS: [[u8; 3]; 6] = [
    [91, 105, 221],
    [39, 155, 143],
    [226, 156, 58],
    [170, 108, 195],
    [224, 113, 118],
    [83, 153, 202],
];
pub struct Typography {
    pub bytes: Vec<u8>,
    pub font: FontArc,
}
impl Typography {
    pub fn load() -> anyhow::Result<Self> {
        for path in crate::platform::fonts() {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if let Ok(font) = FontArc::try_from_vec(bytes.clone()) {
                if font.glyph_id('A').0 != 0
                    && (font.glyph_id('中').0 != 0
                        || (cfg!(windows) && path.ends_with("arial.ttf")))
                {
                    return Ok(Self { bytes, font });
                }
            }
        }
        anyhow::bail!(
            "没有可用的中文字体。请安装中文字体，或通过 RUSTXMIND_FONT 指定 TTF / TTC 文件。"
        )
    }
    pub fn scale(&self, size: f32) -> f32 {
        size * self.font.height_unscaled() / self.font.units_per_em().unwrap_or(2048.)
    }
    pub fn width(&self, t: &str, size: f32) -> f32 {
        let f = self.font.as_scaled(PxScale::from(self.scale(size)));
        t.chars()
            .map(|c| {
                if c == '\t' {
                    f.h_advance(f.glyph_id(' ')) * 4.
                } else {
                    f.h_advance(f.glyph_id(c))
                }
            })
            .sum()
    }
    pub fn wrap(&self, text: &str, size: f32, max: f32) -> Vec<String> {
        let mut out = vec![];
        let display = text.replace("\r\n", "\n").replace('\r', "\n");
        for line in display.split('\n') {
            let mut s = String::new();
            let mut width = 0.;
            for c in line.chars() {
                let w = self.width(&c.to_string(), size);
                if width + w > max && !s.is_empty() {
                    out.push(std::mem::take(&mut s));
                    width = 0.
                }
                s.push(c);
                width += w;
            }
            out.push(s)
        }
        out
    }
}
struct Tree<'a> {
    e: &'a Element,
    lines: Vec<String>,
    size: f32,
    w: f32,
    h: f32,
    total: f32,
    kids: Vec<Tree<'a>>,
    images: Vec<(String, f32, f32, ImagePreview)>,
}
fn measure<'a>(
    e: &'a Element,
    depth: usize,
    doc: &Document,
    font: &Typography,
    closed: &HashSet<String>,
) -> Tree<'a> {
    let size = if depth == 0 { 22. } else { 16. };
    let lines = font.wrap(&title(e), size, if depth == 0 { 280. } else { 228. });
    let mut w = lines.iter().map(|s| font.width(s, size)).fold(0., f32::max) + 40.;
    w = w.max(if depth == 0 { 190. } else { 92. });
    let images = e
        .elements()
        .filter(|element| element.local() == "img")
        .filter_map(|i| i.attr("xhtml:src").or_else(|| i.attr("src")))
        .filter(|src| crate::document::is_embedded_image(src))
        .filter_map(|src| {
            let (path, _) = crate::document::resolve_asset(doc.entries(), src.trim());
            let b = doc.entries().get(path)?;
            let dimensions = image::ImageReader::new(Cursor::new(b.as_slice()))
                .with_guessed_format()
                .ok()
                .and_then(|reader| reader.into_dimensions().ok());
            let (width, height, preview) = match dimensions {
                Some((width, height)) if width > 0 && height > 0 => {
                    let preview = if width
                        .checked_mul(height)
                        .is_some_and(|pixels| pixels <= MAX_IMAGE_PIXELS)
                    {
                        ImagePreview::Ready
                    } else {
                        ImagePreview::TooLarge
                    };
                    (width as f32, height as f32, preview)
                }
                _ => (180., 48., ImagePreview::Unsupported),
            };
            let scale = (200. / width).min(145. / height).min(1.);
            let (display_width, display_height) = if preview == ImagePreview::TooLarge {
                (180., 48.)
            } else {
                (width * scale, height * scale)
            };
            Some((path.to_owned(), display_width, display_height, preview))
        })
        .collect::<Vec<_>>();
    // 只有图片、没有标题的节点（粘贴截图会建出这种）不该为那行空文本留位置：
    // `wrap("")` 返回一个空串，按行数算会凭空多出 23px，图被挤到框的下半截。
    let text_lines = if title(e).is_empty() && !images.is_empty() {
        0
    } else {
        lines.len()
    };
    // 没有文本行时上下内边距各 12，图片才能居中；有文本行时仍保留原来的 24。
    let pad = if text_lines == 0 { 12. } else { 24. };
    let mut h = text_lines as f32 * (size * 1.45) + pad;
    if !images.is_empty() {
        let image_height = images.iter().map(|(_, _, h, _)| h + 12.).sum::<f32>();
        let image_width = images.iter().map(|(_, w, _, _)| w + 32.).fold(0., f32::max);
        w = w.max(image_width);
        h += image_height;
    }
    let kids = if closed.contains(e.attr("id").unwrap_or("")) {
        vec![]
    } else {
        topics(e, "attached")
            .iter()
            .map(|c| measure(c, depth + 1, doc, font, closed))
            .collect::<Vec<_>>()
    };
    let total = h
        .max(kids.iter().map(|t| t.total).sum::<f32>() + 28. * kids.len().saturating_sub(1) as f32);
    Tree {
        e,
        lines,
        size,
        w,
        h,
        total,
        kids,
        images,
    }
}
fn place(
    t: &Tree,
    x: f32,
    y: f32,
    depth: usize,
    branch: usize,
    out: &mut Layout,
    doc: &Document,
    font: &Typography,
    closed: &HashSet<String>,
) -> Box2 {
    let r = Box2 {
        x,
        y: y + (t.total - t.h) / 2.,
        w: t.w,
        h: t.h,
    };
    let mut image_bottom = r.bottom() - 12.;
    let images = t
        .images
        .iter()
        .rev()
        .map(|(path, w, h, preview)| {
            let image = (
                path.clone(),
                Box2 {
                    x: x + (t.w - w) / 2.,
                    y: image_bottom - h,
                    w: *w,
                    h: *h,
                },
                *preview,
            );
            image_bottom -= h + 12.;
            image
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    out.nodes.push(Placed {
        id: t.e.attr("id").unwrap_or("").into(),
        rect: r,
        lines: t.lines.clone(),
        font_size: t.size,
        branch,
        depth,
        images,
        child_count: topics(t.e, "attached").len() + topics(t.e, "detached").len(),
        summary: false,
    });
    let ch =
        t.kids.iter().map(|c| c.total).sum::<f32>() + 28. * t.kids.len().saturating_sub(1) as f32;
    let mut cy = y + (t.total - ch) / 2.;
    let mut all = r;
    let mut boxes = vec![];
    for (i, c) in t.kids.iter().enumerate() {
        let b = if depth == 0 { i % COLORS.len() } else { branch };
        let target = (x + t.w + 76., cy + c.total / 2.);
        out.edges.push(Edge {
            from: (r.right(), r.cy()),
            to: target,
            branch: b,
        });
        let rect = place(c, target.0, cy, depth + 1, b, out, doc, font, closed);
        boxes.push(rect);
        all = all.union(rect);
        // A subtree can extend below its nominal height through a summary
        // or a detached branch. Start the next sibling below its actual bounds.
        cy = (cy + c.total).max(rect.bottom()) + 28.;
    }
    if !t.kids.is_empty() {
        let mut ordered = groups(t.e);
        // Boundary order also identifies boundaries without an id. Sort only
        // the summary suffix by the first member's vertical position.
        let first_summary = ordered.partition_point(|g| g.kind == "boundary");
        ordered[first_summary..].sort_by_key(|g| {
            t.kids
                .iter()
                .position(|c| c.e.attr("id") == g.members.first().map(String::as_str))
                .unwrap_or(usize::MAX)
        });
        // Keep tall summaries clear of longer neighbouring subtrees.
        let summary_column = all.right() + 56.;
        let mut summary_floor = y;
        for (group_index, g) in ordered.into_iter().enumerate() {
            let members: Vec<Box2> = t
                .kids
                .iter()
                .zip(boxes.iter())
                .filter(|(c, _)| {
                    g.members
                        .iter()
                        .any(|id| Some(id.as_str()) == c.e.attr("id"))
                })
                .map(|(_, r)| *r)
                .collect();
            if let Some(first) = members.first() {
                let bounds = members
                    .iter()
                    .skip(1)
                    .fold(*first, |a, b| a.union(*b))
                    .expand(10.);
                if g.kind == "boundary" {
                    let label =
                        t.e.child("boundaries")
                            .and_then(|b| {
                                b.elements()
                                    .filter(|e| e.local() == "boundary")
                                    .nth(group_index)
                            })
                            .map(title)
                            .unwrap_or_default();
                    out.decorations.push(Decoration {
                        rect: bounds,
                        label,
                        summary: false,
                        branch,
                    });
                    all = all.union(bounds);
                } else if let Some(id) = g.summary {
                    if let Some(e) = doc.node(&id) {
                        let st = measure(e, depth + 1, doc, font, closed);
                        let sx = summary_column.max(bounds.right() + 46.);
                        let sy = (bounds.cy() - st.total / 2.).max(summary_floor);
                        let start = out.nodes.len();
                        let sr = place(&st, sx, sy, depth + 1, branch, out, doc, font, closed);
                        summary_floor = sr.bottom() + 28.;
                        out.nodes[start].summary = true;
                        out.decorations.push(Decoration {
                            rect: bounds,
                            label: String::new(),
                            summary: true,
                            branch,
                        });
                        out.edges.push(Edge {
                            from: (bounds.right() + 24., bounds.cy()),
                            to: (sx, out.nodes[start].rect.cy()),
                            branch,
                        });
                        all = all.union(sr)
                    }
                }
            }
        }
    }
    // Detached topics are separate roots: include their complete subtrees
    // in the bounds without drawing a parent edge.
    if !closed.contains(t.e.attr("id").unwrap_or("")) {
        for (i, floating) in topics(t.e, "detached").into_iter().enumerate() {
            let tree = measure(floating, depth + 1, doc, font, closed);
            let rect = place(
                &tree,
                x,
                all.bottom() + 48.,
                depth + 1,
                (branch + i + 1) % COLORS.len(),
                out,
                doc,
                font,
                closed,
            );
            all = all.union(rect);
        }
    }
    all
}
pub fn compute(doc: &Document, font: &Typography, closed: &HashSet<String>) -> Layout {
    compute_branch(doc, font, closed, doc.root())
}

pub fn compute_branch(
    doc: &Document,
    font: &Typography,
    closed: &HashSet<String>,
    root: &crate::xml::Element,
) -> Layout {
    let t = measure(root, 0, doc, font, closed);
    let mut out = Layout::default();
    out.bounds = place(&t, 0., 0., 0, 0, &mut out, doc, font, closed).expand(36.);
    out
}
