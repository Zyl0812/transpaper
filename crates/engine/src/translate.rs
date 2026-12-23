//! 与模型之间的文本协议：一行一句、带编号，公式用占位符。
//!
//! 不用 JSON：小模型和本地模型常把 JSON 写坏一个引号就整批作废，而行协议坏一行只影响一句。

use crate::segment::{Kind, Unit};
use crate::typeset::{Target, placeholder};
use std::collections::BTreeMap;

/// 改动提示词或协议、使旧译文不再等价时加一（缓存键的一部分）。
pub const VERSION: u32 = 2;

pub const SYSTEM: &str = "你是严谨的学术翻译，把英文论文逐句译成简体中文。\n\
规则：\n\
1. 输入每行一句，行首是编号，如 [2.1]。输出同样每行一句，编号原样写在行首，一句不漏；不要输出原文、解释或任何多余的行。\n\
2. {v1}、{v2} 这样的记号代表公式，必须逐字保留，每个恰好出现一次，放在译文中语序合适的位置。\n\
3. [12]、[3, 5] 这样的文献引用保留在对应位置；Figure 3 译作“图 3”，Table 2 译作“表 2”，Section 4 译作“第 4 节”，Eq. (1) 译作“式 (1)”。\n\
4. 人名、机构名、模型名、数据集名、代码、网址和通用缩写保留原文；专业术语用通行译法，前后一致。\n\
5. 使用中文标点，译文通顺简洁，不增不减。标题译成标题，不加句号。\n\
6. 只有当两句必须合并才通顺时，才把编号写成 [2.1+2.2] 合成一行。";

/// 随请求附上的背景，只帮助理解和衔接，不翻译。
#[derive(Default)]
pub struct Context {
    /// 论文的标题、摘要，每项一行。
    pub background: String,
    /// 紧挨在前面的原文。
    pub above: String,
    /// 对个别句子的说明（跨页断开的句子）。
    pub notes: Vec<String>,
}

/// 一批段落的请求正文。
pub fn request(units: &[&Unit], context: &Context) -> String {
    let mut out = String::new();
    if !context.background.is_empty() {
        out.push_str(&format!("论文背景（仅供理解，不要翻译）：\n{}\n", context.background));
    }
    if !context.above.is_empty() {
        out.push_str(&format!("上文（仅供理解，不要翻译）：{}\n\n", context.above));
    }
    for note in &context.notes {
        out.push_str(&format!("注意：{note}\n\n"));
    }
    if !out.is_empty() {
        out.push_str("请翻译：\n");
    }
    for (n, u) in units.iter().enumerate() {
        for (k, s) in u.sentences.iter().enumerate() {
            out.push_str(&format!("[{}.{}] ", n + 1, k + 1));
            if k == 0 && u.kind == Kind::Heading {
                out.push_str("（标题）");
            }
            out.push_str(&s.text);
            out.push('\n');
        }
    }
    out
}

/// 把回答拆回各段。缺失或无法辨认的句子不会出现在结果里，由 `check` 发现。
pub fn parse(answer: &str, units: usize) -> Vec<Vec<Target>> {
    let answer = without_thoughts(answer);
    let mut out: Vec<Vec<Target>> = vec![Vec::new(); units];
    let mut last: Option<usize> = None;
    for line in answer.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        match tag(line) {
            Some((unit, from, text)) if (1..=units).contains(&unit) => {
                let text = text.trim().trim_start_matches("（标题）").trim().to_string();
                last = None;
                if !text.is_empty() {
                    out[unit - 1].push(Target { from, text });
                    last = Some(unit - 1);
                }
            }
            Some(_) => last = None,
            // 模型把一句折成了两行：接回上一句。
            None => {
                if let Some(t) = last.and_then(|u| out[u].last_mut()) {
                    t.text.push_str(line);
                }
            }
        }
    }
    for targets in &mut out {
        // 同一句出现两次时留第一次；顺序按原文。
        let mut seen: BTreeMap<usize, ()> = BTreeMap::new();
        targets.retain(|t| t.from.iter().all(|f| seen.insert(*f, ()).is_none()));
        targets.sort_by_key(|t| t.from.first().copied());
    }
    out
}

/// 推理模型会先输出思考过程。
fn without_thoughts(answer: &str) -> &str {
    answer.rfind("</think>").map_or(answer, |i| &answer[i + "</think>".len()..])
}

