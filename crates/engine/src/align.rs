//! 左右两栏之间的对应：句级查表（不联网），词级把模型给出的原文片段落回坐标。

use crate::compose::Composed;
use crate::segment::{Page, Sentence, extent};
use crate::typeset::{Ink, Placed};
use reader_core::{Point, Rect, TextLine, TextPage};
use std::ops::Range;

/// 一页里的一句译文。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    /// `Composed::blocks` 的下标。
    pub block: usize,
    /// 段内第几句译文。
    pub target: usize,
}

/// 右栏页面空间的一点落在哪句译文上。字与字、行与行之间的空隙归最近的字，移动时高亮不闪。
pub fn at(c: &Composed, p: Point) -> Option<Spot> {
    c.blocks.iter().enumerate().find_map(|(block, b)| {
        let size = b.set.size;
        let near = |q: &&Placed| p.y >= q.baseline - 1.2 * size && p.y <= q.baseline + 0.55 * size;
        let distance = |q: &Placed| (q.x - p.x).max(p.x - q.x - q.width).max(0.0) + 0.01 * (q.baseline - 0.35 * size - p.y).abs();
        let best = b.set.placed.iter().filter(near).min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        (distance(best) < 1.5 * size).then_some(Spot { block, target: best.target })
    })
}

/// 左栏页面空间的一点落在哪句译文的原文上。
pub fn at_source(page: &Page, c: &Composed, p: Point) -> Option<Spot> {
    let i = page.text.char_at(p)?;
    c.blocks.iter().enumerate().find_map(|(block, b)| {
        let s = page.units[b.unit].sentences.iter().position(|s| s.chars.binary_search(&i).is_ok())?;
        Some(Spot { block, target: b.targets.iter().position(|t| t.from.contains(&s))? })
    })
}

/// 同 `at_source`，但词与词、行与行之间的空隙归最近的字，移动时高亮不闪。
pub fn near_source(page: &Page, c: &Composed, p: Point) -> Option<Spot> {
    at_source(page, c, p).or_else(|| {
        let parts = c.blocks.iter().enumerate().flat_map(|(block, b)| {
            let u = &page.units[b.unit];
            b.targets.iter().enumerate().flat_map(move |(target, t)| t.from.iter().filter_map(|&k| u.sentences.get(k)).map(move |s| (Spot { block, target }, u.size, s)))
        });
        nearest(page, parts, p)
    })
}

/// 一点落在哪一句还没有译文的原文上：第几段、第几句。整页没译时 `c` 为空。
pub fn near_sentence(page: &Page, c: Option<&Composed>, p: Point) -> Option<(usize, usize)> {
    nearest(page, page.units.iter().enumerate().filter(|(i, _)| !translated(c, *i)).flat_map(|(i, u)| u.sentences.iter().enumerate().map(move |(k, s)| ((i, k), u.size, s))), p)
}

/// 一句原文的位置。
pub fn sentence_rects(page: &Page, (unit, sentence): (usize, usize)) -> Vec<Rect> {
    page.units.get(unit).and_then(|u| u.sentences.get(sentence)).map(|s| char_rects(page, &s.chars)).unwrap_or_default()
}

/// 这一段已经有译文。
pub fn translated(c: Option<&Composed>, unit: usize) -> bool {
    c.is_some_and(|c| c.blocks.iter().any(|b| b.unit == unit))
}

fn nearest<'a, K: Copy>(page: &Page, parts: impl Iterator<Item = (K, f32, &'a Sentence)>, p: Point) -> Option<K> {
    let mut best: Option<((bool, f32), K)> = None;
    for (key, size, s) in parts {
        let far = |&i: &usize| {
            let r = page.text.chars[i].quad.bbox();
            let (dx, dy) = ((r.x0 - p.x).max(p.x - r.x1).max(0.0), (r.y0 - p.y).max(p.y - r.y1).max(0.0));
            // 同一行的优先：词间的空隙不能归到上一行或下一行的句子。
            (dx < 1.5 * size && dy < 0.6 * size).then_some((dy > 0.0, dx + 4.0 * dy))
        };
        for d in s.chars.iter().filter_map(far) {
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, key));
            }
        }
    }
    best.map(|b| b.1)
}

