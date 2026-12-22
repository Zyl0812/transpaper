//! 把一段译文排回原段落的位置：中文断行规则、行内公式、两端对齐，放不下时逐级让步。
//!
//! 让步的顺序：先压行距，再借段落下方的空白，再缩字号（不低于原字号的 `MIN_SCALE`），
//! 仍放不下就截断并标记 `overflow`，由界面悬停展开全文。任何情况下都不会压到下一个块。

use crate::segment::{Align, Formula, Kind, Line, Unit};
use reader_core::Rect;
use reader_ops::edit::{FontSpec, StandardFont, measure_text};
use std::collections::HashMap;
use std::sync::Mutex;

/// 字号最多缩到原来的几成；再小就读不清了，改用悬停展开。
const MIN_SCALE: f32 = 0.72;
/// 行距（相对字号）的上限、理想值和下限。中文没有升降部，行距要比英文松才不显得挤。
const LEADING: [f32; 3] = [1.75, 1.5, 1.22];

/// 译文的一句，及它对应的原文句子（段内下标；模型合并句子时会有多个）。
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Target {
    pub from: Vec<usize>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    /// 中日韩字：系统字体，不嵌入。
    Han,
    /// WinAnsi 能表示的西文：引擎内置的标准字体。
    Latin,
}

#[derive(Clone, Copy, Debug)]
pub enum Ink {
    Char(char, Face),
    Formula(usize),
}

/// 排好的一个字或一处公式，页面空间。
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub ink: Ink,
    /// 属于第几句译文。
    pub target: usize,
    /// 在那句译文里是第几个字符（公式取占位符的 `{`）。
    pub at: usize,
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
}

#[derive(Clone, Debug)]
pub struct Set {
    pub placed: Vec<Placed>,
    pub size: f32,
    /// 公式相对原大小的缩放。
    pub formula_scale: f32,
    pub overflow: bool,
}

/// 测好宽度的一个不可断单元。
#[derive(Clone, Debug)]
struct Atom {
    items: Vec<(Ink, usize, usize, f32)>,
    width: f32,
    /// 前面可以断行。
    break_before: bool,
    /// 是空格：行首行尾丢弃。
    space: bool,
    /// 与前一个单元之间补的中西文间隙（字号的倍数，已乘字号）。
    gap: f32,
    /// 在基线上方、下方伸出多少（公式可能高过文字）。
    up: f32,
    down: f32,
}

pub fn latin_font(u: &Unit) -> StandardFont {
    match (u.serif, u.bold) {
        (true, false) => StandardFont::TimesRoman,
        (true, true) => StandardFont::TimesBold,
        (false, false) => StandardFont::Helvetica,
        (false, true) => StandardFont::HelveticaBold,
    }
}

/// 标准字体里一个字符的宽度（1 em 为 1）。排版会反复问同样的字，查一次记一次。
fn latin_width(font: StandardFont, c: char) -> f32 {
    static SEEN: Mutex<Option<HashMap<(&'static str, char), f32>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    *seen.get_or_insert_default().entry((font.name(), c)).or_insert_with(|| measure_text(&FontSpec::Standard(font), c.encode_utf8(&mut [0; 4]), 1.0).map_or(0.5, |w| w as f32))
}

/// 只收紧跟得上中文字号的西文；其余（中文、全角标点、希腊字母）都用中文字体。
fn face(c: char) -> Face {
    match c {
        ' '..='~' | '\u{a1}'..='\u{ff}' if !matches!(c, '×' | '·' | '÷' | '±' | '°' | '§' | '¨') => Face::Latin,
        'Œ' | 'œ' | 'Š' | 'š' | 'Ž' | 'ž' | 'Ÿ' | 'ƒ' | '€' | '™' | '•' | '–' => Face::Latin,
        _ => Face::Han,
    }
}

fn no_line_start(c: char) -> bool {
    "，。、；：？！）》」』】〕〉”’％‰·…—～,.;:?!)]}%°".contains(c)
}

fn no_line_end(c: char) -> bool {
    "（《「『【〔〈“‘([{$￥#".contains(c)
}

/// 引擎字体里没有的字符换成近似写法，避免画出豆腐块。
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{a0}' | '\u{2002}'..='\u{200a}' | '\t' | '\n' | '\r' => out.push(' '),
            '\u{200b}' | '\u{feff}' | '\u{ad}' => {}
            '\u{2010}' | '\u{2011}' | '\u{2212}' => out.push('-'),
            c => out.push(c),
        }
    }
    out
}