/// 行首编号 `[2.1]` 或 `[2.1+2.2]`：段号、句子下标（从 0 起）、其余文字。
fn tag(line: &str) -> Option<(usize, Vec<usize>, &str)> {
    let rest = line.strip_prefix('[').or_else(|| line.strip_prefix('【'))?;
    let end = rest.find([']', '】'])?;
    let close = rest[end..].chars().next()?.len_utf8();
    let mut unit = None;
    let mut from = Vec::new();
    for part in rest[..end].split(['+', ',', '，', '、']) {
        let (u, s) = part.trim().split_once('.')?;
        let (u, s): (usize, usize) = (u.trim().parse().ok()?, s.trim().parse().ok()?);
        if *unit.get_or_insert(u) != u || s == 0 {
            return None;
        }
        from.push(s - 1);
    }
    Some((unit?, from, &rest[end + close..]))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// 有句子没译。
    Missing,
    /// 公式占位符多了或少了。
    Formulas,
    /// 返回的不是中文。
    Language,
}

pub fn check(u: &Unit, targets: &[Target]) -> Option<Problem> {
    let mut covered = vec![false; u.sentences.len()];
    for f in targets.iter().flat_map(|t| &t.from) {
        match covered.get_mut(*f) {
            Some(c) => *c = true,
            None => return Some(Problem::Missing),
        }
    }
    if covered.iter().any(|c| !c) {
        return Some(Problem::Missing);
    }
    let han = |c: char| matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF);
    // 短标题可能整个就是专名（“ImageNet”），不要求有中文。
    let source: usize = u.sentences.iter().map(|s| s.text.split_whitespace().count()).sum();
    if source > 6 && !targets.iter().any(|t| t.text.chars().any(han)) {
        return Some(Problem::Language);
    }
    (marks(u.sentences.iter().map(|s| s.text.as_str())) != marks(targets.iter().map(|t| t.text.as_str()))).then_some(Problem::Formulas)
}

fn marks<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<usize> {
    let mut out = Vec::new();
    for t in texts {
        let chars: Vec<char> = t.chars().collect();
        out.extend((0..chars.len()).filter_map(|i| placeholder(&chars[i..]).map(|p| p.0)));
    }
    out.sort_unstable();
    out
}

/// 原句有句末标点而译文没有时补上：模型常把段首小标题（“Shortcut Connections.”）当标题译，
/// 不加句号就会和后一句连成一片。
pub fn punctuate(u: &Unit, targets: &mut [Target]) {
    if u.kind == Kind::Heading {
        return;
    }
    for t in targets {
        let Some(end) = t.from.last().and_then(|&k| u.sentences.get(k)).and_then(|s| s.text.trim_end_matches(['"', '\'', '”', '’', ')', ']']).chars().last()) else { continue };
        let mark = match end {
            '.' => '。',
            '?' => '？',
            '!' => '！',
            ':' => '：',
            _ => continue,
        };
        let body = t.text.trim_end();
        if !body.trim_end_matches(['”', '’', '）', ')', '」', '"']).ends_with(['。', '？', '！', '：', '；', '…', '.', '?', '!', ':']) {
            t.text = format!("{body}{mark}");
        }
    }
}

/// 断在页尾的半句：去掉模型补上的句号或省略号。
pub fn unfinish(u: &Unit, targets: &mut [Target]) {
    if let Some(t) = targets.iter_mut().find(|t| t.from.contains(&(u.sentences.len() - 1))) {
        t.text.truncate(t.text.trim_end_matches(['。', '…']).len());
    }
}

/// 重试后公式仍对不上：去掉多余的，漏掉的补在它所属句子的句末标点前。公式不会丢，位置可能不理想。
pub fn mend(u: &Unit, targets: &mut [Target]) {
    let mut seen = vec![false; u.formulas.len()];
    for t in targets.iter_mut() {
        let chars: Vec<char> = t.text.chars().collect();
        let mut text = String::with_capacity(t.text.len());
        let mut i = 0;
        while i < chars.len() {
            if let Some((k, len)) = placeholder(&chars[i..]) {
                if seen.get(k) == Some(&false) {
                    seen[k] = true;
                    text.extend(&chars[i..i + len]);
                }
                i += len;
            } else {
                text.push(chars[i]);
                i += 1;
            }
        }
        t.text = text;
    }
    for (k, _) in seen.iter().enumerate().filter(|(_, s)| !**s) {
        let mark = format!("{{v{}}}", k + 1);
        let Some(home) = u.sentences.iter().position(|s| s.text.contains(&mark)) else { continue };
        let Some(t) = targets.iter_mut().find(|t| t.from.contains(&home)) else { continue };
        let body = t.text.trim_end_matches(['。', '！', '？', '；', '.', '：']).len();
        t.text.insert_str(body, &mark);
    }
}

