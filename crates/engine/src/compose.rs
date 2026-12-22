//! 右栏的一页：在内存叠加层里隐藏原文、画上译文，得到一个可以照常渲染的 `Document`。
//!
//! 叠加层由 `Document::with_overlay` 展示，原文件不改、不写盘；每页一个叠加层，改一页不影响
//! 其他页已经渲染好的内容。

use crate::glyphs::{self, Run};
use crate::rewrite::{self, Hide};
use crate::segment::{Page, Unit};
use crate::typeset::{Face, Ink, Placed, Set, Target, formula_at, is_bold, latin_font, spare_font};
use kurbo::{Affine, Point};
use reader_core::{Document, Quad, RawGlyph, Rect};
use reader_ops::edit::{self, FontSpec, TextBox, write_standard_font};
use reader_ops::pdf::{Data, Dict, EditDoc, Obj, Ref, StreamObj};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

/// `edit::add_text` 把第一行基线放在框顶往下多少，占字号的比例。
fn ascent(font: &FontSpec) -> f64 {
    if matches!(font, FontSpec::Standard(_)) { 0.718 } else { 0.8 }
}

/// 一段译文排好后的样子。
#[derive(Clone, Debug)]
pub struct Block {
    /// 在 `Page::units` 里的下标。
    pub unit: usize,
    pub targets: Vec<Target>,
    pub set: Set,
}

/// 右栏的一页。
pub struct Composed {
    /// 只有这一页被改过的文档，仅用于渲染这一页。
    pub doc: Document,
    /// 右栏这一页能选中的文字：译文，加上原样保留的原文。
    pub glyphs: Vec<RawGlyph>,
    pub blocks: Vec<Block>,
    /// 应隐藏而未能隐藏的原文字形数，非 0 说明内容流有没认出的写法。
    pub missed: usize,
}

pub fn page(doc: &Document, page: &Page, blocks: Vec<Block>) -> Option<Composed> {
    let (runs, to_page) = glyphs::collect(doc, page.page)?;
    let mut d = edit::open_engine(doc.engine_file()?, None, None).ok()?;
    let plan = Plan::new(page, &blocks, &runs);
    let mut new = rewrite::page(&mut d, page.page, to_page, &Hide { runs: &runs, glyphs: &plan.hidden, rules: &plan.rules })?;
    let pid = d.page(page.page).ok()?;
    let mut pd = d.get_dict(pid)?;

    let covers = if page.picture { covers(doc, page, &blocks) } else { Vec::new() };
    // 扫描页的公式没有字形可搬，把原页当作一张图，剪下公式那一块贴到新位置。
    let whole = page.picture.then(|| {
        let mut form = Dict::new();
        form.set("Type", Obj::name(b"XObject"));
        form.set("Subtype", Obj::name(b"Form"));
        form.set("BBox", Obj::Array([-1e5, -1e5, 1e5, 1e5].map(Obj::Real).to_vec()));
        form.set("Resources", Obj::Dict(new.resources.clone()));
        d.add(Obj::Stream(Box::new(StreamObj { dict: form, data: Data::Bytes(new.content.clone().into()) })))
    });
    if let Some(form) = whole {
        let mut x = d.dget(&new.resources, b"XObject").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        x.set("BtPage", Obj::Ref(form));
        new.resources.set("XObject", Obj::Dict(x));
    }
    let mut canvas = Canvas { d: &mut d, resources: new.resources, names: HashMap::new(), out: String::new(), from_page: to_page.inverse(), spare: Vec::new() };
    for c in &covers {
        let (r, ground) = (canvas.from_page.transform_rect_bbox(c.rect), c.paper);
        let _ = writeln!(canvas.out, "q {:.4} {:.4} {:.4} rg {:.3} {:.3} {:.3} {:.3} re f Q", ground[0], ground[1], ground[2], r.x0, r.y0, r.width(), r.height());
    }
    for (n, (b, moved)) in blocks.iter().zip(&plan.formulas).enumerate() {
        let color = covers.iter().find(|c| c.block == n).map_or(plan.colors[b.unit], |c| c.ink);
        canvas.block(&page.units[b.unit], b, moved, &Drawn { runs: &runs, fonts: &new.fonts, rules: &new.rules, whole: whole.is_some() }, color);
    }
    let (tail, resources, spare) = (canvas.out, canvas.resources, canvas.spare);
    let mut content = b"q\n".to_vec();
    content.extend(new.content);
    content.extend_from_slice(b"\nQ\n");
    content.extend_from_slice(tail.as_bytes());
    let stream = d.add(Obj::Stream(Box::new(StreamObj { dict: Dict::new(), data: Data::Bytes(content.into()) })));
    pd.set("Contents", Obj::Ref(stream));
    pd.set("Resources", Obj::Dict(resources));
    links(&d, &mut pd, to_page, &blocks, page);
    d.set(pid, Obj::Dict(pd));
    for s in spare {
        let font = spare_font(s.style.0, s.style.1);
        let top = s.baseline - ascent(&font) * s.size;
        // 框宽为零就不折行。
        let item = TextBox { text: s.text, rect: [s.x, top, s.x, top], font, size: s.size, color: s.color.map(f64::from), ..Default::default() };
        if let Err(e) = edit::add_text(&mut d, page.page, &item) {
            tracing::warn!("第 {} 页有字写不出来 {:?}：{e}", page.page + 1, item.text);
        }
    }
    let shown = doc.with_overlay(d.overlay().ok()?).ok()?;
    let glyphs = text(page, &blocks, &plan);
    Some(Composed { doc: shown, glyphs, blocks, missed: new.missed })
}

