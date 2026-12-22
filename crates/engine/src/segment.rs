//! 把一页切成可翻译的段落：阅读顺序、句子边界、行内公式占位。
//!
//! 分栏、表格、插图、代码、页眉页脚由 `reader-export` 判断（和 Darkline 的阅读模式同一套），
//! 这里只取其中的正文类块；表格、插图、代码和独立公式一律不进入翻译，在右栏原样留下。

use crate::formula;
use reader_core::{CancelToken, Document, PageContent, Rect, Result, TextPage};
use reader_export::{Block, Pass, Source, flow};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Body,
    Heading,
    Caption,
    Footnote,
    Item,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// 正文：两端对齐，末行左对齐。
    Justify,
    Left,
    Center,
}

/// 原文里的一行，页面空间（左上角原点，y 向下）。
#[derive(Clone, Debug)]
pub struct Line {
    pub rect: Rect,
    pub baseline: f32,
    /// `TextPage::chars` 的下标，从左到右。
    pub chars: Vec<usize>,
}

/// 一处行内公式：在译文里原样重画。
#[derive(Clone, Debug)]
pub struct Formula {
    /// `TextPage::chars` 的下标。
    pub chars: Vec<usize>,
    pub rect: Rect,
    /// 所在行的基线，重画时与译文基线对齐。
    pub baseline: f32,
}

#[derive(Clone, Debug)]
pub struct Sentence {
    /// 送翻的文本；公式写作 `{v1}`、`{v2}`……（段内编号，从 1 起）。
    pub text: String,
    /// 这句原文用到的字符（含公式里的），`TextPage::chars` 的下标，升序不重复。
    pub chars: Vec<usize>,
    /// `text` 的每个 `char` 来自哪个原文字符；占位符和补出的空格为 `None`。
    pub map: Vec<Option<usize>>,
    /// 段首的粗体小标题（“Residual Representations.”），译文也用粗体。
    pub bold: bool,
}

#[derive(Clone, Debug)]
pub struct Unit {
    pub kind: Kind,
    pub lines: Vec<Line>,
    pub rect: Rect,
    pub sentences: Vec<Sentence>,
    pub formulas: Vec<Formula>,
    /// 正文字号（点）。
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub align: Align,
    /// 首行缩进（点）；列表项为负的悬挂缩进时记 0，由 `lines` 的左边界体现。
    pub indent: f32,
    /// 译文放不下时最多可以向下伸到哪里（下一个块的上沿，或页面下边距）。
    pub floor: f32,
}

impl Unit {
    /// 原文连起来的样子（不含占位符替换），仅用于日志和命令行。
    pub fn source(&self) -> String {
        self.sentences.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ")
    }
}

pub struct Page {
    pub page: usize,
    pub text: TextPage,
    pub content: PageContent,
    pub units: Vec<Unit>,
    /// 页面是一张图：文字来自识别（或扫描软件埋的隐形文字层），隐藏字形没有用，要盖住图上的字。
    pub picture: bool,
}

impl Page {
    /// 把 `{v1}` 占位换成公式里的字符。
    pub fn readable(&self, u: &Unit, text: &str) -> String {
        let mut out = text.to_string();
        for (k, f) in u.formulas.iter().enumerate() {
            let tag = format!("{{v{}}}", k + 1);
            if out.contains(&tag) {
                out = out.replace(&tag, &f.chars.iter().map(|&i| self.text.chars[i].c).collect::<String>());
            }
        }
        out
    }
}

/// 图像铺满大半页，而且没有真正画出来的文字。
fn picture(size: reader_core::Size, text: &TextPage, content: &PageContent) -> bool {
    let covered: f32 = content.images.iter().map(|q| q.bbox().area()).sum();
    covered > 0.6 * size.w * size.h && content.glyphs.iter().filter(|g| !g.invisible && !g.text.trim().is_empty()).count() * 10 < text.chars.len().max(200)
}

/// 文档级的测量，打开时算一次，各页共用。
pub struct Survey {
    pass: Pass,
    /// 参考文献从哪一页的哪个高度开始；其中的条目不翻译。
    references: Option<(usize, f32)>,
}

impl Survey {
    pub fn new(doc: &Document, cancel: &CancelToken) -> Result<Survey> {
        Ok(Survey { pass: Pass::sample(doc, cancel)?, references: references(doc, cancel) })
    }
}

/// 最后一个独占一行的 “References” / “Bibliography” 标题。
fn references(doc: &Document, cancel: &CancelToken) -> Option<(usize, f32)> {
    for page in (0..doc.page_count()).rev() {
        if cancel.is_cancelled() {
            return None;
        }
        let Ok(tp) = doc.text_page(page) else { continue };
        for line in tp.lines.iter().rev() {
            let text = tp.text_range(line.chars.clone());
            let word = text.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c.is_whitespace());
            if ["references", "bibliography", "literature cited"].iter().any(|w| word.eq_ignore_ascii_case(w)) {
                return Some((page, line.bbox.y0));
            }
        }
    }
    None
}