/// 划词请求：释义和原文对应一次拿到。
pub mod lookup {
    use super::without_thoughts;

    /// 同上，查词结果的缓存键用。
    pub const VERSION: u32 = 2;

    pub const SYSTEM: &str = "你是双语阅读助手。用户在论文的一句话里选中了一个词或短语。\n\
只按下面的格式输出，每项一行，不要多余内容：\n\
对应: 另一种语言那句里与所选内容对应的连续片段（选中文就抄英文，选英文就抄中文），逐字照抄，不改大小写和词形；没有对应就写“无”\n\
原形: 英文词的词典原形：复数还原成单数，过去式、分词、第三人称单数还原成动词原形，比较级、最高级还原成原级；短语同样还原（neural networks 写 neural network，relies on 写 rely on）；本来就是原形、专有名词、已经独立成词的（如作名词的 training）照抄\n\
词形: 句中的写法是原形的什么变化，如 复数、过去式、过去分词、现在分词、第三人称单数、比较级；没有变化写“无”\n\
音标: 原形的国际音标；短语可省略\n\
词性: 如 n. / v. / adj.；短语写 phr.\n\
释义: 该词或短语的常用中文释义，一行以内\n\
语境: 它在这句话里的具体含义，一两句中文";

    /// `target` 为空表示这一句还没有译文。
    pub fn request(source: &str, target: &str, picked: &str, picked_is_source: bool) -> String {
        if target.is_empty() {
            return format!("英文原句：{source}\n没有中文译句，“对应”一项请填所选内容在这句话里的中文译文\n选中的英文：{picked}");
        }
        format!("英文原句：{source}\n中文译句：{target}\n选中的{}：{picked}", if picked_is_source { "英文" } else { "中文" })
    }

    #[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    pub struct Card {
        /// 另一栏那句里对应的片段（模型给出的写法）。
        pub counterpart: String,
        /// 英文词的词典原形，生词本收的是它。
        #[serde(default)]
        pub base: String,
        /// 句中的写法是什么变化（“复数”）；就是原形时为空。
        #[serde(default)]
        pub form: String,
        pub phonetic: String,
        pub class: String,
        pub meaning: String,
        pub context: String,
    }

    impl Card {
        /// 词条的原形，和句中实际的英文写法。`left` 表示选的是英文；选中文时用模型对上的英文。
        /// 模型给的原形不像样时就用句中的写法。
        pub fn entry<'a>(&'a self, picked: &'a str, left: bool) -> (&'a str, &'a str) {
            let seen = if left || self.counterpart.is_empty() { picked } else { &self.counterpart }.trim();
            let latin = |s: &str| s.chars().any(|c| c.is_ascii_alphabetic()) && !s.chars().any(|c| c as u32 >= 0x2E80);
            let base = self.base.trim();
            let fits = latin(base) && latin(seen) && base.split_whitespace().count() <= seen.split_whitespace().count();
            (if fits { base } else { seen }, seen)
        }
    }

    pub fn parse(answer: &str) -> Card {
        let mut card = Card::default();
        let mut open: Option<usize> = None;
        for line in without_thoughts(answer).lines().map(str::trim).filter(|l| !l.is_empty()) {
            let line = line.trim_start_matches(['-', '*', ' ']);
            let field = ["对应", "原形", "词形", "音标", "词性", "释义", "语境"].iter().position(|k| line.trim_start_matches('*').starts_with(k));
            let slots = [&mut card.counterpart, &mut card.base, &mut card.form, &mut card.phonetic, &mut card.class, &mut card.meaning, &mut card.context];
            match field {
                Some(i) => {
                    let value = line.split_once([':', '：']).map_or("", |(_, v)| v).trim_matches(['*', ' ']);
                    *slots.into_iter().nth(i).expect("七项之一") = value.to_string();
                    open = Some(i);
                }
                None => {
                    if let Some(i) = open {
                        let slot = slots.into_iter().nth(i).expect("七项之一");
                        if !slot.is_empty() {
                            slot.push(' ');
                        }
                        slot.push_str(line);
                    }
                }
            }
        }
        for slot in [&mut card.counterpart, &mut card.base, &mut card.form] {
            if matches!(slot.as_str(), "无" | "None" | "none") {
                slot.clear();
            }
        }
        card
    }
}