/// 扫描页上盖住一行原文的色块。
struct Cover {
    block: usize,
    rect: Rect2,
    paper: [f32; 3],
    /// 那里原来的字色，译文沿用。
    ink: [f32; 3],
}

/// 逐行取色：泛黄的纸、灰底的标题栏，盖上去都不留明显的补丁。
fn covers(doc: &Document, page: &Page, blocks: &[Block]) -> Vec<Cover> {
    let scale = 2.0f32;
    let Ok(bitmap) = doc.render(&reader_core::RenderRequest::page(page.page, scale), &reader_core::CancelToken::new()) else { return Vec::new() };
    let mut out = Vec::new();
    for (n, b) in blocks.iter().enumerate() {
        for l in &page.units[b.unit].lines {
            let r = l.rect.inflate(1.5, 2.0);
            let clamp = |v: f32, max: u32| ((v * scale).max(0.0) as u32).min(max);
            let (x0, x1, y0, y1) = (clamp(r.x0, bitmap.width), clamp(r.x1, bitmap.width), clamp(r.y0, bitmap.height), clamp(r.y1, bitmap.height));
            let mut pixels: Vec<[u8; 3]> =
                (y0..y1).flat_map(|y| (x0..x1).map(move |x| (y * bitmap.width + x) as usize * 4)).map(|i| [bitmap.data[i], bitmap.data[i + 1], bitmap.data[i + 2]]).collect();
            if pixels.is_empty() {
                continue;
            }
            // 一行字里纸总比墨多：按亮度排序，取偏亮处为纸色，最暗的百分之一为墨色。反白的标题反之。
            pixels.sort_by_key(|p| p.iter().map(|c| u32::from(*c)).sum::<u32>());
            let at = |f: f32| pixels[((pixels.len() - 1) as f32 * f) as usize].map(|c| f32::from(c) / 255.0);
            let (dark, light) = (at(0.01), at(0.99));
            // 纸色取一段的平均，单个像素会带上扫描噪点的偏色。
            let span = &pixels[pixels.len() / 2..(pixels.len() * 4 / 5).max(pixels.len() / 2 + 1)];
            let middle = [0, 1, 2].map(|c| span.iter().map(|p| f32::from(p[c])).sum::<f32>() / span.len() as f32 / 255.0);
            let sum = |c: [f32; 3]| c.iter().sum::<f32>();
            let ink = if sum(middle) - sum(dark) >= sum(light) - sum(middle) { dark } else { light };
            out.push(Cover { block: n, rect: Rect2::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)), paper: middle, ink });
        }
    }
    out
}