pub fn page(doc: &Document, page: usize, survey: &Survey, cancel: &CancelToken) -> Result<Page> {
    let (text, content) = doc.styled_page(page)?;
    let flow = flow(doc, &[page], &survey.pass, cancel)?;
    let tables = tables(&text, &content);
    let mut groups: Vec<Group> = Vec::new();
    let mut loose: Vec<Line> = Vec::new();
    // 每个块占的范围，用来算译文可以向下借多少空白。
    let mut boxes: Vec<Rect> = Vec::new();
    // 首页标题与摘要之间是作者和单位：人名和邮箱翻了反而有害，整块保留。
    let abstract_at = (page == 0)
        .then(|| text.lines.iter().find(|l| text.text_range(l.chars.clone()).trim_start().get(..8).is_some_and(|w| w.eq_ignore_ascii_case("abstract"))).map(|l| l.bbox.y0))
        .flatten();
    for b in &flow.blocks {
        let sources: Vec<&Source> = b.source.iter().filter(|s| s.page == page).collect();
        let Some(rect) = sources.iter().map(|s| s.rect).chain(b.region.filter(|r| r.0 == page).map(|r| r.1)).reduce(|a, r| a.union(&r)) else { continue };
        boxes.push(rect);
        let kind = match &b.block {
            Block::Title(_) | Block::Heading { .. } => Kind::Heading,
            Block::Para(_) => Kind::Body,
            Block::Caption(_) => Kind::Caption,
            Block::Footnote { .. } => Kind::Footnote,
            Block::List { .. } => Kind::Item,
            Block::Table { .. } => {
                // 表格块有时把上方标题的后几行也圈了进去：在横线范围之外的先记下，稍后看能不能接回标题。
                if tables.iter().any(|t| t.intersects(&rect)) {
                    loose.extend(lines(&text, &sources).into_iter().filter(|l| !tables.iter().any(|t| t.contains(l.rect.center()))));
                }
                continue;
            }
            _ => continue,
        };
        if kind != Kind::Heading && abstract_at.is_some_and(|y| rect.y1 <= y + 1.0) {
            continue;
        }
        let reference = kind != Kind::Heading && survey.references.is_some_and(|(p, y)| page > p || (page == p && (rect.y0 > y || rect.x0 > text.size.w * 0.45)));
        let mut lines = lines(&text, &sources);
        if !matches!(kind, Kind::Caption | Kind::Footnote) {
            lines.retain(|l| !tables.iter().any(|t| t.contains(l.rect.center())));
        }
        if !lines.is_empty() {
            groups.push(Group { kind, reference, lines });
        }
    }
    let edges: Vec<usize> = flow.left_out.iter().filter(|s| s.page == page).flat_map(|s| s.chars.clone()).collect();
    reclaim(&text, &mut groups, loose);
    rejoin(&text, &mut groups, &edges);
    let mut units = Vec::new();
    for g in &groups {
        for part in parts(&text, g, survey.pass.body_size().unwrap_or(0.0)) {
            if !(g.reference && citation(&text, &part)) {
                units.extend(unit(&text, g.kind, &part));
            }
        }
    }
    // 没有标点的一两个词自成一行，又不和任何一栏正文的左边对齐：插图、表格里漏网的标签。
    let lefts: Vec<f32> = units.iter().filter(|u| u.lines.len() > 2 && u.source().split_whitespace().count() > 3 * u.lines.len()).map(|u| u.rect.x0).collect();
    units.retain(|u| {
        let words = u.sentences.iter().map(|s| s.text.split_whitespace().count()).sum::<usize>();
        let open = u.sentences.last().is_some_and(|s| !s.text.ends_with(['.', ':', '?', '!', ';']));
        !(u.kind == Kind::Body && words <= (2 * u.lines.len()).max(4) && open && !u.source().eq_ignore_ascii_case("abstract")) || lefts.iter().any(|x| (x - u.rect.x0).abs() < 3.0)
    });
    boxes.extend(flow.left_out.iter().filter(|s| s.page == page).map(|s| s.rect));
    boxes.extend(text.lines.iter().map(|l| l.bbox));
    boxes.extend(content.images.iter().map(|q| q.bbox()));
    boxes.extend(content.rules.iter().copied());
    let bottom = boxes.iter().map(|b| b.y1).fold(0.0, f32::max);
    for u in &mut units {
        // 跨栏的段落只看最后一栏那几行下面有多少空白。
        let last = u.lines.iter().rposition(|l| l.baseline > u.lines[u.lines.len() - 1].baseline).map_or(0, |i| i + 1);
        let tail = u.lines[last..].iter().map(|l| l.rect).reduce(|a, r| a.union(&r)).unwrap_or(u.rect);
        u.floor = boxes.iter().filter(|b| b.y0 >= tail.y1 - 1.0 && b.x0 < tail.x1 - 1.0 && b.x1 > tail.x0 + 1.0).map(|b| b.y0).fold(bottom, f32::min).max(tail.y1);
    }
    let picture = picture(text.size, &text, &content);
    if picture {
        // 识别给出的字号是按行框估的，逐段忽大忽小；正文统一到全页的中位数。
        let mut sizes: Vec<f32> = units.iter().filter(|u| u.kind == Kind::Body && u.lines.len() > 1).map(|u| u.size).collect();
        sizes.sort_by(f32::total_cmp);
        if let Some(&m) = sizes.get(sizes.len() / 2) {
            // 单行的可能是没认出来的标题，差得多就不动。
            units.iter_mut().filter(|u| u.kind != Kind::Heading && (u.size / m - 1.0).abs() < if u.lines.len() > 1 { 0.35 } else { 0.12 }).for_each(|u| u.size = m);
        }
    }
    Ok(Page { page, text, content, units, picture })
}

