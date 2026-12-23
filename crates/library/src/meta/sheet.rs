//! 只看 PDF 自己：从头两页的文字里找编号、“引用格式”、题名、作者和刊头。
//!
//! 中文期刊各有各的版式，但“引用格式”、文章编号和刊头的写法有国标管着，先信它们，再按版面猜。

use super::{Id, Meta, han, is_han};
use reader_core::TextPage;
use regex::Regex;
use std::sync::LazyLock;
use transpaper_engine::session::Session;

macro_rules! re {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("正则写错了"));
    };
}

re!(DOI, r#"(?i)\b10\.\d{4,9}/[^\s"<>,;?#，；。\p{Han}]+"#);
// 新编号形如 1706.03762，1992–2007 年的形如 hep-th/9711200。
re!(ARXIV, r"(?i)arxiv(?:\.org/(?:abs|pdf|html)/|[:.] ?)(\d{4}\.\d{4,5}|[a-z-]+(?:\.[a-z]{2})?/\d{7})");
re!(BARE, r"^(\d{4}\.\d{4,5})(?:v\d+)?$");
re!(
    CITED,
    r"^[\s:\]】)]*(?P<a>[^.]{2,200}?)\. ?(?P<t>.{4,300}?)(?: ?\[J(?:/OL)?\])?\. ?(?P<j>[^.,\d\[]{2,40}?) ?, ?(?P<y>(?:19|20)\d\d)(?: ?, ?(?P<v>\d+))?(?: ?\((?P<n>[^)]{1,8})\))?(?: ?: ?(?P<p>[A-Za-z]?\d+(?: ?- ?\d+)?))?"
);
// 文章编号：刊号（年）期-起始页-页数。
re!(SERIAL, r"\d{4}-?\d{3}[\dXx]\(((?:19|20)\d\d)\)([\dZS]\d)-?(\d{4})-?(\d{2,3})");
re!(VOLUME, r"第(\d+)卷|(?i:vol)\.?(\d+)");
re!(ISSUE, r"第(\d+)期|(?i:no)\.?(\d+)");
re!(YEAR, r"((?:19|20)\d\d)年|\(((?:19|20)\d\d)\)");
re!(JOURNAL, r"^(\p{Han}{2,16}(?:学报|通报|杂志|学刊|科学|技术|工程|研究|发展|应用|进展|系统|通信|医学|管理|评论|论坛|世界|教育)(?:\(\p{Han}+\))?)(?:$|[A-Za-z(第])");

/// 一行字：理顺了标点的文字、最大字号、位置。
struct Line {
    text: String,
    size: f32,
    y0: f32,
    y1: f32,
    /// 竖排，如 arXiv 印在页边的编号。
    upright: bool,
}

struct Leaf {
    lines: Vec<Line>,
    height: f32,
    /// 正文的字号。
    body: f32,
}

pub struct Sheet {
    leaves: Vec<Leaf>,
    /// 末两页：有的中文期刊把英文题名和摘要印在文末。
    tail: Vec<Leaf>,
    /// 文件自带的标题、作者和说明；说明里有时写着编号。
    info: [String; 3],
    /// 引擎认出的文献名。
    name: String,
}

/// 全角标点转半角。方正排的 PDF 有的把国标码直接当成统一码，标点落在彝文区；有的用私有区的连字符。
pub(super) fn tidy(s: &str) -> String {
    let one = |c: char| match c as u32 {
        n @ 0xff01..=0xff5e => char::from(n as u8 + 0x20),
        n @ 0xa3a1..=0xa3fe => char::from((n - 0xa380) as u8),
        0x1001b0 => '.',
        0x3000 | 0xa0 => ' ',
        0x2010..=0x2015 | 0x2212 | 0xe011 => '-',
        0x2215 | 0x2044 => '/',
        _ => c,
    };
    let s: String = s.chars().map(one).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 去掉空格：刊名常排成“自 动 化 学 报”。
fn dense(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 比对标题用：只留字母、数字和汉字。
fn key(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    out
}

/// 一行里的 DOI。有的期刊在标点后面加空格（`10. 12068 / j. issn. 1005－3026`），原样找不到时去掉再找。
pub(super) fn dois(line: &str) -> Vec<String> {
    let find = |s: &str| DOI.find_iter(s).map(|m| trim(m.as_str())).filter(|d| d.len() > 8).collect::<Vec<_>>();
    let found = find(line);
    if !found.is_empty() || !line.contains("10.") {
        return found;
    }
    let mut tight = line.to_string();
    for p in ['.', '/', '-'] {
        tight = tight.replace(&format!(" {p}"), &p.to_string()).replace(&format!("{p} "), &p.to_string());
    }
    find(&tight)
}

/// 句末标点和不成对的右括号不是编号的一部分。
fn trim(doi: &str) -> String {
    let mut d = doi;
    loop {
        let unpaired = d.ends_with(')') && d.matches(')').count() > d.matches('(').count();
        match d.strip_suffix(['.', ':', '\'', '’', '”', ']', '}', '|', '*', '/']).or_else(|| if unpaired { d.strip_suffix(')') } else { None }) {
            Some(s) => d = s,
            None => return d.into(),
        }
    }
}

pub(super) fn arxiv(line: &str) -> Option<String> {
    ARXIV.captures(line).or_else(|| BARE.captures(line.trim())).map(|c| c[1].to_string())
}

/// 一串中文人名；有一个不像人名就整个不算。
fn names(s: &str) -> Option<Vec<String>> {
    let clean: String = s
        .chars()
        .map(|c| {
            if is_han(c) || matches!(c, '·' | '•') {
                c
            } else if matches!(c, ',' | ';' | '、') {
                ','
            } else {
                ' '
            }
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    if clean.contains(',') {
        out.extend(clean.split(',').map(dense));
    } else {
        // 只用空格隔开的：单字和后一个单字是同一个名字（两字名常拉开排）。
        let mut open = false;
        for t in clean.split(' ').filter(|t| !t.is_empty()) {
            let single = t.chars().count() == 1;
            match out.last_mut().filter(|_| open && single) {
                Some(last) => last.push_str(t),
                None => out.push(t.into()),
            }
            open = single && !open;
        }
    }
    out.retain(|n| !n.is_empty() && n != "等");
    let named = |n: &String| (2..=4).contains(&n.chars().count()) || n.contains(['·', '•']);
    (!out.is_empty() && out.iter().all(named)).then_some(out)
}

impl Leaf {
    fn new(t: &TextPage) -> Leaf {
        let mut sizes: Vec<f32> = t.chars.iter().filter(|c| !c.c.is_whitespace()).map(|c| c.size).collect();
        sizes.sort_by(f32::total_cmp);
        let line = |l: &reader_core::TextLine| {
            let chars = &t.chars[l.chars.clone()];
            Line {
                text: tidy(&t.text_range(l.chars.clone())),
                size: chars.iter().map(|c| c.size).fold(0.0, f32::max),
                y0: l.bbox.y0,
                y1: l.bbox.y1,
                upright: chars.len() > 6 && l.bbox.y1 - l.bbox.y0 > 3.0 * (l.bbox.x1 - l.bbox.x0),
            }
        };
        Leaf { lines: t.lines.iter().map(line).filter(|l| !l.text.is_empty()).collect(), height: t.size.h, body: sizes.get(sizes.len() / 2).copied().unwrap_or_default() }
    }

    /// 正常横排的行；斜着的水印外框很高，不算。
    fn flat(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(|l| !l.upright && l.y1 - l.y0 < 3.0 * l.size)
    }

    fn has(&self, words: &[&str]) -> bool {
        self.lines.iter().any(|l| {
            let t = dense(&l.text).to_lowercase();
            words.iter().any(|w| t.contains(w))
        })
    }

    /// 标题排得比正文大；印在正文、参考文献里的同一句话不算。
    fn shows(&self, title: &str) -> bool {
        let (mut all, mut ends) = (String::new(), Vec::new());
        for l in self.flat() {
            // 标题里的上标脚注号单独成行，隔断了会对不上。
            if l.size > 0.6 * self.body {
                all.push_str(&key(&l.text));
                ends.push((all.len(), l.size));
            }
        }
        all.match_indices(title).any(|(from, _)| {
            let first = ends.partition_point(|e| e.0 <= from);
            let last = ends.partition_point(|e| e.0 < from + title.len());
            ends[first..=last].iter().any(|e| e.1 > 1.1 * self.body)
        })
    }

    /// 中文题名和它下面的作者。
    fn heading(&self) -> Option<(String, Vec<String>)> {
        let lines: Vec<&Line> = self.flat().collect();
        let count = |l: &Line| l.text.chars().filter(|c| is_han(*c)).count();
        let top = lines.iter().filter(|l| l.y0 < 0.45 * self.height && count(l) >= 4).map(|l| l.size).fold(0.0, f32::max);
        let same = |l: &Line| (l.size - top).abs() < 0.6;
        let from = lines.iter().position(|l| same(l) && count(l) >= 4)?;
        let len = lines[from..].iter().take_while(|l| same(l)).count();
        let mut title = String::new();
        for l in &lines[from..from + len] {
            // 西文在行尾断开的要空一格，汉字不用。
            if title.ends_with(|c: char| c.is_ascii_alphanumeric()) && l.text.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                title.push(' ');
            }
            title.push_str(&l.text);
        }
        let title = title.trim_end_matches(['*', '†', '‡', '①', ' ', '1']).to_string();

        let mut authors = Vec::new();
        for l in lines[from + len..].iter().filter(|l| han(&l.text)) {
            let end = l.text.starts_with(['(', '（']) || dense(&l.text).contains("摘要");
            match names(&l.text).filter(|_| !end) {
                Some(n) => authors.extend(n),
                None => break,
            }
        }
        Some((title, authors))
    }

    /// 刊名、卷、期、年：刊头在页面顶上，有的在底下。
    fn masthead(&self, m: &mut Meta) {
        let edge = self.flat().filter(|l| l.y1 < 0.12 * self.height || l.y0 > 0.92 * self.height);
        for t in edge.map(|l| dense(&l.text)) {
            for (re, to) in [(&*VOLUME, &mut m.volume), (&ISSUE, &mut m.issue), (&YEAR, &mut m.year), (&JOURNAL, &mut m.venue)] {
                if let Some(c) = re.captures(&t).filter(|_| to.is_empty()) {
                    *to = c.iter().skip(1).flatten().next().map(|g| g.as_str().to_string()).unwrap_or_default();
                }
            }
        }
    }

    /// “引用格式”那几行。
    fn cited(&self) -> Option<Meta> {
        let labels = ["引用格式", "引用本文"];
        let lines: Vec<&Line> = self.flat().collect();
        let (i, at) = lines.iter().enumerate().find_map(|(i, l)| labels.iter().find_map(|w| l.text.find(w).map(|p| (i, p + w.len()))))?;
        let mut text = lines[i].text[at..].to_string();
        for l in lines[i + 1..].iter().take(3) {
            text.push_str(&l.text);
        }
        let c = CITED.captures(&text)?;
        let get = |k: &str| c.name(k).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
        // 写了“等”就不是全部作者，留给版面去认。
        let all = !get("a").trim_end().ends_with('等');
        Some(Meta {
            title: get("t"),
            authors: names(&get("a")).filter(|_| all).unwrap_or_default(),
            venue: dense(&get("j")),
            year: get("y"),
            volume: get("v"),
            issue: get("n"),
            pages: dense(&get("p")),
            ..Default::default()
        })
    }
}

impl Sheet {
    pub fn read(s: &Session) -> Sheet {
        let i = s.left().info();
        let count = s.left().page_count();
        let leaves = (0..count.min(2)).filter_map(|n| s.text(n)).map(|t| Leaf::new(&t)).collect();
        let tail = (count.saturating_sub(2).max(2)..count).filter_map(|n| s.left().text_page(n).ok()).map(|t| Leaf::new(&t)).collect();
        Sheet { leaves, tail, info: [i.title, i.author, i.subject].map(|t| tidy(&t.unwrap_or_default())), name: s.title().unwrap_or_default() }
    }

    pub fn blank(&self) -> bool {
        self.leaves.iter().all(|p| p.lines.is_empty())
    }

    /// 像论文：有摘要或关键词之类。
    pub fn paper(&self) -> bool {
        self.chinese() || self.leaves.iter().any(|p| p.lines.iter().any(|l| dense(&l.text).to_lowercase().starts_with("abstract")))
    }

    fn chinese(&self) -> bool {
        self.leaves.iter().any(|p| p.has(&["摘要", "关键词", "关键字", "中图分类号", "中图法分类号", "引用格式"]))
    }

    /// 可能是这份文件自己的编号，把握大的在前。正式发表的编号排在预印本前面。
    pub fn ids(&self) -> Vec<Id> {
        let mut out: Vec<Id> = Vec::new();
        let mut doi = |d: String| {
            let id = Id::Doi(d);
            if !out.contains(&id) {
                out.push(id);
            }
        };
        self.info.iter().flat_map(|t| dois(t)).for_each(&mut doi);
        for p in &self.leaves {
            for (i, l) in p.lines.iter().enumerate() {
                // 编号断在行尾时接上下一行。
                let joined = p.lines.get(i + 1).filter(|_| l.text.ends_with(['/', '.', '-', '_']) && l.text.contains("10.")).map(|n| format!("{}{}", l.text, n.text));
                dois(joined.as_ref().unwrap_or(&l.text)).into_iter().for_each(&mut doi);
            }
        }
        // 数据集、代码的 DOI 会把它挤出次数限制，所以最多让一个 DOI 排在它前面。
        if let Some(id) = self.stamp().map(Id::Arxiv) {
            out.insert(out.len().min(1), id);
        }
        out
    }

    /// arXiv 编号。正文里提到的多半是引用别人，只认页边竖排的和文件自带说明里的。
    fn stamp(&self) -> Option<String> {
        self.leaves.iter().flat_map(|p| p.lines.iter().filter(|l| l.upright)).map(|l| &l.text).chain(&self.info).find_map(|t| arxiv(t))
    }

    /// 首页上有没有这个标题。
    pub fn shows(&self, title: &str) -> bool {
        let t = key(title);
        // 太短的标题碰巧出现也不稀奇。
        if t.chars().count() < if han(title) { 4 } else { 8 } {
            return false;
        }
        let tail = if self.chinese() && !han(title) { &self.tail[..] } else { &[] };
        key(&self.info[0]) == t || self.leaves.iter().chain(tail).any(|p| p.shows(&t))
    }

    /// 不联网能知道的。
    pub fn own(&self) -> Meta {
        let name = self.name.clone();
        if !self.chinese() {
            // 文件自带的标题在首页上找得到，自带的作者才可信。
            let authors = if self.paper() && self.shows(&self.info[0]) { people(&self.info[1]) } else { Vec::new() };
            return Meta { title: name, authors, arxiv: self.stamp().unwrap_or_default(), ..Default::default() };
        }
        let mut m = self.leaves.iter().find_map(Leaf::cited).unwrap_or_default();
        // 有封面页时题名在第二页：底下有作者的才是题名。
        let found: Vec<_> = self.leaves.iter().filter_map(Leaf::heading).collect();
        if let Some((title, authors)) = found.iter().find(|h| !h.1.is_empty()).or(found.first()).cloned() {
            // 引用格式里的题名可能带着换行留下的毛病，和版面上的一致时用版面上的。
            if m.title.is_empty() || key(&m.title) == key(&title) {
                m.title = title;
            }
            if m.authors.is_empty() {
                m.authors = authors;
            }
        }
        if m.title.is_empty() {
            m.title = name;
        }
        for p in &self.leaves {
            if let Some(c) = p.lines.iter().find_map(|l| SERIAL.captures(&dense(&l.text)).map(|c| [1, 2, 3, 4].map(|i| c[i].to_string()))) {
                let [year, issue, from, count] = c;
                if m.year.is_empty() {
                    m.year = year;
                }
                if m.issue.is_empty() {
                    m.issue = issue.trim_start_matches('0').into();
                }
                if let (true, Ok(a), Ok(n)) = (m.pages.is_empty(), from.parse::<u32>(), count.parse::<u32>()) {
                    m.pages = if n > 1 { format!("{a}-{}", a + n - 1) } else { a.to_string() };
                }
            }
            p.masthead(&mut m);
        }
        m
    }
}

/// 文件自带的作者：分号隔开，或者全用逗号隔开。
fn people(s: &str) -> Vec<String> {
    let by = if s.contains(';') { ';' } else { ',' };
    s.split(by).map(|n| n.trim().trim_start_matches("and ").to_string()).filter(|n| !n.is_empty()).collect()
}