/// 哪些原文字形要隐藏，哪些公式字形要搬到译文里。
struct Plan {
    hidden: Vec<Vec<bool>>,
    /// 每个块的每处公式：组成它的字形（组、组内下标）。
    formulas: Vec<Vec<Vec<(usize, usize)>>>,
    rules: Vec<Rect2>,
    /// 每段原文占多数的颜色。
    colors: Vec<[f32; 3]>,
    /// 隐藏掉的字形原点，右栏取字时一并去掉。
    gone: Near,
}

type Rect2 = kurbo::Rect;

impl Plan {
    fn new(page: &Page, blocks: &[Block], runs: &[Run]) -> Plan {
        // 字符按原点认领：取字和取字形走的是同一个解释器，原点逐位一致。
        let mut owner = Near::default();
        let mut others = Near::default();
        let mut mine: HashSet<usize> = HashSet::new();
        for (n, b) in blocks.iter().enumerate() {
            let u = &page.units[b.unit];
            for l in &u.lines {
                for &i in &l.chars {
                    owner.add(origin(&page.text.chars[i].quad), n * 4096);
                    mine.insert(i);
                }
            }
            for (k, f) in u.formulas.iter().enumerate() {
                for &i in &f.chars {
                    owner.add(origin(&page.text.chars[i].quad), n * 4096 + k + 1);
                }
            }
        }
        for (i, c) in page.text.chars.iter().enumerate() {
            if !mine.contains(&i) && !c.synthetic {
                others.add(origin(&c.quad), 0);
            }
        }
        let mut formulas: Vec<Vec<Vec<(usize, usize)>>> = blocks.iter().map(|b| vec![Vec::new(); page.units[b.unit].formulas.len()]).collect();
        let mut votes: Vec<HashMap<[u32; 3], usize>> = vec![HashMap::new(); page.units.len()];
        let mut gone = Near::default();
        let mut hidden = Vec::with_capacity(runs.len());
        for (r, run) in runs.iter().enumerate() {
            let mut row = Vec::with_capacity(run.glyphs.len());
            for (i, g) in run.glyphs.iter().enumerate() {
                let at = g.origin();
                let found = owner.last(at).or_else(|| {
                    // 取字时丢掉的字形：没有 Unicode 映射的公式零件、描粗用的重影。落在某段的行里、
                    // 又不属于别的内容，就跟着那一段走。
                    if others.last(at).is_some() {
                        return None;
                    }
                    blocks.iter().enumerate().find_map(|(n, b)| {
                        let u = &page.units[b.unit];
                        let inside = |r: &reader_core::Rect, pad: f64| {
                            at.x >= f64::from(r.x0) - pad && at.x <= f64::from(r.x1) + pad && at.y >= f64::from(r.y0) - pad && at.y <= f64::from(r.y1) + pad
                        };
                        if let Some(k) = u.formulas.iter().position(|f| inside(&f.rect, 0.5)) {
                            return Some(n * 4096 + k + 1);
                        }
                        u.lines.iter().any(|l| inside(&l.rect, 0.0)).then_some(n * 4096)
                    })
                });
                row.push(found.is_some());
                let Some(found) = found else { continue };
                gone.add(at, 0);
                let (n, k) = (found / 4096, found % 4096);
                if k > 0 {
                    formulas[n][k - 1].push((r, i));
                } else if let Some(c) = run.color {
                    *votes[blocks[n].unit].entry(c.map(f32::to_bits)).or_default() += 1;
                }
            }
            hidden.push(row);
        }
        let colors = votes.iter().map(|v| v.iter().max_by_key(|(_, n)| **n).map_or([0.0; 3], |(c, _)| c.map(f32::from_bits))).collect();
        // 公式里的分数线、根号横线随公式隐藏并重画；正文行里的下划线一并去掉。
        let rules = blocks
            .iter()
            .flat_map(|b| &page.units[b.unit].lines)
            .map(|l| Rect2::new(f64::from(l.rect.x0) - 1.0, f64::from(l.rect.y0), f64::from(l.rect.x1) + 1.0, f64::from(l.rect.y1) + 0.5))
            .collect();
        Plan { hidden, formulas, rules, colors, gone }
    }
}