/// 版面分析漏掉的三线表：三条以上左右对齐的横线叠在一起，中间不夹成段的正文。
fn tables(tp: &TextPage, content: &PageContent) -> Vec<Rect> {
    let mut rules: Vec<Rect> = content.rules.iter().copied().filter(|r| r.width() > 40.0 && r.height() < 3.0).collect();
    rules.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    // 连着两行以上又宽又长的句子是正文：页眉线、算法框的线和真正的表格因此不会被串到一起。
    let prose = |a: &Rect, b: &Rect| {
        let wide = |l: &&reader_core::TextLine| {
            let c = l.bbox.center();
            c.y > a.y0
                && c.y < b.y0
                && c.x > a.x0
                && c.x < a.x1
                && l.bbox.width() > 0.8 * a.width()
                && l.words.len() >= 7
                && tp.text_range(l.chars.clone()).chars().filter(|c| c.is_alphabetic()).count() * 10 > l.chars.len() * 6
        };
        tp.lines.iter().filter(wide).count() >= 2
    };
    let mut runs: Vec<Vec<Rect>> = Vec::new();
    for r in rules {
        let home = runs.iter_mut().find(|run| {
            let last = &run[run.len() - 1];
            (last.x0 - r.x0).abs() < 2.0 && (last.x1 - r.x1).abs() < 2.0 && !prose(last, &r)
        });
        match home {
            Some(run) => run.push(r),
            None => runs.push(vec![r]),
        }
    }
    runs.into_iter().filter(|run| run.len() >= 3).filter_map(|run| run.into_iter().reduce(|a, r| a.union(&r))).collect()
}

/// `reader-export` 的一个块，换成我们的行。
struct Group {
    kind: Kind,
    /// 在参考文献区。
    reference: bool,
    lines: Vec<Line>,
}

fn string(tp: &TextPage, chars: &[usize]) -> String {
    chars.iter().map(|&i| tp.chars[i].c).collect()
}

/// 参考文献条目：以 `[12]`、`12.` 开头，或带年份且像出版信息。
fn citation(tp: &TextPage, lines: &[Line]) -> bool {
    let text = lines.iter().map(|l| string(tp, &l.chars)).collect::<Vec<_>>().join(" ");
    let t = text.trim_start();
    if t.starts_with('[') || t.starts_with(|c: char| c.is_ascii_digit()) {
        return true;
    }
    let year = t.as_bytes().windows(4).any(|w| (w.starts_with(b"19") || w.starts_with(b"20")) && w.iter().all(u8::is_ascii_digit));
    year && ["arXiv", "Proc", "In ", "Journal", "Conference", "pages", "pp.", "Press", "URL", "http", "Trans"].iter().any(|w| t.contains(w))
}

fn baseline(tp: &TextPage, chars: &[usize]) -> f32 {
    // 取字的范围是 (-220, 880)/1000 em，基线在下沿往上五分之一处。
    let mut at: Vec<(f32, f32)> = chars
        .iter()
        .map(|&i| &tp.chars[i])
        .filter(|c| !c.synthetic && !c.c.is_whitespace())
        .map(|c| {
            let (top, foot) = (c.quad.points[0], c.quad.points[3]);
            (foot.y + (top.y - foot.y) * 0.2, c.size)
        })
        .collect();
    let big = at.iter().map(|a| a.1).fold(0.0, f32::max);
    at.retain(|a| a.1 >= big * 0.85);
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    at.get(at.len() / 2).map_or(0.0, |a| a.0)
}

/// 竖直方向重叠的部分占较矮一行的几成。
fn level(a: &Rect, b: &Rect) -> f32 {
    (a.y1.min(b.y1) - a.y0.max(b.y0)) / a.height().min(b.height()).max(0.1)
}

/// 把 `more` 并进同一行，按横坐标插到该在的位置。
fn merge(tp: &TextPage, line: &mut Line, more: &Line) {
    let left = |l: &Line| l.chars.first().map_or(0.0, |&i| tp.chars[i].quad.points[3].x);
    let at =
        if left(more) >= line.rect.x1 - 0.1 { line.chars.len() } else { line.chars.iter().position(|&i| tp.chars[i].quad.points[3].x > left(more)).unwrap_or(line.chars.len()) };
    // 原来有间隙就补上空格；空格取自别处，只用来断词，不参与高亮。
    line.chars.splice(at..at, more.chars.iter().copied());
    line.rect = line.rect.union(&more.rect);
    line.baseline = baseline(tp, &line.chars);
}