/// `{v12}` 形式的占位符：编号和它的长度（字符数）。
pub fn placeholder(rest: &[char]) -> Option<(usize, usize)> {
    if rest.first() != Some(&'{') || !matches!(rest.get(1), Some('v' | 'V')) {
        return None;
    }
    let end = rest.iter().take(8).position(|c| *c == '}')?;
    let n: usize = rest[2..end].iter().collect::<String>().parse().ok()?;
    (n > 0).then_some((n - 1, end + 1))
}

fn atoms(u: &Unit, targets: &[Target], size: f32) -> Vec<Atom> {
    let font = latin_font(u);
    let scale = size / u.size;
    let mut out: Vec<Atom> = Vec::new();
    let mut prev: Option<char> = None;
    for (t, target) in targets.iter().enumerate() {
        let chars: Vec<char> = tidy(&target.text).chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if let Some((k, len)) = placeholder(&chars[i..])
                && let Some(f) = u.formulas.get(k)
            {
                let w = f.rect.width() * scale;
                let gap = if prev.is_some_and(|c| !c.is_whitespace() && !no_line_end(c)) { 0.12 * size } else { 0.0 };
                out.push(Atom { items: vec![(Ink::Formula(k), t, i, w)], width: w, break_before: prev.is_none_or(|c| !no_line_end(c)), space: false, gap, up: (f.baseline - f.rect.y0) * scale, down: (f.rect.y1 - f.baseline) * scale });
                prev = Some('x');
                i += len;
                continue;
            }
            let c = chars[i];
            if c == ' ' {
                // 中文之间的空格是模型多打的，丢掉。
                let next = chars.get(i + 1).copied();
                let han = |c: Option<char>| c.is_some_and(|c| face(c) == Face::Han);
                if !(han(prev) || han(next)) && prev.is_some() {
                    let w = 0.25 * size;
                    out.push(Atom { items: vec![(Ink::Char(' ', Face::Latin), t, i, w)], width: w, break_before: true, space: true, gap: 0.0, up: 0.0, down: 0.0 });
                    prev = Some(' ');
                }
                i += 1;
                continue;
            }
            let f = face(c);
            // 一个西文词是一个单元，在连字符后可断；中文每字一个单元。
            let mut end = i + 1;
            if f == Face::Latin {
                while end < chars.len() && chars[end] != ' ' && face(chars[end]) == Face::Latin && placeholder(&chars[end..]).is_none() && !(matches!(chars[end - 1], '-' | '/' | '–') && end - i > 2) && end - i < 40 {
                    end += 1;
                }
            }
            let items: Vec<(Ink, usize, usize, f32)> = (i..end)
                .map(|k| {
                    let c = chars[k];
                    let w = if f == Face::Han { size } else { latin_width(font, c) * size };
                    (Ink::Char(c, f), t, k, w)
                })
                .collect();
            let break_before = match prev {
                None => false,
                Some(p) => !no_line_start(c) && !no_line_end(p) && (f == Face::Han || face(p) == Face::Han || p == ' ' || matches!(p, '-' | '/' | '–')),
            };
            // 中西文之间留四分之一空，标点旁边不留。
            let mixed = prev.is_some_and(|p| p != ' ' && (face(p) == Face::Han) != (f == Face::Han) && !punct(p) && !punct(c));
            out.push(Atom { width: items.iter().map(|i| i.3).sum(), items, break_before, space: false, gap: if mixed { 0.2 * size } else { 0.0 }, up: 0.8 * size, down: 0.2 * size });
            prev = Some(chars[end - 1]);
            i = end;
        }
    }
    out
}

fn punct(c: char) -> bool {
    no_line_start(c) || no_line_end(c)
}

/// 第 n 行可用的左右边界。跟着原文各行走，绕排的插图旁边因此也不会被压到。
struct Slots<'a> {
    lines: &'a [Line],
    left: f32,
    right: f32,
    indent: f32,
}

