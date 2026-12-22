//! 把一段译文排回原段落的位置：中文断行规则、行内公式、两端对齐，放不下时逐级让步。
//!
//! 让步的顺序：先压行距，再借段落下方的空白，再缩字号（不低于原字号的 `MIN_SCALE`），
//! 仍放不下就截断并标记 `overflow`，由界面悬停展开全文。任何情况下都不会压到下一个块。
//!
//! 一段原文可能从左栏底接到右栏顶（`Region`），译文按同样的顺序流过这些区域，翻译时仍是完整
//! 的一段。

use crate::segment::{Align, Formula, Kind, Line, Unit};
use reader_core::Rect;
use reader_ops::edit::{FontSpec, StandardFont, measure_text};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

/// 字号最多缩到原来的几成；再小就读不清了，改用悬停展开。
const MIN_SCALE: f32 = 0.72;
/// 行距（相对字号）的上限和下限。中文没有升降部，行距要比英文松才不显得挤。
const LEADING: (f32, f32) = (1.7, 1.2);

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
    /// 前两种都没有的（带附加符号的人名、数学符号、希腊字母），见 `spare_font`。
    Spare,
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
    /// 与前一个单元本是一个词（网址、连字符处断开的），两端对齐时不能拉开。
    tight: bool,
    /// 在基线上方、下方伸出多少（公式可能高过文字）。
    up: f32,
    down: f32,
}

/// 这句译文要不要粗体：整段粗，或它对应的原句是段首的粗体小标题。
pub fn is_bold(u: &Unit, t: &Target) -> bool {
    u.bold || (!t.from.is_empty() && t.from.iter().all(|&k| u.sentences.get(k).is_some_and(|s| s.bold)))
}

pub fn latin_font(serif: bool, bold: bool) -> StandardFont {
    match (serif, bold) {
        (true, false) => StandardFont::TimesRoman,
        (true, true) => StandardFont::TimesBold,
        (false, false) => StandardFont::Helvetica,
        (false, true) => StandardFont::HelveticaBold,
    }
}

/// 备用字体：先用和正文同一风格的系统字体；它也没有的字，内核会接着在系统里找任何一款有的。
/// 用到的字形嵌进页面，所以不会再有方框。
pub fn spare_font(serif: bool, bold: bool) -> FontSpec {
    static FONTS: [OnceLock<FontSpec>; 4] = [const { OnceLock::new() }; 4];
    let load = || {
        let name = if serif { "Times New Roman" } else { "Arial" };
        match reader_core::fonts::family(name, bold, false) {
            Some((data, index)) => FontSpec::Embedded { bytes: Arc::new((*data).as_ref().to_vec()), index, name: Some(name.into()) },
            None => FontSpec::Standard(latin_font(serif, bold)),
        }
    };
    FONTS[usize::from(serif) * 2 + usize::from(bold)].get_or_init(load).clone()
}