/// 字形原点：取字时的框是 (-220, 880)/1000 em，原点在左下角往上五分之一处。
fn origin(q: &Quad) -> Point {
    let (top, foot) = (q.points[0], q.points[3]);
    Point::new(f64::from(foot.x + (top.x - foot.x) * 0.2), f64::from(foot.y + (top.y - foot.y) * 0.2))
}

/// 按位置查找，容差约 0.05 点。
#[derive(Default)]
struct Near(HashMap<(i32, i32), usize>);

impl Near {
    fn cell(p: Point) -> (i32, i32) {
        ((p.x * 20.0).round() as i32, (p.y * 20.0).round() as i32)
    }
    fn add(&mut self, p: Point, v: usize) {
        self.0.insert(Self::cell(p), v);
    }
    fn last(&self, p: Point) -> Option<usize> {
        let (x, y) = Self::cell(p);
        [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)].iter().find_map(|(dx, dy)| self.0.get(&(x + dx, y + dy)).copied())
    }
}

/// 原页面上画过的东西，公式从这里原样取。
struct Drawn<'a> {
    runs: &'a [Run],
    fonts: &'a [Option<Obj>],
    rules: &'a [Rect2],
    /// 整页是一张图：公式从 `/BtPage` 剪。
    whole: bool,
}

/// 往页面末尾追加的内容。
struct Canvas<'a> {
    d: &'a mut EditDoc,
    resources: Dict,
    /// 已登记的字体：对象 → 资源名。
    names: HashMap<String, String>,
    out: String,
    from_page: Affine,
    /// 要用备用字体写的字，等页面写好后再补。
    spare: Vec<Spare>,
}

/// 用备用字体写的一小段。
struct Spare {
    text: String,
    x: f64,
    end: f64,
    baseline: f64,
    size: f64,
    /// 衬线、粗体。
    style: (bool, bool),
    color: [f32; 3],
}