impl Slots<'_> {
    fn new(u: &Unit) -> Slots<'_> {
        let right = u.lines.iter().map(|l| l.rect.x1).fold(f32::MIN, f32::max);
        let left = u.lines.iter().skip(usize::from(u.lines.len() > 1)).map(|l| l.rect.x0).fold(f32::INFINITY, f32::min);
        Slots { lines: &u.lines, left: left.min(if u.indent > 0.0 { f32::INFINITY } else { u.lines[0].rect.x0 }), right, indent: u.indent }
    }

    /// 顶在 `y0`、底在 `y1` 的一行：与它重叠的原文行若连续两行以上都让开了同一侧，就跟着让。
    fn at(&self, first: bool, y0: f32, y1: f32) -> (f32, f32) {
        let (mut left, mut right) = (self.left, self.right);
        let near: Vec<usize> = (0..self.lines.len()).filter(|&i| self.lines[i].rect.y0 < y1 && self.lines[i].rect.y1 > y0).collect();
        let step = 1.5 * (y1 - y0);
        for &i in &near {
            let pair = |f: &dyn Fn(&Line) -> bool| f(&self.lines[i]) && [i.checked_sub(1), Some(i + 1)].into_iter().flatten().filter_map(|k| self.lines.get(k)).any(f);
            if i > 0 && pair(&|l| l.rect.x0 > self.left + step) {
                left = left.max(self.lines[i].rect.x0);
            }
            if i + 1 < self.lines.len() && pair(&|l| l.rect.x1 < self.right - 2.0 * step) {
                right = right.min(self.lines[i].rect.x1);
            }
        }
        (if first { left + self.indent } else { left }, right.max(left + 1.0))
    }
}

struct Row {
    atoms: std::ops::Range<usize>,
    width: f32,
    up: f32,
    down: f32,
}

/// 断行。`limit(行号)` 给出该行宽度。
fn wrap(atoms: &[Atom], limit: &dyn Fn(usize) -> f32) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut start = 0;
    while start < atoms.len() {
        while start < atoms.len() && atoms[start].space {
            start += 1;
        }
        if start >= atoms.len() {
            break;
        }
        let max = limit(rows.len());
        let mut width = 0.0;
        let mut end = start;
        // 最近一个可断的位置，和断在那里的行宽。
        let mut safe: Option<(usize, f32)> = None;
        while end < atoms.len() {
            let a = &atoms[end];
            if end > start && a.break_before {
                safe = Some((end, width));
            }
            let w = a.width + if end > start { a.gap } else { 0.0 };
            // 行尾的全角标点可以悬出半个字宽，省去一次难看的换行。
            let hang = match a.items.last() {
                Some((Ink::Char(c, Face::Han), ..)) if a.items.len() == 1 && no_line_start(*c) => 0.5 * a.width,
                _ => 0.0,
            };
            if width + w - hang > max + 0.01 && end > start && !a.space {
                break;
            }
            width += w;
            end += 1;
        }
        if end < atoms.len() {
            match safe {
                Some((at, w)) => (end, width) = (at, w),
                // 整行没有可断处（超长的西文串）：硬断。
                None => end = end.max(start + 1),
            }
        }
        let mut last = end;
        while last > start && atoms[last - 1].space {
            last -= 1;
            width -= atoms[last].width;
        }
        let row = &atoms[start..last];
        rows.push(Row { atoms: start..last, width, up: row.iter().map(|a| a.up).fold(0.0, f32::max), down: row.iter().map(|a| a.down).fold(0.0, f32::max) });
        start = end;
    }
    rows
}

pub fn set(u: &Unit, targets: &[Target]) -> Set {
    let slots = Slots::new(u);
    let single = u.lines.len() == 1;
    let top = u.lines[0].baseline - 0.82 * u.size;
    let foot = u.lines.last().map_or(u.rect.y1, |l| l.baseline + 0.2 * u.size);
    // 借用下方空白时，离下一个块至少留四分之一字高。
    let floor = (u.floor - 0.25 * u.size).max(foot);
    let mut scale = 1.0;
    loop {
        let size = u.size * scale;
        let atoms = atoms(u, targets, size);
        let last_try = scale <= MIN_SCALE + 1e-3;
        for (k, bottom) in [(1, foot), (2, foot), (2, floor)] {
            if k == 1 && single {
                continue;
            }
            // 行距收紧两次后仍放不下，就缩小字号再来。
            if let Some(set) = place(u, &slots, &atoms, size, LEADING[k], top, bottom, false) {
                return set;
            }
        }
        if last_try {
            return place(u, &slots, &atoms, size, LEADING[2], top, floor, true).expect("允许截断时必有结果");
        }
        scale = (scale - 0.04).max(MIN_SCALE);
    }
}

