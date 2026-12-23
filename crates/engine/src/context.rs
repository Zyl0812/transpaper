//! 每个请求附带的背景：论文的标题和摘要、紧挨在前面的原文，以及跨页断开的句子缺的那一半。

use crate::segment::{Kind, Page, Unit};
use crate::translate::Context;
use std::ops::Range;

/// 摘要最多带多少字符：每个请求都要带一遍。
const SUMMARY: usize = 1200;

/// 首页上的标题和摘要；不是论文时可能都没有。
#[derive(Default)]
pub struct Background {
    pub title: String,
    summary: String,
    /// 摘要在首页的哪几段。
    units: Range<usize>,
}

impl Background {
    pub fn new(first: &Page) -> Background {
        let named = |u: &Unit| u.source().trim_start().get(..8).is_some_and(|w| w.eq_ignore_ascii_case("abstract"));
        let at = first.units.iter().position(named);
        let title = title(first, &first.units[..at.unwrap_or(first.units.len())]);
        let units = at.map_or(0..0, |at| {
            // “Abstract” 单独成行时摘要从下一段开始，否则就在这一段里。
            let from = if first.units[at].source().split_whitespace().count() > 1 { at } else { at + 1 };
            let len = first.units[from..].iter().take_while(|u| u.kind == Kind::Body).count();
            from..from + len
        });
        let mut summary = String::new();
        for s in first.units[units.clone()].iter().flat_map(|u| u.sentences.iter().map(|s| first.readable(u, &s.text))) {
            if summary.len() + s.len() > SUMMARY {
                break;
            }
            summary.push_str(&s);
            summary.push(' ');
        }
        Background { title, summary: summary.trim_end().into(), units }
    }

    fn text(&self, page: usize, batch: &[usize]) -> String {
        let mut out = String::new();
        if !self.title.is_empty() {
            out.push_str(&format!("标题：{}\n", self.title));
        }
        // 正在译的就是摘要时不必再带。
        if !self.summary.is_empty() && !(page == 0 && batch.iter().any(|i| self.units.contains(i))) {
            out.push_str(&format!("摘要：{}\n", self.summary));
        }
        out
    }
}

/// 字号最大的标题；长标题有时每行各成一段，把紧挨着的同字号的行接起来。
fn title(p: &Page, units: &[Unit]) -> String {
    let heading = |u: &Unit| u.kind == Kind::Heading;
    let Some(at) = (0..units.len()).filter(|&i| heading(&units[i])).reduce(|a, i| if units[i].size > units[a].size + 0.3 { i } else { a }) else { return String::new() };
    let mut out = p.readable(&units[at], &units[at].source());
    for pair in units[at..].windows(2) {
        let (up, u) = (&pair[0], &pair[1]);
        if !heading(u) || (u.size - up.size).abs() > 0.3 || !(-0.5 * u.size..0.8 * u.size).contains(&(u.rect.y0 - up.rect.y1)) {
            break;
        }
        // 行尾的连字符是断词。
        if out.ends_with('-') {
            out.pop();
        } else {
            out.push(' ');
        }
        out.push_str(&p.readable(u, &u.source()));
    }
    out
}

/// 一页与前后两页的衔接。
#[derive(Default)]
pub struct Edges {
    /// 上一页正文的结尾。
    above: String,
    /// 本页哪一段接着上一页没写完的句子，以及那前半句。
    head: Option<(usize, String)>,
    /// 本页哪一段的末句没写完，以及下一页的后半句。
    tail: Option<(usize, String)>,
}

impl Edges {
    pub fn new(prev: Option<&Page>, page: &Page, next: Option<&Page>) -> Edges {
        let mut e = Edges::default();
        if let Some((p, last)) = prev.and_then(|p| Some((p, last(p)?))) {
            let u = &p.units[last];
            let mut said: Vec<String> = u.sentences.iter().rev().take(2).map(|s| p.readable(u, &s.text)).collect();
            if let Some(first) = first(page).filter(|_| open(u)) {
                e.head = Some((first, said.remove(0)));
            }
            said.reverse();
            e.above = said.join(" ");
        }
        if let Some(last) = last(page).filter(|&i| open(&page.units[i]))
            && let Some((n, first)) = next.and_then(|n| Some((n, first(n)?)))
            && let Some(s) = n.units[first].sentences.first()
        {
            e.tail = Some((last, n.readable(&n.units[first], &s.text)));
        }
        e
    }

    /// 这一段的末句是不是断在页尾。
    pub fn cut_off(&self, unit: usize) -> bool {
        self.tail.as_ref().is_some_and(|t| t.0 == unit)
    }
}

/// 页尾的正文段，跳过脚注和图表标题。
fn last(p: &Page) -> Option<usize> {
    p.units.iter().rposition(|u| matches!(u.kind, Kind::Body | Kind::Item))
}

/// 页首接着上一页的正文段；先遇到标题说明上一页的话已经说完了。
fn first(p: &Page) -> Option<usize> {
    let i = p.units.iter().position(|u| !matches!(u.kind, Kind::Caption | Kind::Footnote))?;
    (p.units[i].kind != Kind::Heading).then_some(i)
}

/// 末句没有句末标点。
fn open(u: &Unit) -> bool {
    u.sentences.last().is_some_and(|s| !s.text.trim_end().trim_end_matches(['"', '\'', '”', '’', ')', ']']).ends_with(['.', '?', '!', ':', ';']))
}

/// 一批段落（`page.units` 的下标）的请求要带的背景。
pub fn of(background: &Background, edges: &Edges, page: &Page, batch: &[usize]) -> Context {
    let above = match batch[0].checked_sub(1).map(|i| &page.units[i]) {
        Some(u) => u.sentences.last().map(|s| page.readable(u, &s.text)).unwrap_or_default(),
        None => edges.above.clone(),
    };
    let number = |unit: usize| batch.iter().position(|&i| i == unit).map(|n| n + 1);
    let mut notes = Vec::new();
    if let Some((unit, half)) = &edges.head
        && let Some(n) = number(*unit)
    {
        notes.push(format!("第 {n} 段的第 1 句被分页断开，前半句在上一页：「{half}」。只译本页这后半句，不要重复前半句，译文要能直接接在前半句的译文后面。"));
    }
    if let Some((unit, half)) = &edges.tail
        && let Some(n) = number(*unit)
    {
        let k = page.units[*unit].sentences.len();
        notes.push(format!("第 {n} 段的第 {k} 句被分页断开，后半句在下一页：「{half}」。只译本页这前半句，不要把后半句译进来，末尾不加句号。"));
    }
    Context { background: background.text(page.page, batch), above, notes }
}

/// 文件自带的标题常常是模板名、文件名或编号，这些不能当文献名。
pub fn plausible(title: &str) -> bool {
    const JUNK: [&str; 12] = ["microsoft", "powerpoint", "untitled", ".doc", ".tex", ".dvi", ".pdf", ".indd", ".ppt", "pii:", "doi:", "arxiv:"];
    let low = title.to_lowercase();
    (10..=300).contains(&title.chars().count()) && (title.contains(' ') || !title.is_ascii()) && !JUNK.iter().any(|j| low.contains(j)) && !title.contains('\u{fffd}')
}