/// 一个非中文字符的宽度（1 em 为 1）。排版会反复问同样的字，查一次记一次。
fn width(serif: bool, bold: bool, c: char) -> f32 {
    static SEEN: Mutex<BTreeMap<(bool, bool, char), f32>> = Mutex::new(BTreeMap::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let measure = || {
        let font = if face(c) == Face::Spare { spare_font(serif, bold) } else { FontSpec::Standard(latin_font(serif, bold)) };
        measure_text(&font, c.encode_utf8(&mut [0; 4]), 1.0).map_or(0.5, |w| w as f32)
    };
    *seen.entry((serif, bold, c)).or_insert_with(measure)
}

/// 中文字体只管汉字、假名、全角标点；它没有的字符会画成方框，所以其余的都走备用字体。
fn face(c: char) -> Face {
    match c {
        ' '..='~' | '\u{a1}'..='\u{ff}' if !matches!(c, '·' | '§' | '¨') => Face::Latin,
        // 弯引号在中文字体里挤在格子一边，占满一格会离文字很远；用西文字体的窄引号。
        '‘' | '’' | '“' | '”' => Face::Latin,
        'Œ' | 'œ' | 'Š' | 'š' | 'Ž' | 'ž' | 'Ÿ' | 'ƒ' | '™' | '•' | '–' => Face::Latin,
        '·' | '§' | '¨' | '—' | '…' => Face::Han,
        '\u{3000}'..='\u{33ff}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}' | '\u{ff00}'..='\u{ffef}' => Face::Han,
        _ => Face::Spare,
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
            '\u{2010}' | '\u{2011}' => out.push('-'),
            '／' => out.push('/'),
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
    let scale = size / u.size;
    let mut out: Vec<Atom> = Vec::new();
    let mut prev: Option<char> = None;
    for (t, target) in targets.iter().enumerate() {
        let chars: Vec<char> = tidy(&target.text).chars().collect();
        let bold = is_bold(u, target);
        // 模型在中西文之间留了空格（“1. 引言”“网络 [41] 深”）：照留一点间隙。
        let mut spaced = false;
        let mut i = 0;
        while i < chars.len() {
            if let Some((k, len)) = placeholder(&chars[i..])
                && let Some(f) = u.formulas.get(k)
            {
                let w = f.rect.width() * scale;
                let gap = if prev.is_some_and(|c| !c.is_whitespace() && !no_line_end(c)) { 0.12 * size } else { 0.0 };
                out.push(Atom {
                    items: vec![(Ink::Formula(k), t, i, w)],
                    width: w,
                    break_before: prev.is_none_or(|c| !no_line_end(c)),
                    space: false,
                    gap,
                    tight: false,
                    up: (f.baseline - f.rect.y0) * scale,
                    down: (f.rect.y1 - f.baseline) * scale,
                });
                prev = Some('x');
                spaced = false;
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
                    out.push(Atom { items: vec![(Ink::Char(' ', Face::Latin), t, i, w)], width: w, break_before: true, space: true, gap: 0.0, tight: false, up: 0.0, down: 0.0 });
                    prev = Some(' ');
                }
                spaced = true;
                i += 1;
                continue;
            }
            let f = face(c);
            // 一个西文词是一个单元，在连字符后可断；中文每字一个单元。
            let mut end = i + 1;
            if f != Face::Han {
                while end < chars.len()
                    && chars[end] != ' '
                    && face(chars[end]) != Face::Han
                    && placeholder(&chars[end..]).is_none()
                    && !(matches!(chars[end - 1], '-' | '/' | '–') && end - i > 2)
                    && end - i < 40
                {
                    end += 1;
                }
            }
            let items: Vec<(Ink, usize, usize, f32)> = (i..end)
                .map(|k| {
                    let (c, f) = (chars[k], face(chars[k]));
                    let w = if f == Face::Han { size } else { width(u.serif, bold, c) * size };
                    (Ink::Char(c, f), t, k, w)
                })
                .collect();
            let break_before = match prev {
                None => false,
                Some(p) => !no_line_start(c) && !no_line_end(p) && (f == Face::Han || face(p) == Face::Han || p == ' ' || matches!(p, '-' | '/' | '–')),
            };
            // 中文和西文字母、数字之间留五分之一空；中文标点旁边、斜杠和引号旁边不留。
            let mixed = prev.is_some_and(|p| {
                let (han, latin) = if f == Face::Han { (c, p) } else { (p, c) };
                p != ' '
                    && face(han) == Face::Han
                    && face(latin) != Face::Han
                    && !punct(han)
                    && (latin.is_alphanumeric() || latin == '%' || (spaced && !matches!(latin, '“' | '”' | '‘' | '’')))
            });
            let tight = f != Face::Han && prev.is_some_and(|p| p != ' ' && face(p) != Face::Han);
            spaced = false;
            out.push(Atom {
                width: items.iter().map(|i| i.3).sum(),
                items,
                break_before,
                space: false,
                gap: if mixed { 0.2 * size } else { 0.0 },
                tight,
                up: 0.8 * size,
                down: 0.2 * size,
            });
            prev = Some(chars[end - 1]);
            i = end;
        }
    }
    out
}

fn punct(c: char) -> bool {
    no_line_start(c) || no_line_end(c)
}

/// 段落占的一块地方：同一栏里从上到下的若干原文行。
struct Region<'a> {
    lines: &'a [Line],
    left: f32,
    right: f32,
    indent: f32,
    /// 首行顶到区域底的高度；末行之后留一份行距，段间与段内因此疏密一致。
    height: f32,
    /// 最后一个区域还可以借用的高度（到下一个块为止）。
    spare: f32,
}