#[allow(clippy::too_many_arguments)]
fn place(u: &Unit, slots: &Slots<'_>, atoms: &[Atom], size: f32, leading: f32, top: f32, bottom: f32, cut: bool) -> Option<Set> {
    let pitch = leading * size;
    // 单行的标题、图注：原文多窄都无所谓，可以一直排到栏的右边界。
    let y_of = |n: usize| top + n as f32 * pitch;
    let rows = wrap(atoms, &|n| {
        let (l, r) = slots.at(n == 0, y_of(n), y_of(n) + size);
        r - l
    });
    // 高过文字的公式把所在行撑开。
    let grow: Vec<f32> = rows.iter().map(|r| (r.up - 0.82 * size).max(0.0) * 0.8 + (r.down - 0.3 * size).max(0.0) * 0.8).collect();
    let need = 0.82 * size + (rows.len().saturating_sub(1)) as f32 * pitch + 0.2 * size + grow.iter().sum::<f32>();
    let mut overflow = false;
    let mut count = rows.len();
    if top + need > bottom + 0.6 {
        if !cut {
            return None;
        }
        overflow = true;
        while count > 1 && top + 0.82 * size + (count - 1) as f32 * pitch + 0.2 * size + grow[..count].iter().sum::<f32>() > bottom + 0.6 {
            count -= 1;
        }
    }
    // 有富余就把行距放宽到上限，让段落大致撑满原来的高度。
    let spare = (bottom.min(u.rect.y1.max(top)) - top - need).max(0.0);
    let extra = if rows.len() > 1 { (spare / (rows.len() - 1) as f32).min((LEADING[0] * size - pitch).max(0.0)) } else { 0.0 };
    let mut placed = Vec::new();
    let mut y = top + 0.82 * size;
    for (n, row) in rows.iter().take(count).enumerate() {
        if n > 0 {
            y += pitch + extra;
        }
        let lift = (row.up - 0.82 * size).max(0.0) * 0.8;
        y += lift;
        let (left, right) = slots.at(n == 0, y - 0.82 * size, y + 0.2 * size);
        let slack = right - left - row.width;
        let whole = n + 1 < rows.len();
        let gaps = row.atoms.len().saturating_sub(1).max(1) as f32;
        let (mut x, stretch) = match u.align {
            Align::Center => {
                let mid = (u.rect.x0 + u.rect.x1) * 0.5;
                (mid - row.width * 0.5, 0.0)
            }
            Align::Justify if whole && slack < 2.5 * size => (left, slack / gaps),
            _ => (left, 0.0),
        };
        for (k, a) in atoms[row.atoms.clone()].iter().enumerate() {
            if k > 0 {
                x += a.gap + stretch;
            }
            for &(ink, target, at, width) in &a.items {
                placed.push(Placed { ink, target, at, x, baseline: y, width });
                x += width;
            }
        }
        y += (row.down - 0.3 * size).max(0.0) * 0.8;
    }
    if overflow {
        ellipsis(&mut placed, size);
    }
    Some(Set { placed, size, formula_scale: size / u.size, overflow })
}

/// 截断处换成省略号。
fn ellipsis(placed: &mut [Placed], size: f32) {
    if let Some(p) = placed.iter_mut().rev().find(|p| matches!(p.ink, Ink::Char(_, Face::Han))) {
        p.ink = Ink::Char('…', Face::Han);
        p.width = size;
    }
}

/// 单行标题和图注的可用宽度往往比原文长：把右边界放到同栏正文的右边界。
pub fn widen(units: &mut [Unit]) {
    let columns: Vec<Rect> = units.iter().filter(|u| u.lines.len() > 2 && u.kind == Kind::Body).map(|u| u.rect).collect();
    for u in units.iter_mut().filter(|u| u.lines.len() == 1 && u.align != Align::Center) {
        let r = u.rect;
        if let Some(right) = columns.iter().filter(|c| r.x0 >= c.x0 - 2.0 * u.size && r.x0 < c.x1).map(|c| c.x1).reduce(f32::max) {
            u.lines[0].rect.x1 = r.x1.max(right);
        }
    }
}

/// 公式在译文里的位置：从原位置平移到这里，并按比例缩放。
pub fn formula_at(f: &Formula, p: &Placed, scale: f32) -> kurbo::Affine {
    kurbo::Affine::translate((f64::from(p.x), f64::from(p.baseline))) * kurbo::Affine::scale(f64::from(scale)) * kurbo::Affine::translate((-f64::from(f.rect.x0), -f64::from(f.baseline)))
}