fn lines(tp: &TextPage, sources: &[&Source]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for s in sources {
        let chars: Vec<usize> = (s.chars.start.min(tp.chars.len())..s.chars.end.min(tp.chars.len())).collect();
        if chars.is_empty() {
            continue;
        }
        let line = Line { rect: s.rect, baseline: baseline(tp, &chars), chars };
        // 脚注标记单独成源、行内断开的片段，都并回它们所在的那一行。
        match out.last_mut() {
            Some(l) if level(&l.rect, &line.rect) > 0.5 && line.rect.x0 - l.rect.x1 < 2.0 * line.rect.height() && l.rect.x0 - line.rect.x1 < 2.0 * line.rect.height() => {
                merge(tp, l, &line)
            }
            _ => out.push(line),
        }
    }
    out
}

/// 把散落的行接回它紧跟着的那一段：同一行的后半截，或正下方的下一行。接不上的不要（是表格内容）。
fn reclaim(tp: &TextPage, groups: &mut [Group], loose: Vec<Line>) {
    for line in loose {
        let em = body_size(tp, &line.chars);
        for g in groups.iter_mut().filter(|g| g.kind != Kind::Heading) {
            let left = g.lines[0].rect.x0;
            let last = g.lines.last_mut().expect("块至少有一行");
            if (body_size(tp, &last.chars) - em).abs() > 0.5 {
                continue;
            }
            if level(&last.rect, &line.rect) > 0.6 && (0.0..0.7 * em).contains(&(line.rect.x0 - last.rect.x1)) {
                merge(tp, last, &line);
                break;
            }
            if (0.6 * em..1.6 * em).contains(&(line.baseline - last.baseline)) && (line.rect.x0 - left).abs() < em {
                g.lines.push(line);
                break;
            }
        }
    }
}

/// 修正块的划分：被根号、分式隔开的半行并回原行；落进正文块的脚注续行还给脚注。
///
/// TeX 的根号挂在比行高出一截的基线上，取字时自成一行，常把它所在的那行切成三段。`edges` 是
/// 页眉页脚的字符，不参与。
fn rejoin(tp: &TextPage, groups: &mut Vec<Group>, edges: &[usize]) {
    // 哪个块都没要的字符（多半就是根号）也可以并进来，所以要先知道哪些已有归属。
    let mut taken: HashSet<usize> = edges.iter().copied().collect();
    taken.extend(groups.iter().flat_map(|g| &g.lines).flat_map(|l| &l.chars));
    for g in 0..groups.len() {
        if groups[g].kind == Kind::Heading {
            continue;
        }
        let mut l = 0;
        while l < groups[g].lines.len() {
            let line = &groups[g].lines[l];
            let em = body_size(tp, &line.chars);
            let next = tp.lines.iter().find_map(|t| {
                let gap = t.bbox.x0 - line.rect.x1;
                let radical = t.chars.len() <= 3 && t.chars.clone().any(|i| tp.chars[i].c == '√');
                if !(-0.2 * em..0.7 * em).contains(&gap) || level(&t.bbox, &line.rect) < if radical { 0.2 } else { 0.6 } {
                    return None;
                }
                let first = t.chars.start;
                if !taken.contains(&first) {
                    return Some((None, Line { rect: t.bbox, baseline: 0.0, chars: t.chars.clone().collect() }));
                }
                // 已属于别的行：那一行正好从这里开始，就整行并过来。
                groups.iter().enumerate().filter(|(_, o)| o.kind != Kind::Heading).find_map(|(o, group)| {
                    let k = group.lines.iter().position(|x| x.chars.first() == Some(&first))?;
                    ((o, k) != (g, l)).then(|| (Some((o, k)), group.lines[k].clone()))
                })
            });
            let Some((from, more)) = next else {
                l += 1;
                continue;
            };
            taken.extend(&more.chars);
            let line = &mut groups[g].lines[l];
            line.chars.extend(more.chars);
            line.rect.x1 = more.rect.x1;
            line.baseline = baseline(tp, &line.chars);
            if let Some((o, k)) = from {
                groups[o].lines.remove(k);
                if o == g && k < l {
                    l -= 1;
                }
            }
        }
    }
    for i in 0..groups.len() {
        if groups[i].kind != Kind::Footnote {
            continue;
        }
        let Some(mut last) = groups[i].lines.last().cloned() else { continue };
        let size = body_size(tp, &last.chars);
        for g in 0..groups.len() {
            if groups[g].kind != Kind::Body {
                continue;
            }
            while let Some(k) = groups[g].lines.iter().position(|l| {
                // 比基线而不是外框：带求和号的行外框会高出一截。
                let step = l.baseline - last.baseline;
                (body_size(tp, &l.chars) - size).abs() < 0.3 && (0.6 * size..1.8 * size).contains(&step) && l.rect.x0 < last.rect.x1 && l.rect.x1 > last.rect.x0
            }) {
                last = groups[g].lines.remove(k);
                groups[i].lines.push(last.clone());
            }
        }
    }
    groups.retain(|g| !g.lines.is_empty());
    // 段落末行因为几乎全是公式被单独成块（“and W ∈ R”）：紧贴上一块、左边对齐、小写开头，就接回去。
    let mut i = 1;
    while i < groups.len() {
        let (a, b) = (&groups[i - 1], &groups[i]);
        let joins = a.kind == Kind::Body && b.kind == Kind::Body && {
            let (up, down) = (&a.lines[a.lines.len() - 1], &b.lines[0]);
            let em = body_size(tp, &up.chars);
            let step = down.baseline - up.baseline;
            let ended = string(tp, &up.chars).trim_end().ends_with(['.', ':', '?', '!']);
            (0.6 * em..1.6 * em).contains(&step) && (down.rect.x0 - up.rect.x0).abs() < 0.5 * em && !ended && tp.chars[down.chars[0]].c.is_lowercase()
        };
        if joins {
            let more = groups.remove(i).lines;
            groups[i - 1].lines.extend(more);
        } else {
            i += 1;
        }
    }
}