fn regions(u: &Unit) -> Vec<Region<'_>> {
    // 往回跳（换栏）的地方断开。
    let cuts: Vec<usize> = (1..u.lines.len()).filter(|&i| u.lines[i].baseline < u.lines[i - 1].baseline - u.size).collect();
    let mut out = Vec::new();
    let mut start = 0;
    for end in cuts.into_iter().chain([u.lines.len()]) {
        let lines = &u.lines[start..end];
        let indent = if start == 0 { u.indent } else { 0.0 };
        let right = lines.iter().map(|l| l.rect.x1).fold(f32::MIN, f32::max);
        let left = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| *i > 0 || indent == 0.0 || lines.len() == 1)
            .map(|(i, l)| l.rect.x0 - if i == 0 { indent } else { 0.0 })
            .fold(f32::INFINITY, f32::min);
        let (a, b) = (lines[0].baseline, lines[lines.len() - 1].baseline);
        let step = if lines.len() > 1 { ((b - a) / (lines.len() - 1) as f32).min(1.6 * u.size) } else { 1.2 * u.size };
        out.push(Region { lines, left, right, indent, height: b - a + step, spare: 0.0 });
        start = end;
    }
    // 只剩首行时栏宽看不出来，借用别的区域的。
    let widest = out.iter().map(|r| r.right - r.left).fold(0.0, f32::max);
    if out.len() > 1 {
        out.iter_mut().filter(|r| r.lines.len() == 1).for_each(|r| r.right = r.right.max(r.left + widest));
    }
    if let Some(last) = out.last_mut() {
        // 离下一个块至少留四分之一字高。
        let top = last.lines[0].baseline - 0.82 * u.size;
        last.spare = (u.floor - 0.25 * u.size - top - last.height).max(0.0);
    }
    out
}