/// 一句译文对应的原文在左栏的位置。
pub fn source_rects(page: &Page, c: &Composed, s: Spot) -> Vec<Rect> {
    let Some(b) = c.blocks.get(s.block) else { return Vec::new() };
    let u = &page.units[b.unit];
    let Some(t) = b.targets.get(s.target) else { return Vec::new() };
    t.from.iter().filter_map(|&k| u.sentences.get(k)).flat_map(|x| char_rects(page, &x.chars)).collect()
}

/// 一句译文在右栏的位置。
pub fn target_rects(c: &Composed, s: Spot) -> Vec<Rect> {
    let Some(b) = c.blocks.get(s.block) else { return Vec::new() };
    rows(b.set.placed.iter().filter(|p| p.target == s.target), b.set.size)
}

fn rows<'a>(placed: impl Iterator<Item = &'a Placed>, size: f32) -> Vec<Rect> {
    let mut out: Vec<(f32, Rect)> = Vec::new();
    for p in placed {
        let r = Rect::new(p.x, p.baseline - 0.92 * size, p.x + p.width, p.baseline + 0.24 * size);
        match out.last_mut() {
            Some((y, o)) if (*y - p.baseline).abs() < 0.1 && p.x >= o.x0 => *o = o.union(&r),
            _ => out.push((p.baseline, r)),
        }
    }
    out.into_iter().map(|o| o.1).collect()
}

/// 字符下标（升序）合成一段段连续范围，再取各行的矩形。
fn char_rects(page: &Page, chars: &[usize]) -> Vec<Rect> {
    // 根号的字框高出所在行，会把高亮画到上一行去，单独按实际墨迹算。
    let (radicals, chars): (Vec<usize>, Vec<usize>) = chars.iter().partition(|&&i| page.text.chars[i].c == '√');
    let mut out: Vec<Rect> = radicals.iter().map(|&i| extent(&page.text, i)).collect();
    let mut i = 0;
    while i < chars.len() {
        let start = chars[i];
        let mut end = start + 1;
        i += 1;
        // 跳过的空格（行末、词间补出的）不打断一段。
        while i < chars.len() && (end..chars[i]).all(|k| page.text.chars[k].c.is_whitespace()) {
            end = chars[i] + 1;
            i += 1;
        }
        out.extend(page.text.range_rects(start..end));
    }
    out
}

/// 右栏选区覆盖的内容：所在的句子，以及选中的译文文字。跨句时取选中最多的那句。
pub fn picked(c: &Composed, rects: &[Rect]) -> Option<(Spot, String)> {
    let mut best: Option<(usize, Spot, String)> = None;
    for (block, b) in c.blocks.iter().enumerate() {
        for target in 0..b.targets.len() {
            let mut text = String::new();
            let mut n = 0;
            for p in b.set.placed.iter().filter(|p| p.target == target) {
                let mid = Point { x: p.x + p.width * 0.5, y: p.baseline - 0.3 * b.set.size };
                if !rects.iter().any(|r| r.contains(mid)) {
                    continue;
                }
                n += 1;
                match p.ink {
                    Ink::Char(ch, _) => text.push(ch),
                    Ink::Formula(k) => text.push_str(&format!("{{v{}}}", k + 1)),
                }
            }
            if n > 0 && best.as_ref().is_none_or(|b| n > b.0) {
                best = Some((n, Spot { block, target }, text.trim().to_string()));
            }
        }
    }
    best.map(|(_, s, t)| (s, t))
}

/// 模型给出的原文片段在这几句里的位置；大小写、空白、连字符不同也认。找不到返回空。
pub fn phrase_rects(page: &Page, c: &Composed, s: Spot, phrase: &str) -> Vec<Rect> {
    let Some(b) = c.blocks.get(s.block) else { return Vec::new() };
    let Some(t) = b.targets.get(s.target) else { return Vec::new() };
    let u = &page.units[b.unit];
    t.from.iter().filter_map(|&k| u.sentences.get(k)).find_map(|x| find(x, phrase)).map(|chars| char_rects(page, &chars)).unwrap_or_default()
}