impl Canvas<'_> {
    fn block(&mut self, u: &Unit, b: &Block, moved: &[Vec<(usize, usize)>], drawn: &Drawn<'_>, color: [f32; 3]) {
        let size = f64::from(b.set.size);
        let _ = writeln!(self.out, "q {:.4} {:.4} {:.4} rg", color[0], color[1], color[2]);
        // 每句译文的西文、中文字体名；段首小标题单独用粗体。
        let faces: Vec<[String; 2]> = b.targets.iter().map(|t| [self.latin(u.serif, is_bold(u, t)), self.han(u.serif, is_bold(u, t))]).collect();
        self.out.push_str("BT\n");
        let mut font = "";
        for p in &b.set.placed {
            let Ink::Char(c, face) = p.ink else { continue };
            if c == ' ' {
                continue;
            }
            if face == Face::Spare {
                self.write_spare(c, p, size, (u.serif, is_bold(u, &b.targets[p.target])), color);
                continue;
            }
            let name = &faces[p.target][usize::from(face == Face::Han)];
            if font != name {
                let _ = writeln!(self.out, "/{name} 1 Tf");
                font = name;
            }
            let m = self.from_page * Affine::translate((f64::from(p.x), f64::from(p.baseline))) * Affine::scale_non_uniform(size, -size);
            self.place(m);
            match face {
                Face::Han => {
                    let mut buf = [0; 2];
                    self.out.push('<');
                    for unit in c.encode_utf16(&mut buf) {
                        let _ = write!(self.out, "{unit:04X}");
                    }
                    self.out.push_str("> Tj\n");
                }
                Face::Latin => {
                    let _ = writeln!(self.out, "<{:02X}> Tj", win_ansi(c));
                }
                Face::Spare => {}
            }
        }
        self.out.push_str("ET\n");
        for p in &b.set.placed {
            let Ink::Formula(k) = p.ink else { continue };
            self.formula(u, k, p, b.set.formula_scale, &moved[k], drawn);
        }
        self.out.push_str("Q\n");
    }

    /// 紧挨着上一个字的并成一段：每段各嵌一份字形，段越少越好。
    fn write_spare(&mut self, c: char, p: &Placed, size: f64, style: (bool, bool), color: [f32; 3]) {
        let (x, baseline) = (f64::from(p.x), f64::from(p.baseline));
        let end = x + f64::from(p.width);
        match self.spare.last_mut() {
            Some(s) if s.baseline == baseline && (s.end - x).abs() < 0.01 && s.size == size && s.style == style && s.color == color => {
                s.text.push(c);
                s.end = end;
            }
            _ => self.spare.push(Spare { text: c.into(), x, end, baseline, size, style, color }),
        }
    }

    fn latin(&mut self, serif: bool, bold: bool) -> String {
        let font = latin_font(serif, bold);
        if let Some(n) = self.names.get(font.name()) {
            return n.clone();
        }
        let r = write_standard_font(self.d, font);
        self.font(font.name().to_string(), Obj::Ref(r))
    }

    fn han(&mut self, serif: bool, bold: bool) -> String {
        let key = format!("han-{serif}-{bold}");
        if let Some(n) = self.names.get(&key) {
            return n.clone();
        }
        let r = han_font(self.d, serif, bold);
        self.font(key, Obj::Ref(r))
    }

    /// 用原字体、原字符码在新位置重画一处公式。
    fn formula(&mut self, u: &Unit, k: usize, p: &Placed, scale: f32, glyphs: &[(usize, usize)], drawn: &Drawn<'_>) {
        let Drawn { runs, fonts, rules, whole } = *drawn;
        let f = &u.formulas[k];
        let shift = formula_at(f, p, scale);
        if whole {
            let r = Rect2::new(f64::from(f.rect.x0) - 0.5, f64::from(f.rect.y0) - 0.5, f64::from(f.rect.x1) + 0.5, f64::from(f.rect.y1) + 0.5);
            let r = (self.from_page * shift).transform_rect_bbox(r);
            let [a, b, c, d, e, g] = (self.from_page * shift * self.from_page.inverse()).as_coeffs();
            let _ = writeln!(self.out, "q {:.3} {:.3} {:.3} {:.3} re W n {a:.5} {b:.5} {c:.5} {d:.5} {e:.3} {g:.3} cm /BtPage Do Q", r.x0, r.y0, r.width(), r.height());
            return;
        }
        // 分数线、根号横线。
        for r in rules {
            // 整条线都在公式的宽度之内才是它的；上一行的分数线会挨得很近，但左右对不上。
            let (x0, x1, y0, y1) = (f64::from(f.rect.x0) - 1.0, f64::from(f.rect.x1) + 1.0, f64::from(f.rect.y0) - 2.0, f64::from(f.rect.y1) + 2.0);
            if r.x0 < x0 || r.x1 > x1 || r.y0 < y0 || r.y1 > y1 {
                continue;
            }
            // 描边画出的线没有厚度，给它 TeX 默认的 0.4 点。
            let r = if r.height() < 0.1 { r.inflate(0.0, 0.2) } else { *r };
            let r = (self.from_page * shift).transform_rect_bbox(r);
            let _ = writeln!(self.out, "{:.3} {:.3} {:.3} {:.3} re f", r.x0, r.y0, r.width(), r.height());
        }
        self.out.push_str("BT\n");
        let mut current = (usize::MAX, String::new());
        for &(r, i) in glyphs {
            let run = &runs[r];
            if run.invisible {
                continue;
            }
            if current.0 != r {
                let Some(font) = &fonts[r] else { continue };
                let name = self.font(format!("{font:?}"), font.clone());
                let c = run.color.unwrap_or([0.0; 3]);
                let _ = writeln!(self.out, "/{name} 1 Tf {:.4} {:.4} {:.4} rg", c[0], c[1], c[2]);
                current = (r, name);
            }
            let g = &run.glyphs[i];
            self.place(self.from_page * shift * g.em);
            // 码宽与改写时一致：组内任何码超过一个字节，就都是两字节。
            if run.glyphs.iter().any(|g| g.code > 0xff) || two_byte(self.d, fonts[r].as_ref()) {
                let _ = writeln!(self.out, "<{:04X}> Tj", g.code);
            } else {
                let _ = writeln!(self.out, "<{:02X}> Tj", g.code);
            }
        }
        self.out.push_str("ET\n");
    }

    fn place(&mut self, m: Affine) {
        let [a, b, c, d, e, f] = m.as_coeffs();
        let _ = write!(self.out, "{a:.5} {b:.5} {c:.5} {d:.5} {e:.3} {f:.3} Tm ");
    }

    /// 登记一个字体资源，返回它的名字。
    fn font(&mut self, key: String, font: Obj) -> String {
        if let Some(n) = self.names.get(&key) {
            return n.clone();
        }
        let mut fonts = self.d.dget(&self.resources, b"Font").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        let name = format!("BtT{}", self.names.len());
        fonts.set(name.as_bytes(), font);
        self.resources.set("Font", Obj::Dict(fonts));
        self.names.insert(key, name.clone());
        name
    }
}