/// 上一行句子写完、没到右边就收了，这一行以粗体开头（“Plain Network. Our plain…”）：带段首标题的新一段。
fn run_in(tp: &TextPage, up: &Line, l: &Line, right: f32) -> bool {
    let letter = |i: &&usize| tp.chars[**i].c.is_alphabetic();
    // 两端对齐时整行顶到右边，差一点点也是段尾。
    up.rect.x1 < right - 0.2 * l.rect.height()
        && ends(string(tp, &up.chars).trim_end())
        && l.chars.iter().find(letter).is_some_and(|&i| heavy(tp, i))
        && !up.chars.iter().rev().find(letter).is_some_and(|&i| heavy(tp, i))
}

/// 一个块切成若干段：列表按条目，正文在独立公式处断开。每段是它的各行。
fn parts(tp: &TextPage, group: &Group, body: f32) -> Vec<Vec<Line>> {
    let mut out: Vec<Vec<Line>> = Vec::new();
    let mut open = false;
    let right = group.lines.iter().map(|l| l.rect.x1).fold(0.0, f32::max);
    for (i, l) in group.lines.iter().enumerate() {
        // 段落里恰好全是公式的一行（“and W ∈ R”）紧跟上一行、顶着左边；独立公式则缩进或隔开。
        let flows = i > 0 && {
            let up = &group.lines[i - 1];
            let step = l.baseline - up.baseline;
            step > 0.0
                && step < 1.5 * up.rect.height()
                && l.rect.x0 < up.rect.x0 + 0.5 * l.rect.height()
                && out.last().is_some_and(|p| p.last().is_some_and(|x| x.baseline == up.baseline))
        };
        if (formula::display(tp, &l.chars) && !flows) || formula::pseudocode(tp, &l.chars) {
            open = false;
            continue;
        }
        // 整行都比正文小一截的字混在正文块里，是插图里的坐标、图例。看最大的字，上下标多的行不算。
        let largest = l.chars.iter().map(|&i| tp.chars[i].size).fold(0.0, f32::max);
        if matches!(group.kind, Kind::Body | Kind::Item) && largest < body * 0.78 {
            continue;
        }
        let starts = group.kind == Kind::Item && marker(&string(tp, &l.chars));
        let runs_in = i > 0 && group.kind == Kind::Body && run_in(tp, &group.lines[i - 1], l, right);
        if open && !starts && !runs_in {
            out.last_mut().expect("一段已开始").push(l.clone());
        } else {
            out.push(vec![if starts { unmarked(tp, l) } else { l.clone() }]);
            open = true;
        }
    }
    out
}

/// 去掉行首的列表标记：它留在原处不动，译文从正文的左边开始排。
fn unmarked(tp: &TextPage, l: &Line) -> Line {
    let gap = |i: &usize| tp.chars[*i].c.is_whitespace();
    let skip = l.chars.iter().position(|i| !gap(i)).unwrap_or(0);
    let end = l.chars[skip..].iter().position(gap).map_or(0, |n| skip + n);
    let body = l.chars[end..].iter().position(|i| !gap(i)).map_or(0, |n| end + n);
    if end == 0 || body == 0 {
        return l.clone();
    }
    let chars = l.chars[body..].to_vec();
    let x0 = tp.chars[chars[0]].quad.bbox().x0;
    Line { rect: Rect::new(x0, l.rect.y0, l.rect.x1, l.rect.y1), baseline: l.baseline, chars }
}

/// 行首是列表标记：项目符号、`1.`、`(a)`、`[3]`。
fn marker(line: &str) -> bool {
    let t = line.trim_start();
    let Some(first) = t.split_whitespace().next() else { return false };
    if t.starts_with(['•', '◦', '▪', '‣', '·', '∗', '●', '■', '–', '—', '-', '*']) {
        return true;
    }
    let core = first.trim_start_matches(['(', '[']).trim_end_matches(['.', ')', ']', ':']);
    core.len() < first.len()
        && !core.is_empty()
        && core.len() <= 3
        && (core.chars().all(|c| c.is_ascii_digit()) || core.chars().all(|c| "ivxlc".contains(c)) || core.chars().count() == 1)
}