/// 左栏的矩形盖住了哪些句子。批注存的是矩形，靠它在右栏找到对应的译文。
pub fn spots(page: &Page, c: &Composed, rects: &[Rect]) -> Vec<Spot> {
    let inside = |i: &usize| rects.iter().any(|r| r.contains(page.text.chars[*i].quad.bbox().center()));
    let mut out = Vec::new();
    for (block, b) in c.blocks.iter().enumerate() {
        let u = &page.units[b.unit];
        for (target, t) in b.targets.iter().enumerate() {
            if t.from.iter().filter_map(|&k| u.sentences.get(k)).any(|s| s.chars.iter().any(inside)) {
                out.push(Spot { block, target });
            }
        }
    }
    out
}

/// 右栏的矩形盖住了哪些译文。
pub fn covered(c: &Composed, rects: &[Rect]) -> Vec<Spot> {
    let mut out = Vec::new();
    for (block, b) in c.blocks.iter().enumerate() {
        let inside = |p: &&Placed| rects.iter().any(|r| r.contains(Point { x: p.x + p.width * 0.5, y: p.baseline - 0.3 * b.set.size }));
        for p in b.set.placed.iter().filter(inside) {
            let spot = Spot { block, target: p.target };
            if !out.contains(&spot) {
                out.push(spot);
            }
        }
    }
    out
}

/// 拖选到 `p` 时光标在第几行、第几个字。`from` 是上一刻所在的行，松手前留在它那一栏，直到指针真的碰到别栏的字。
///
/// 内核的 `caret_at` 只认与指针一样高的行：指针经过两行之间的缝隙时，会跳到隔壁栏或页边竖排的
/// arXiv 编号上，选区忽然变成大半页。
pub fn drag_to(tp: &TextPage, p: Point, from: Option<usize>) -> Option<(usize, usize)> {
    let off = |a: f32, b: f32, v: f32| (a - v).max(v - b).max(0.0);
    let dx = |l: &TextLine| off(l.bbox.x0, l.bbox.x1, p.x);
    let dy = |l: &TextLine| off(l.bbox.y0, l.bbox.y1, p.y);
    let stacked = |a: &TextLine, b: &TextLine| a.bbox.x0 < b.bbox.x1 && b.bbox.x0 < a.bbox.x1;
    let upright = |l: &TextLine| l.chars.len() > 3 && l.bbox.height() > 3.0 * l.bbox.width();
    let home = from.and_then(|i| tp.lines.get(i));
    // 竖排的行只有从它上面开始拖才算。
    let lines = || tp.lines.iter().enumerate().filter(|(_, l)| !upright(l) || home.map_or(l.bbox.contains(p), upright));
    // 行上下的缝隙也算这一行的。
    let level = || lines().filter(|(_, l)| dy(l) <= 0.4 * l.bbox.height().min(14.0));
    let beside = level().min_by(|a, b| dx(a.1).total_cmp(&dx(b.1))).map(|x| x.1).filter(|l| dx(l) == 0.0 || home.is_none_or(|h| stacked(h, l)));
    let (i, line) = match beside {
        // 同一栏里取最近的一行：拖过短行的末尾仍在这一行。
        Some(c) => {
            let far = |l: &TextLine| (dy(l), dx(l), (p.y - l.bbox.center().y).abs());
            level().filter(|(_, l)| stacked(c, l)).min_by(|a, b| far(a.1).partial_cmp(&far(b.1)).unwrap_or(std::cmp::Ordering::Equal))
        }
        // 插图、段间的空白，或者只有别栏的字和指针一样高。
        None => {
            let far = |l: &TextLine| dy(l) + 4.0 * dx(l);
            lines().filter(|(_, l)| dx(l) == 0.0 || home.is_none_or(|h| stacked(h, l))).min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
        }
    }?;
    let b = line.bbox;
    Some((i, tp.caret_at(Point { x: p.x.clamp(b.x0, b.x1), y: b.center().y })))
}

/// 把分行的文字接成一段：断开的英文词去掉连字符，中文之间不留空格。
pub fn flowing(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let wide = |c: char| c >= '\u{2e80}';
        match (out.chars().last(), line.chars().next()) {
            (Some('-'), Some(c)) if c.is_lowercase() => drop(out.pop()),
            (Some(a), Some(b)) if !(wide(a) && wide(b)) => out.push(' '),
            _ => {}
        }
        out.push_str(line);
    }
    out
}