fn two_byte(d: &EditDoc, font: Option<&Obj>) -> bool {
    font.map(|f| d.resolve(f)).and_then(|o| o.as_dict().map(|f| f.name(b"Subtype") == Some(b"Type0"))).unwrap_or(false)
}

/// 不嵌入的简体中文字体：渲染时由内核换成系统里的黑体或宋体（`reader-core` 的 system-fonts），
/// 因此叠加层里不必塞进十几兆的字体文件。
fn han_font(d: &mut EditDoc, serif: bool, bold: bool) -> Ref {
    let name: &[u8] = match (serif, bold) {
        (true, false) => b"STSong-Light",
        (true, true) => b"STSong-Bold",
        (false, false) => b"STHeiti-Regular",
        (false, true) => b"STHeiti-Bold",
    };
    let mut fd = Dict::new();
    fd.set("Type", Obj::name(b"FontDescriptor"));
    fd.set("FontName", Obj::name(name));
    fd.set("Flags", Obj::Int(4 | if serif { 2 } else { 0 } | if bold { 1 << 18 } else { 0 }));
    fd.set("FontBBox", Obj::Array([-100, -200, 1100, 900].map(Obj::Int).to_vec()));
    fd.set("ItalicAngle", Obj::Int(0));
    fd.set("Ascent", Obj::Int(880));
    fd.set("Descent", Obj::Int(-120));
    fd.set("CapHeight", Obj::Int(700));
    fd.set("StemV", Obj::Int(if bold { 140 } else { 80 }));
    fd.set("FontWeight", Obj::Int(if bold { 700 } else { 400 }));
    let fd = d.add(Obj::Dict(fd));
    let mut info = Dict::new();
    info.set("Registry", Obj::Str(b"Adobe".to_vec()));
    info.set("Ordering", Obj::Str(b"GB1".to_vec()));
    info.set("Supplement", Obj::Int(5));
    let mut cid = Dict::new();
    cid.set("Type", Obj::name(b"Font"));
    cid.set("Subtype", Obj::name(b"CIDFontType2"));
    cid.set("BaseFont", Obj::name(name));
    cid.set("CIDSystemInfo", Obj::Dict(info));
    cid.set("DW", Obj::Int(1000));
    cid.set("FontDescriptor", Obj::Ref(fd));
    let cid = d.add(Obj::Dict(cid));
    let mut font = Dict::new();
    font.set("Type", Obj::name(b"Font"));
    font.set("Subtype", Obj::name(b"Type0"));
    font.set("BaseFont", Obj::name(name));
    font.set("Encoding", Obj::name(b"UniGB-UTF16-H"));
    font.set("DescendantFonts", Obj::Array(vec![Obj::Ref(cid)]));
    d.add(Obj::Dict(font))
}