/// 一段里的一个元素：普通字符，或一处公式。
#[derive(Clone, Copy, Debug)]
enum Piece {
    Char(char, Option<usize>),
    Formula(usize),
    /// 断词连字符：不进送翻的文本，但高亮原句时算在内。
    Hyphen(usize),
}

fn unit(tp: &TextPage, kind: Kind, lines: &[Line]) -> Option<Unit> {
    // 只处理水平排列的文字；arXiv 侧边戳、竖排坐标轴标签留在原处。
    let first = lines.first()?.chars.iter().map(|&i| &tp.chars[i]).find(|c| !c.synthetic)?;
    if first.quad.direction().x < 0.98 {
        return None;
    }
    // 小型大写排的单行（“1 INTRODUCTION”“ABSTRACT”）是标题，版面分析常当成正文。
    // 要求字母有大小两种字号：图里的“VGG-19”“BERT”也全是大写，但只有一种。
    let letters = || lines.iter().flat_map(|l| &l.chars).map(|&i| &tp.chars[i]).filter(|c| c.c.is_alphabetic());
    let (small, large) = letters().fold((f32::INFINITY, 0.0f32), |(a, b), c| (a.min(c.size), b.max(c.size)));
    let capitals = letters().all(|c| c.c.is_uppercase()) && small < 0.9 * large;
    let kind = if kind == Kind::Body && lines.len() == 1 && capitals { Kind::Heading } else { kind };
    let mut formulas: Vec<Formula> = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let body = body_size(tp, &line.chars);
        let math = formula::spans(tp, &line.chars, body);
        let mut i = 0;
        while i < line.chars.len() {
            if let Some(span) = math.iter().find(|s| s.contains(&i)) {
                let chars: Vec<usize> = line.chars[span.clone()].iter().copied().filter(|&k| !tp.chars[k].synthetic).collect();
                let rect = chars.iter().map(|&k| extent(tp, k)).reduce(|a, r| a.union(&r)).unwrap_or(line.rect);
                if formula::seam(tp, &line.chars, i) {
                    pieces.push(Piece::Char(' ', None));
                }
                pieces.push(Piece::Formula(formulas.len()));
                formulas.push(Formula { chars, rect, baseline: line.baseline });
                i = span.end;
                continue;
            }
            let at = line.chars[i];
            let c = tp.chars[at].c;
            if formula::seam(tp, &line.chars, i) {
                pieces.push(Piece::Char(' ', None));
            }
            pieces.push(Piece::Char(if c.is_whitespace() { ' ' } else { c }, Some(at)));
            i += 1;
        }
        if let Some(next) = lines.get(n + 1) {
            match broken(tp, line, next) {
                Some(Break::Joined(at)) => {
                    while !matches!(pieces.last(), None | Some(Piece::Char('-' | '\u{2010}' | '\u{ad}', _))) {
                        pieces.pop();
                    }
                    pieces.pop();
                    pieces.push(Piece::Hyphen(at));
                }
                Some(Break::Compound) => {}
                None => pieces.push(Piece::Char(' ', None)),
            }
        }
    }
    let mut sentences = sentences(&pieces, &formulas, kind == Kind::Heading);
    for s in &mut sentences {
        let letters = || s.chars.iter().filter(|&&i| tp.chars[i].c.is_alphabetic());
        let bold = letters().filter(|&&i| heavy(tp, i)).count();
        s.bold = bold * 10 > letters().count() * 8;
    }
    // 没有一个像样的英文单词：编号、单独的符号、页边数字，不值得送翻。
    let words = sentences.iter().flat_map(|s| s.text.split(|c: char| !c.is_alphabetic())).filter(|w| w.chars().count() >= 3).count();
    if words == 0 {
        return None;
    }
    let rect = lines.iter().map(|l| l.rect).reduce(|a, r| a.union(&r))?;
    let look = look(tp, lines);
    // 小型大写的标题里小一号的字母占多数，字号按最大的算。
    let size = if kind == Kind::Heading { lines.iter().flat_map(|l| &l.chars).map(|&i| tp.chars[i].size).fold(look.size, f32::max).min(look.size * 1.35) } else { look.size };
    let align = align(kind, lines, rect, size, tp.size.w);
    let left = lines.iter().skip(1).map(|l| l.rect.x0).fold(f32::INFINITY, f32::min);
    let indent = if lines.len() > 1 && align != Align::Center { (lines[0].rect.x0 - left).clamp(0.0, 6.0 * size) } else { 0.0 };
    Some(Unit { kind, lines: lines.to_vec(), rect, sentences, formulas, size, bold: look.bold, italic: look.italic, serif: look.serif, align, indent, floor: rect.y1 })
}