/// 一句的原文和译文，公式占位换成公式里的字符，给人读、给导出用。
pub fn plain(page: &Page, c: &Composed, s: Spot) -> (String, String) {
    let Some(b) = c.blocks.get(s.block) else { return Default::default() };
    let u = &page.units[b.unit];
    (page.readable(u, &source_text(page, c, s)), b.targets.get(s.target).map(|t| page.readable(u, &t.text)).unwrap_or_default())
}

/// 在这一页里找一个词或短语所在的句子；第二项表示找到的是英文。英文优先。
pub fn mention(page: &Page, c: &Composed, phrase: &str) -> Option<(Spot, bool)> {
    let all = || c.blocks.iter().enumerate().flat_map(|(block, b)| (0..b.targets.len()).map(move |target| Spot { block, target }));
    let left = all().find(|s| !phrase_rects(page, c, *s, phrase).is_empty()).map(|s| (s, true));
    left.or_else(|| all().find(|s| !target_phrase_rects(c, *s, phrase).is_empty()).map(|s| (s, false)))
}

/// 一段英文在这一页的位置（下标范围）。只比字母和数字，换行、断词、标点不同也认；可以跨句。
pub fn quoted(tp: &TextPage, quote: &str) -> Option<Range<usize>> {
    let hay: Vec<(char, usize)> = tp.chars.iter().enumerate().filter(|(_, c)| c.c.is_alphanumeric()).flat_map(|(i, c)| c.c.to_lowercase().map(move |l| (l, i))).collect();
    let needle: Vec<char> = quote.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return None;
    }
    let letter = |i: usize| tp.chars.get(i).is_some_and(|c| c.c.is_alphanumeric());
    // 词在这里断开：行首行尾，或者有一边不是字母数字。
    let edge = |i: usize| same_line(tp, i).is_none() || !letter(i - 1) || !letter(i);
    let hits = || hay.windows(needle.len()).filter(|w| w.iter().zip(&needle).all(|(a, b)| a.0 == *b)).map(|w| w[0].1..w[needle.len() - 1].1 + 1);
    // 优先整词。
    hits().find(|r| edge(r.start) && edge(r.end)).or_else(|| hits().next())
}

