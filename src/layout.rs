use crate::{
    document::{groups, title, topics, Document},
    xml::Element,
};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::collections::HashSet;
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
    pub image: Option<(String, Box2)>,
    pub child_count: usize,
    pub summary: bool,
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
        let base = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        for name in ["msyh.ttc", "simhei.ttf", "arial.ttf"] {
            if let Ok(bytes) = std::fs::read(format!("{base}/Fonts/{name}")) {
                if let Ok(font) = FontArc::try_from_vec(bytes.clone()) {
                    return Ok(Self { bytes, font });
                }
            }
        }
        anyhow::bail!("找不到 Windows 字体")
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
    image: Option<(String, f32, f32)>,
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
    let mut h = lines.len() as f32 * (size * 1.45) + 24.;
    let image = e
        .child("img")
        .and_then(|i| i.attr("xhtml:src").or_else(|| i.attr("src")))
        .and_then(|src| {
            let path = src.trim_start_matches("xap:");
            let b = doc.entries.get(path)?;
            let im = image::load_from_memory(b).ok()?;
            let scale = (200. / im.width() as f32)
                .min(145. / im.height() as f32)
                .min(1.);
            Some((
                path.to_owned(),
                im.width() as f32 * scale,
                im.height() as f32 * scale,
            ))
        });
    if let Some((_, iw, ih)) = &image {
        w = w.max(iw + 32.);
        h += ih + 12.;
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
        image,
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
    let image = t.image.as_ref().map(|(p, w, h)| {
        (
            p.clone(),
            Box2 {
                x: x + (t.w - w) / 2.,
                y: r.bottom() - h - 12.,
                w: *w,
                h: *h,
            },
        )
    });
    out.nodes.push(Placed {
        id: t.e.attr("id").unwrap_or("").into(),
        rect: r,
        lines: t.lines.clone(),
        font_size: t.size,
        branch,
        depth,
        image,
        child_count: topics(t.e, "attached").len(),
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
        cy += c.total + 28.;
    }
    if !t.kids.is_empty() {
        for g in groups(t.e) {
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
                            .and_then(|b| b.elements().find(|e| e.attr("id") == Some(&g.id)))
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
                        let sx = bounds.right() + 46.;
                        let sy = bounds.cy() - st.total / 2.;
                        let start = out.nodes.len();
                        let sr = place(&st, sx, sy, depth + 1, branch, out, doc, font, closed);
                        out.nodes[start].summary = true;
                        out.decorations.push(Decoration {
                            rect: bounds,
                            label: String::new(),
                            summary: true,
                            branch,
                        });
                        out.edges.push(Edge {
                            from: (bounds.right() + 24., bounds.cy()),
                            to: (sx, sr.cy()),
                            branch,
                        });
                        all = all.union(sr)
                    }
                }
            }
        }
    }
    all
}
pub fn compute(doc: &Document, font: &Typography, closed: &HashSet<String>) -> Layout {
    let t = measure(doc.root(), 0, doc, font, closed);
    let mut out = Layout::default();
    out.bounds = place(&t, 0., 0., 0, 0, &mut out, doc, font, closed).expand(36.);
    out
}