/// 一个公式字符占的范围。TeX 的根号和大运算符从基线往下挂，按普通字框算会高估行高。
pub(crate) fn extent(tp: &TextPage, i: usize) -> Rect {
    let c = &tp.chars[i];
    let r = c.quad.bbox();
    // 同一字体里的帽子、波浪号（m̂）不往下挂，仍按普通字框算，否则所在行会被撑开。
    let accent = matches!(c.c, '\u{300}'..='\u{36f}' | 'ˆ' | '˜' | '^' | '~' | '¯');
    let extension = tp.styles.get(usize::from(c.style).wrapping_sub(1)).is_some_and(|s| s.name.to_ascii_lowercase().starts_with("cmex"));
    let hangs = c.c == '√' || (extension && !accent);
    if hangs {
        let base = r.y1 - 0.2 * r.height();
        return Rect::new(r.x0, base - 0.05 * c.size, r.x1, base + c.size);
    }
    r
}

enum Break {
    /// 行末连字符只是断词，去掉（它的字符下标）。
    Joined(usize),
    /// 本来就带连字符的复合词，连着写。
    Compound,
}

/// 行末连字符接下一行小写开头：断开的词。同页别处带连字符出现过的（multi-layer）按复合词处理。
fn broken(tp: &TextPage, line: &Line, next: &Line) -> Option<Break> {
    let end = line.chars.iter().rposition(|&i| !tp.chars[i].c.is_whitespace())?;
    let at = line.chars[end];
    if !matches!(tp.chars[at].c, '-' | '\u{2010}' | '\u{ad}') || !tp.chars[*next.chars.first()?].c.is_lowercase() {
        return None;
    }
    let head: Vec<char> = line.chars[..end].iter().rev().map(|&i| tp.chars[i].c).take_while(|c| c.is_alphabetic()).collect();
    let tail = next.chars.iter().map(|&i| tp.chars[i].c).take_while(|c| c.is_alphabetic());
    // “34-layer”：连字符前是数字。
    if head.is_empty() {
        return Some(Break::Compound);
    }
    let whole: Vec<char> = head.into_iter().rev().chain(['-']).chain(tail).flat_map(char::to_lowercase).collect();
    // 只认同一行里的写法，否则会把断词处自己当成证据。
    let seen = tp
        .chars
        .windows(whole.len())
        .enumerate()
        .any(|(k, w)| w.iter().zip(&whole).all(|(a, b)| a.c.to_ascii_lowercase() == *b) && tp.line_of(k) == tp.line_of(k + whole.len() - 1));
    Some(if seen { Break::Compound } else { Break::Joined(at) })
}

/// 一行里占多数的字号（按字符数），上下标不会把它拉低。
fn body_size(tp: &TextPage, chars: &[usize]) -> f32 {
    let chars = || chars.iter().map(|&i| &tp.chars[i]);
    let mut sizes: Vec<f32> = chars().filter(|c| !c.synthetic && c.c.is_alphanumeric()).map(|c| c.size).collect();
    if sizes.is_empty() {
        sizes = chars().map(|c| c.size).collect();
    }
    sizes.sort_by(f32::total_cmp);
    sizes.get(sizes.len() * 3 / 5).copied().unwrap_or(10.0)
}

struct Look {
    size: f32,
    bold: bool,
    italic: bool,
    serif: bool,
}

fn look(tp: &TextPage, lines: &[Line]) -> Look {
    let mut sizes = Vec::new();
    let (mut bold, mut italic, mut sans, mut n) = (0, 0, 0, 0);
    for c in lines.iter().flat_map(|l| &l.chars).map(|&i| &tp.chars[i]) {
        if c.synthetic || !c.c.is_alphabetic() {
            continue;
        }
        let Some(s) = tp.styles.get(usize::from(c.style).wrapping_sub(1)) else { continue };
        if formula::math_font(&s.name) {
            continue;
        }
        n += 1;
        sizes.push(c.size);
        bold += usize::from(s.bold || s.weight >= 600 || bold_name(&s.name));
        italic += usize::from(s.italic);
        sans += usize::from(sans_name(&s.name));
    }
    sizes.sort_by(f32::total_cmp);
    let size = sizes.get(sizes.len() / 2).copied().unwrap_or_else(|| body_size(tp, &lines[0].chars));
    Look { size, bold: bold * 2 > n, italic: italic * 2 > n, serif: sans * 2 <= n }
}

fn heavy(tp: &TextPage, i: usize) -> bool {
    tp.styles.get(usize::from(tp.chars[i].style).wrapping_sub(1)).is_some_and(|s| s.bold || s.weight >= 600 || bold_name(&s.name))
}

/// 名字里不写 Bold 的粗体（Times 的 Medi、Computer Modern 的 cmbx）。
fn bold_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["-medi", "demi", "heavy", "black", "cmbx", "cmssbx", "-bd", "sfbx"].iter().any(|w| n.contains(w))
}

fn sans_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["sans", "helvet", "arial", "cmss", "calibri", "verdana", "gothic", "segoe", "roboto", "tahoma", "univers", "frutiger", "myriad", "futura", "lato", "inter"]
        .iter()
        .any(|w| n.contains(w))
        && !n.contains("cmssi")
}

