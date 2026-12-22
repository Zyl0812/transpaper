//! 左右两栏之间的对应：句级查表（不联网），词级把模型给出的原文片段落回坐标。

use crate::compose::Composed;
use crate::segment::{Page, Sentence, extent};
use crate::typeset::{Ink, Placed};
use reader_core::{Point, Rect, TextPage};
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
        let near = |q: &&Placed| p.y >= q.baseline - 1.15 * size && p.y <= q.baseline + 0.5 * size;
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

/// 这句译文对应的原文，公式仍是占位符。
pub fn source_text(page: &Page, c: &Composed, s: Spot) -> String {
    let Some(b) = c.blocks.get(s.block) else { return String::new() };
    let u = &page.units[b.unit];
    b.targets.get(s.target).map(|t| t.from.iter().filter_map(|&k| u.sentences.get(k)).map(|x| x.text.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default()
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
        (i > 0 && letter(i - 1) && letter(i)).then(|| ((0..i).rev().take_while(|&k| letter(k)).last().unwrap_or(i), (i..).take_while(|&k| letter(k)).last().map_or(i, |k| k + 1)))
    };
    let (head, tail) = (around(sel.start), around(sel.end));
    let start = head.map_or(sel.start, |(s, e)| if sel.end <= e || (e - sel.start) * 2 >= e - s { s } else { e });
    let end = tail.map_or(sel.end, |(s, e)| if sel.start >= s || (sel.end - s) * 2 >= e - s { e } else { s });
    if (start..end).any(letter) { start..end } else { head.map_or(sel.start, |w| w.0)..tail.map_or(sel.end, |w| w.1) }
}