/// WinAnsi 编码；`typeset::face` 只把这里有的字符交给西文字体。
fn win_ansi(c: char) -> u8 {
    match c {
        ' '..='~' | '\u{a1}'..='\u{ff}' => c as u32 as u8,
        '€' => 0x80,
        'ƒ' => 0x83,
        'Š' => 0x8a,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '™' => 0x99,
        'š' => 0x9a,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        _ => b'?',
    }
}

/// 译文重排后，原文里引用、网址的链接框就对不上字了：去掉落在译文段落里的链接批注。
fn links(d: &EditDoc, pd: &mut Dict, to_page: Affine, blocks: &[Block], page: &Page) {
    let Some(annots) = pd.get(b"Annots").map(|o| d.resolve(o)).and_then(|o| o.as_array().cloned()) else { return };
    let kept: Vec<Obj> = annots
        .into_iter()
        .filter(|a| {
            let Some(a) = d.resolve(a).as_dict().cloned() else { return true };
            if a.name(b"Subtype") != Some(b"Link") {
                return true;
            }
            let Some(r) = d.dget(&a, b"Rect").and_then(|o| o.as_array().map(|v| v.iter().filter_map(|x| d.resolve(x).as_f64()).collect::<Vec<_>>())).filter(|v| v.len() == 4)
            else {
                return true;
            };
            let c = to_page * Point::new((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
            let c = reader_core::Point { x: c.x as f32, y: c.y as f32 };
            !blocks.iter().any(|b| page.units[b.unit].lines.iter().any(|l| l.rect.inflate(1.0, 1.0).contains(c)))
        })
        .collect();
    pd.set("Annots", Obj::Array(kept));
}

/// 右栏可选中的文字：未翻译的原文字形照旧，译文和搬动过的公式按新位置加进去。
fn text(page: &Page, blocks: &[Block], plan: &Plan) -> Vec<RawGlyph> {
    let mut out: Vec<RawGlyph> = page.content.glyphs.iter().filter(|g| plan.gone.last(origin(&g.quad)).is_none()).cloned().collect();
    for b in blocks {
        let u = &page.units[b.unit];
        for p in &b.set.placed {
            match p.ink {
                Ink::Char(c, _) => out.push(RawGlyph { text: c.to_string(), quad: cell(p.x, p.baseline, p.width, b.set.size), size: b.set.size, ..Default::default() }),
                Ink::Formula(k) => {
                    let f = &u.formulas[k];
                    let t = formula_at(f, p, b.set.formula_scale);
                    for &i in &f.chars {
                        let c = &page.text.chars[i];
                        let quad = Quad {
                            points: c.quad.points.map(|q| {
                                let q = t * Point::new(f64::from(q.x), f64::from(q.y));
                                reader_core::Point { x: q.x as f32, y: q.y as f32 }
                            }),
                        };
                        out.push(RawGlyph { text: c.c.to_string(), quad, size: c.size * b.set.formula_scale, ..Default::default() });
                    }
                }
            }
        }
    }
    out
}

/// 一个字的框，和内核取字时的约定一致（上 0.88 em，下 0.22 em）。
pub fn cell(x: f32, baseline: f32, width: f32, size: f32) -> Quad {
    Quad::from_rect(Rect::new(x, baseline - 0.88 * size, x + width, baseline + 0.22 * size))
}

pub type Shared = Arc<Composed>;