fn align(kind: Kind, lines: &[Line], rect: Rect, size: f32, page_width: f32) -> Align {
    let mid = |r: &Rect| (r.x0 + r.x1) * 0.5;
    if lines.len() == 1 {
        // 单行：标题或图注正好落在页面（或半页）中线上才算居中。
        let m = mid(&rect);
        let centred = [page_width * 0.5].iter().any(|c| (m - c).abs() < size) && rect.width() < page_width * 0.7;
        return if centred && matches!(kind, Kind::Heading | Kind::Caption) { Align::Center } else { Align::Left };
    }
    let spread = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min);
    let lefts: Vec<f32> = lines.iter().map(|l| l.rect.x0).collect();
    let mids: Vec<f32> = lines.iter().map(|l| mid(&l.rect)).collect();
    // 首行缩进也会让左边界参差，所以看第二行起是否仍然参差。
    if spread(&mids) < size * 0.6 && if lefts.len() > 2 { spread(&lefts[1..]) > 0.5 * size } else { spread(&lefts) > size } {
        return Align::Center;
    }
    let rights: Vec<f32> = lines[..lines.len() - 1].iter().map(|l| l.rect.x1).collect();
    if spread(&rights) < size * 0.6 { Align::Justify } else { Align::Left }
}

/// 句号后面不断句的缩写。
const ABBREVIATIONS: [&str; 42] = [
    "e.g", "i.e", "etc", "vs", "cf", "al", "fig", "figs", "eq", "eqs", "eqn", "sec", "secs", "ref", "refs", "tab", "no", "nos", "vol", "ch", "chap", "app", "dr", "mr", "mrs",
    "ms", "prof", "st", "jr", "inc", "ltd", "co", "dept", "univ", "approx", "resp", "w.r.t", "a.k.a", "viz", "pp", "ed", "eds",
];

/// `whole`：不断句（标题里的 “1. Introduction”）。
fn sentences(pieces: &[Piece], formulas: &[Formula], whole: bool) -> Vec<Sentence> {
    let mut out: Vec<Sentence> = Vec::new();
    let mut text = String::new();
    let mut map: Vec<Option<usize>> = Vec::new();
    let mut chars: Vec<usize> = Vec::new();
    let close = |text: &mut String, map: &mut Vec<Option<usize>>, chars: &mut Vec<usize>, out: &mut Vec<Sentence>| {
        let lead = text.chars().take_while(|c| *c == ' ').count();
        let kept = text.trim().chars().count();
        if kept > 0 {
            chars.sort_unstable();
            chars.dedup();
            out.push(Sentence { text: text.trim().to_string(), chars: std::mem::take(chars), map: map[lead..lead + kept].to_vec(), bold: false });
        }
        text.clear();
        map.clear();
        chars.clear();
    };
    for (i, p) in pieces.iter().enumerate() {
        match *p {
            Piece::Char(' ', _) if text.is_empty() || text.ends_with(' ') => continue,
            Piece::Char(c, from) => {
                text.push(c);
                map.push(from);
                chars.extend(from);
            }
            Piece::Formula(k) => {
                let mark = format!("{{v{}}}", k + 1);
                map.extend(mark.chars().map(|_| None));
                text.push_str(&mark);
                chars.extend(&formulas[k].chars);
            }
            Piece::Hyphen(i) => chars.push(i),
        }
        if !whole && ends(&text) && opens(&pieces[i + 1..]) {
            close(&mut text, &mut map, &mut chars, &mut out);
        }
    }
    close(&mut text, &mut map, &mut chars, &mut out);
    out
}

/// `text` 到这里像是一句的结尾。
fn ends(text: &str) -> bool {
    let core = text.trim_end_matches(['"', '\'', '”', '’', ')', ']']);
    // “Figure 1.”“3.2.” 是后面那句的编号，不单独成句。
    let label = core.trim_start().trim_start_matches(|c: char| c.is_ascii_alphabetic()).trim().trim_matches('.');
    if core.split_whitespace().count() <= 2 && !label.is_empty() && label.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return false;
    }
    if core.ends_with(['!', '?']) {
        return true;
    }
    let Some(head) = core.strip_suffix('.') else { return false };
    let word = head.rsplit(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
    let lower = word.to_ascii_lowercase();
    // 缩写，以及人名首字母（“J. Smith”）。
    !ABBREVIATIONS.contains(&lower.as_str()) && !(word.chars().count() == 1 && word.chars().all(|c| c.is_ascii_uppercase()))
}

/// 后面接着新的一句：空白，然后是大写字母、数字、引号、括号或公式。
fn opens(rest: &[Piece]) -> bool {
    let mut it = rest.iter();
    if !matches!(it.next(), Some(Piece::Char(' ', _)) | None) {
        return false;
    }
    match it.find(|p| !matches!(p, Piece::Char(' ', _))) {
        None => true,
        Some(Piece::Formula(_) | Piece::Hyphen(_)) => true,
        Some(Piece::Char(c, _)) => c.is_uppercase() || c.is_ascii_digit() || matches!(c, '"' | '“' | '‘' | '(' | '[' | '•'),
    }
}