/// 这句译文对应的原文，公式仍是占位符。
pub fn source_text(page: &Page, c: &Composed, s: Spot) -> String {
    let Some(b) = c.blocks.get(s.block) else { return String::new() };
    let u = &page.units[b.unit];
    b.targets.get(s.target).map(|t| t.from.iter().filter_map(|&k| u.sentences.get(k)).map(|x| x.text.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

/// 左栏的矩形所在的原文，用在没有译文的地方：正文取整句，表格、参考文献这类不切句的地方取整行。
pub fn sentences(tp: &TextPage, page: Option<&Page>, rects: &[Rect]) -> String {
    let inside = |i: &usize| tp.chars.get(*i).is_some_and(|c| !c.c.is_whitespace() && rects.iter().any(|r| r.contains(c.quad.bbox().center())));
    let found: Vec<String> = page
        .into_iter()
        .flat_map(|p| p.units.iter().flat_map(move |u| u.sentences.iter().map(move |s| (p, u, s))))
        .filter(|(_, _, s)| s.chars.iter().any(inside))
        .map(|(p, u, s)| p.readable(u, &s.text))
        .collect();
    if !found.is_empty() {
        return found.join(" ");
    }
    flowing(&tp.lines.iter().filter(|l| l.chars.clone().any(|i| inside(&i))).map(|l| tp.text_range(l.chars.clone())).collect::<Vec<_>>().join("\n"))
}

/// 模型给出的译文片段在右栏的位置（在左栏划词时用）。
pub fn target_phrase_rects(c: &Composed, s: Spot, phrase: &str) -> Vec<Rect> {
    let Some(b) = c.blocks.get(s.block) else { return Vec::new() };
    let placed: Vec<(&Placed, char)> = b
        .set
        .placed
        .iter()
        .filter(|p| p.target == s.target)
        .filter_map(|p| if let Ink::Char(c, _) = p.ink { Some((p, c)) } else { None })
        .filter(|(_, c)| c.is_alphanumeric())
        .collect();
    let needle: Vec<char> = phrase.chars().filter(|c| c.is_alphanumeric()).collect();
    if needle.is_empty() || needle.len() > placed.len() {
        return Vec::new();
    }
    let hit = placed.windows(needle.len()).position(|w| w.iter().zip(&needle).all(|(a, b)| a.1.eq_ignore_ascii_case(b)));
    hit.map(|i| rows(placed[i..i + needle.len()].iter().map(|p| p.0), b.set.size)).unwrap_or_default()
}

fn find(s: &Sentence, phrase: &str) -> Option<Vec<usize>> {
    // 只比较字母数字，记下每个字母数字在句中的位置。
    let hay: Vec<(char, usize)> = s.text.chars().enumerate().filter(|(_, c)| c.is_alphanumeric()).flat_map(|(i, c)| c.to_lowercase().map(move |c| (c, i))).collect();
    let needle: Vec<char> = phrase.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let text: Vec<char> = s.text.chars().collect();
    let whole = |a: usize, b: usize| (a == 0 || !text[a - 1].is_alphanumeric()) && text.get(b + 1).is_none_or(|c| !c.is_alphanumeric());
    let hits = |i: &usize| hay[*i..*i + needle.len()].iter().map(|h| h.0).eq(needle.iter().copied());
    // 优先整词匹配，避免 “net” 落在 “network” 里。
    let mut found = (0..=hay.len() - needle.len()).filter(hits);
    let first = found.next()?;
    let best = std::iter::once(first).chain(found).find(|&i| whole(hay[i].1, hay[i + needle.len() - 1].1)).unwrap_or(first);
    let (a, b) = (hay[best].1, hay[best + needle.len() - 1].1);
    Some(s.map[a..=b].iter().filter_map(|m| *m).collect())
}

/// 把英文选区补齐到整词：拖动时差一两个字母是常事，半个词查不出释义。
/// 两头的词选中过半才补全，只蹭到一点的去掉；整个选区都在一个词里时总是补全。
pub fn whole_words(tp: &TextPage, sel: Range<usize>) -> Range<usize> {
    let letter = |i: usize| tp.chars.get(i).is_some_and(|c| c.c.is_alphanumeric());
    let around = |i: usize| {
        let row = same_line(tp, i)?;
        (letter(i - 1) && letter(i)).then(|| {
            let start = (row.start..i).rev().take_while(|&k| letter(k)).last().unwrap_or(i);
            (start, (i..row.end).take_while(|&k| letter(k)).last().map_or(i, |k| k + 1))
        })
    };
    let (head, tail) = (around(sel.start), around(sel.end));
    let start = head.map_or(sel.start, |(s, e)| if sel.end <= e || (e - sel.start) * 2 >= e - s { s } else { e });
    let end = tail.map_or(sel.end, |(s, e)| if sel.start >= s || (sel.end - s) * 2 >= e - s { e } else { s });
    if (start..end).any(letter) { start..end } else { head.map_or(sel.start, |w| w.0)..tail.map_or(sel.end, |w| w.1) }
}

/// 双击选中的“词”以空白为界，会连着标点：去掉两头的标点和括号。“f(x)” 这样成对的括号留着；
/// 全是标点时原样返回。
pub fn bare_word(tp: &TextPage, sel: Range<usize>) -> Range<usize> {
    let at = |i: usize| tp.chars.get(i).map_or(' ', |c| c.c);
    let (mut start, mut end) = (sel.start, sel.end);
    while start < end && matches!(at(start), '(' | '[' | '{' | '"' | '\'' | '“' | '‘' | '（' | '《' | '「' | '【') {
        start += 1;
    }
    while start < end {
        let opened = |c: char| (start..end).any(|i| at(i) == c);
        let extra = match at(end - 1) {
            ')' => !opened('('),
            ']' => !opened('['),
            '}' => !opened('{'),
            '）' => !opened('（'),
            c => matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | '"' | '\'' | '”' | '’' | '*' | '†' | '‡' | '，' | '。' | '；' | '：' | '！' | '？' | '、' | '》' | '」' | '】'),
        };
        if !extra {
            break;
        }
        end -= 1;
    }
    if start < end { start..end } else { sel }
}

/// `i` 前后两个字符同在一行时，返回那一行。行与行之间没有分隔字符，不查就会把上一行末尾和下一行开头
/// 当成一个词。
fn same_line(tp: &TextPage, i: usize) -> Option<Range<usize>> {
    let row = i.checked_sub(1).and_then(|p| tp.lines.iter().find(|l| l.chars.contains(&p)))?.chars.clone();
    row.contains(&i).then_some(row)
}