impl Region<'_> {
    /// 顶在 `y0`、底在 `y1` 的一行可用的左右边界。原文若连续两行以上都让开了同一侧（绕排的
    /// 插图），就跟着让。
    fn at(&self, first: bool, y0: f32, y1: f32) -> (f32, f32) {
        let (mut left, mut right) = (self.left, self.right);
        let step = 1.5 * (y1 - y0);
        for i in (0..self.lines.len()).filter(|&i| self.lines[i].rect.y0 < y1 && self.lines[i].rect.y1 > y0) {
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

/// 从 `start` 起断出一行，宽不超过 `max`；返回这一行和下一行的起点。
fn row(atoms: &[Atom], mut start: usize, max: f32) -> Option<(Row, usize)> {
    while atoms.get(start).is_some_and(|a| a.space) {
        start += 1;
    }
    if start >= atoms.len() {
        return None;
    }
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
    let used = &atoms[start..last];
    Some((Row { atoms: start..last, width, up: used.iter().map(|a| a.up).fold(0.0, f32::max), down: used.iter().map(|a| a.down).fold(0.0, f32::max) }, end))
}

pub fn set(u: &Unit, targets: &[Target]) -> Set {
    let regions = regions(u);
    let mut scale = 1.0f32;
    loop {
        let size = u.size * scale;
        let atoms = atoms(u, targets, size);
        // 从最松的行距往下试；都放不下再借下方空白，还不行就缩小字号。
        let steps = 12;
        let leading = |k: usize| LEADING.0 + (LEADING.1 - LEADING.0) * k as f32 / steps as f32;
        let fits = (0..=steps)
            .find_map(|k| place(u, &regions, &atoms, size, leading(k), false, false))
            .or_else(|| (steps / 2..=steps).find_map(|k| place(u, &regions, &atoms, size, leading(k), true, false)));
        if let Some(set) = fits {
            return set;
        }
        if scale <= MIN_SCALE + 1e-3 {
            return place(u, &regions, &atoms, size, LEADING.1, true, true).expect("允许截断时必有结果");
        }
        scale = (scale - 0.04).max(MIN_SCALE);
    }
}

/// 按给定行距排一遍；放不下返回 `None`，除非允许截断（`cut`）。
fn place(u: &Unit, regions: &[Region<'_>], atoms: &[Atom], size: f32, leading: f32, borrow: bool, cut: bool) -> Option<Set> {
    let pitch = leading * size;
    let mut placed = Vec::new();
    let (mut at, mut region, mut n, mut overflow) = (0, 0, 0, false);
    // 当前区域里已经用掉的高度，和这个区域排了几行。
    let (mut used, mut count) = (0.0, 0);
    while at < atoms.len() {
        let r = &regions[region];
        let top = r.lines[0].baseline - 0.82 * u.size + used;
        let (left, right) = r.at(n == 0, top, top + size);
        let Some((line, next)) = row(atoms, at, right - left) else { break };
        // 高到行距容不下的公式把所在行撑开。
        let lift = (line.up - (pitch - 0.25 * size)).max(0.0);
        let need = pitch + lift + (line.down - 0.35 * size).max(0.0);
        let room = r.height + if borrow { r.spare } else { 0.0 };
        // 单行标题按原文的行高算总差一点，给首行留余地。
        if used + need > room + if count == 0 { pitch } else { 0.12 * size } {
            if region + 1 < regions.len() {
                (region, used, count) = (region + 1, 0.0, 0);
                continue;
            }
            if !cut {
                return None;
            }
            overflow = true;
            break;
        }
        let y = r.lines[0].baseline + used + lift - 0.82 * (u.size - size);
        let slack = right - left - line.width;
        let whole = next < atoms.len();
        let gaps = atoms[line.atoms.clone()].iter().skip(1).filter(|a| !a.tight).count().max(1) as f32;
        let (mut x, stretch) = match u.align {
            Align::Center => ((u.rect.x0 + u.rect.x1 - line.width) * 0.5, 0.0),
            Align::Justify if whole && slack < 0.3 * size * gaps => (left, slack / gaps),
            _ => (left, 0.0),
        };
        for (k, a) in atoms[line.atoms.clone()].iter().enumerate() {
            if k > 0 {
                x += a.gap + if a.tight { 0.0 } else { stretch };
            }
            for &(ink, target, at, width) in &a.items {
                placed.push(Placed { ink, target, at, x, baseline: y, width });
                x += width;
            }
        }
        used += need;
        count += 1;
        n += 1;
        at = next;
    }
    if overflow {
        ellipsis(&mut placed, size);
    }
    Some(Set { placed, size, formula_scale: size / u.size, overflow })
}

/// 截断处换成省略号：从末尾去掉几个字，腾出一个字宽。
fn ellipsis(placed: &mut Vec<Placed>, size: f32) {
    let end = placed.last().map_or(0.0, |p| p.x + p.width);
    while let Some(p) = placed.pop() {
        if end - p.x >= 0.99 * size || placed.last().is_none_or(|q| q.baseline != p.baseline) {
            placed.push(Placed { ink: Ink::Char('…', Face::Han), width: size, ..p });
            return;
        }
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
    kurbo::Affine::translate((f64::from(p.x), f64::from(p.baseline)))
        * kurbo::Affine::scale(f64::from(scale))
        * kurbo::Affine::translate((-f64::from(f.rect.x0), -f64::from(f.baseline)))
}
