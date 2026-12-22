//! 公式识别：靠字体名、数学符号和上下标判断，不是模型，做不到百分之百。
//!
//! 取舍：宁可把短语误当公式留下（最多少翻几个词），也不要把公式送去翻译再排坏。
//!
//! 这里的一行是 `TextPage::chars` 的一串下标（视觉顺序），范围都是在这串里的位置。

use reader_core::TextPage;
use std::ops::Range;

/// 只用来排数学的字体（TeX、AMS、MathTime、STIX、Cambria Math 等）。
pub fn math_font(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    const PREFIX: [&str; 23] = [
        "cmmi",
        "cmsy",
        "cmex",
        "cmbsy",
        "cmmib",
        "msam",
        "msbm",
        "eufm",
        "eusm",
        "eurm",
        "rsfs",
        "wasy",
        "stmary",
        "esint",
        "mtmi",
        "mtsy",
        "mtex",
        "mathematicalpi",
        "txsy",
        "txmi",
        "pxmi",
        "rtxmi",
        "ntxmi",
    ];
    PREFIX.iter().any(|p| n.starts_with(p)) || n.starts_with("symbol") || n.contains("math") || n.contains("newtxmi") || n.contains("standardsym")
}

/// 单看字符就是数学的：希腊字母、运算符、关系符、数学字母。
fn math_char(c: char) -> bool {
    matches!(c as u32,
        0x0391..=0x03C9 | 0x03D1 | 0x03D5 | 0x03D6 | 0x03F1 | 0x03F5
        | 0x2032..=0x2034 | 0x2070..=0x209C | 0x2100..=0x214F | 0x2190..=0x21FF
        | 0x2200..=0x22FF | 0x2308..=0x230B | 0x27C0..=0x27EF | 0x2900..=0x2AFF | 0x1D400..=0x1D7FF)
        || matches!(c, '=' | '<' | '>' | '±' | '×' | '÷' | '¬' | '+')
}

/// 出现在数学字体里、但其实是正文符号的字符。
fn plain_in_math(c: char) -> bool {
    matches!(c, '•' | '∗' | '*' | '†' | '‡' | '§' | '¶' | '©' | '-' | '–' | '—' | '·' | '|' | '∼' | '~')
}

/// 两侧都要有操作数的运算符和关系符。
fn binary(c: char) -> bool {
    matches!(
        c,
        '=' | '<'
            | '>'
            | '+'
            | '−'
            | '-'
            | '×'
            | '÷'
            | '±'
            | '·'
            | '/'
            | '∗'
            | '∼'
            | '∈'
            | '∉'
            | '⊂'
            | '⊆'
            | '≤'
            | '≥'
            | '≪'
            | '≫'
            | '≈'
            | '≠'
            | '≡'
            | '∝'
            | '→'
            | '←'
            | '↦'
            | '⊕'
            | '⊗'
            | '⊙'
            | '◦'
            | '∪'
            | '∩'
            | '|'
    )
}

const FUNCTIONS: [&str; 26] = [
    "log", "ln", "exp", "max", "min", "sin", "cos", "tan", "arg", "argmax", "argmin", "sup", "inf", "lim", "det", "dim", "tr", "var", "cov", "pr", "softmax", "sigmoid", "tanh",
    "relu", "sign", "mod",
];

struct Token {
    chars: Range<usize>,
    math: bool,
    /// 可以被旁边的公式吸收：数字、运算符、括号、单个字母、函数名。
    glue: bool,
    operator: bool,
}

/// 一行，连同看它需要的字号。
struct Row<'a> {
    tp: &'a TextPage,
    line: &'a [usize],
    body: f32,
}

impl Row<'_> {
    fn ch(&self, i: usize) -> char {
        self.tp.chars[self.line[i]].c
    }
    fn small(&self, i: usize) -> bool {
        let c = &self.tp.chars[self.line[i]];
        c.size < self.body * 0.82 && !c.synthetic
    }
    /// 凭字体或字符本身就是数学。
    fn symbol(&self, i: usize) -> bool {
        let c = &self.tp.chars[self.line[i]];
        if plain_in_math(c.c) {
            return false;
        }
        let font = self.tp.styles.get(usize::from(c.style).wrapping_sub(1)).is_some_and(|s| math_font(&s.name));
        // 数学字体里的逗号句号常常就是正文标点。
        (font && !matches!(c.c, ',' | '.' | ';' | ':')) || math_char(c.c)
    }
    fn math(&self, i: usize) -> bool {
        self.symbol(i) || (self.small(i) && !plain_in_math(self.ch(i)))
    }
}

/// `line` 里的公式（在 `line` 中的位置范围），互不重叠、升序。
pub fn spans(tp: &TextPage, line: &[usize], body: f32) -> Vec<Range<usize>> {
    let row = Row { tp, line, body };
    let mut tokens: Vec<Token> = Vec::new();
    let mut at = 0;
    while at < line.len() {
        if row.ch(at).is_whitespace() {
            at += 1;
            continue;
        }
        let end = (at + 1..line.len()).find(|&i| row.ch(i).is_whitespace() || seam(tp, line, i)).unwrap_or(line.len());
        split(&row, at..end, &mut tokens);
        at = end;
    }
    absorb(&row, &mut tokens);
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut prev_math = false;
    for t in &tokens {
        if t.math {
            match out.last_mut() {
                Some(o) if prev_math => o.end = t.chars.end,
                _ => out.push(t.chars.clone()),
            }
        }
        prev_math = t.math;
    }
    out.into_iter().map(|r| trim(&row, r)).filter(|r| !r.is_empty()).collect()
}

/// 第 `i` 个字符前面是两段行拼起来的接缝，且隔着一个词距：取字时那里没有空格字符。
pub fn seam(tp: &TextPage, line: &[usize], i: usize) -> bool {
    let Some(p) = i.checked_sub(1) else { return false };
    let (a, b) = (&tp.chars[line[p]], &tp.chars[line[i]]);
    tp.line_of(line[p]) != tp.line_of(line[i]) && !a.c.is_whitespace() && !b.c.is_whitespace() && b.quad.bbox().x0 - a.quad.bbox().x1 > 0.12 * a.size
}

/// 公式旁边的数字、运算符、单字母归入公式：夹在两处公式之间的全部归入；只有一侧有公式时，
/// 运算符要带着它的另一个操作数一起归入（`F(x) − x`、`y = Wx`）。
fn absorb(row: &Row<'_>, tokens: &mut [Token]) {
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].math || !tokens[i].glue {
            i += 1;
            continue;
        }
        let end = (i..tokens.len()).find(|&k| tokens[k].math || !tokens[k].glue).unwrap_or(tokens.len());
        let left = i > 0 && tokens[i - 1].math;
        let right = end < tokens.len() && tokens[end].math;
        if left && right {
            tokens[i..end].iter_mut().for_each(|t| t.math = true);
        } else if left {
            let mut k = i;
            // 函数的自变量：`F` 后面的 `(x)`。
            let argument = row.ch(tokens[k].chars.start) == '(' && !tokens[k].operator;
            if (binary(row.ch(tokens[i - 1].chars.end - 1)) || argument) && !tokens[k].operator {
                tokens[k].math = true;
                k += 1;
            }
            while k + 1 < end && tokens[k].operator && !tokens[k + 1].operator {
                tokens[k].math = true;
                tokens[k + 1].math = true;
                k += 2;
            }
        } else if right {
            let mut k = end;
            if binary(row.ch(tokens[end].chars.start)) && !tokens[k - 1].operator {
                tokens[k - 1].math = true;
                k -= 1;
            }
            while k >= i + 2 && tokens[k - 1].operator && !tokens[k - 2].operator {
                tokens[k - 1].math = true;
                tokens[k - 2].math = true;
                k -= 2;
            }
        }
        i = end.max(i + 1);
    }
}

/// 一个不含空白的词，按需要切成公式和正文两部分。
fn split(row: &Row<'_>, w: Range<usize>, out: &mut Vec<Token>) {
    let ch = |i: usize| row.ch(i);
    let mut math: Vec<bool> = w.clone().map(|i| row.math(i)).collect();
    // “8×”“3×3”“±0.5”：只有数字和简单运算符，当正文打出来就行；旁边有公式时仍会被吸收。
    if w.clone().all(|i| (ch(i).is_ascii_digit() || "×±+=<>÷-−.,%()/".contains(ch(i))) && !row.small(i)) {
        math.fill(false);
    }
    // 小型大写（“INITIALIZATION” 的 NITIALIZATION 比首字母小一号）是正文，不是上下标。
    if w.clone().all(|i| !ch(i).is_alphabetic() || ch(i).is_uppercase())
        && w.clone().filter(|&i| row.small(i) && ch(i).is_alphabetic()).count() >= 2
        && !w.clone().any(|i| row.symbol(i))
    {
        math.fill(false);
    }
    if !math.iter().any(|m| *m) {
        let text: String = w.clone().map(ch).collect();
        let core = text.trim_matches(|c: char| ",.;:()[]{}|".contains(c));
        let operator = !core.is_empty() && core.chars().all(binary);
        let glue = core.is_empty()
            || operator
            || core.chars().all(|c| c.is_ascii_digit() || "+-−*/.,%()[]{}|·…×±=<>÷".contains(c))
            || (core.chars().count() == 1 && core.chars().all(|c| c.is_ascii_alphabetic()) && !matches!(core, "a" | "A" | "I"))
            || FUNCTIONS.contains(&core.to_ascii_lowercase().as_str());
        out.push(Token { chars: w, math: false, glue, operator });
        return;
    }
    // 词里最长的一串正文字母。
    let letter = |i: usize| ch(i).is_alphabetic() && !math[i - w.start];
    let mut i = w.start;
    let mut word: Option<Range<usize>> = None;
    while i < w.end {
        if letter(i) {
            let e = (i..w.end).find(|&k| !letter(k)).unwrap_or(w.end);
            if word.as_ref().is_none_or(|b| e - i > b.len()) {
                word = Some(i..e);
            }
            i = e;
        } else {
            i += 1;
        }
    }
    // 只有上标数字时（脚注号、文献号），两个字母的词也算词：“4To” 是脚注 4 接 “To”。
    let marks_only = w.clone().all(|i| !math[i - w.start] || (row.small(i) && (ch(i).is_ascii_digit() || matches!(ch(i), ',' | '-' | '–'))));
    let whole = |out: &mut Vec<Token>| out.push(Token { chars: w.clone(), math: true, glue: true, operator: w.clone().all(|i| binary(ch(i))) });
    let Some(word) = word.filter(|r| r.len() >= if marks_only { 2 } else { 3 }) else { return whole(out) };
    // 函数名紧跟括号（softmax(、Attention(）：整个词是公式。
    let name: String = word.clone().map(ch).collect();
    let called = word.end < w.end && ch(word.end) == '(' && math[word.end - w.start..].iter().any(|m| *m);
    if called || FUNCTIONS.contains(&name.to_ascii_lowercase().as_str()) {
        return whole(out);
    }
    // “k-means”“word¹²”“(see x”：逐段切开，只有数学那几段是公式。
    let mut i = w.start;
    while i < w.end {
        let m = math[i - w.start];
        let e = (i..w.end).find(|&k| math[k - w.start] != m).unwrap_or(w.end);
        // “152 layers—8×”里的乘号：单独的简单运算符照正文打出来，不做占位，模型才看得懂“8 倍”。
        let m = m && !(i..e).all(|k| "×±+=<>÷−".contains(ch(k)) && !row.small(k));
        out.push(Token { chars: i..e, math: m, glue: false, operator: false });
        i = e;
    }
}

/// 去掉两端属于正文的空白、逗号句号和不成对的括号。
fn trim(row: &Row<'_>, mut r: Range<usize>) -> Range<usize> {
    let ch = |i: usize| row.ch(i);
    loop {
        if r.is_empty() {
            return r;
        }
        let count = |open: char, close: char| r.clone().fold(0i32, |n, i| n + i32::from(ch(i) == open) - i32::from(ch(i) == close));
        let last = ch(r.end - 1);
        if last.is_whitespace() || matches!(last, ',' | '.' | ';' | ':' | '?' | '!') || (last == ')' && count('(', ')') < 0) || (last == ']' && count('[', ']') < 0) {
            r.end -= 1;
            continue;
        }
        let first = ch(r.start);
        if first.is_whitespace() || matches!(first, ',' | '.' | ';' | ':') || (first == '(' && count('(', ')') > 0) || (first == '[' && count('[', ']') > 0) {
            r.start += 1;
            continue;
        }
        return r;
    }
}

/// 独立成行的公式：大部分是数学，且没有几个正文单词。
pub fn display(tp: &TextPage, line: &[usize]) -> bool {
    let body = line.iter().map(|&i| &tp.chars[i]).filter(|c| !c.synthetic).map(|c| c.size).fold(0.0, f32::max);
    let spans = spans(tp, line, body);
    let ch = |i: usize| tp.chars[line[i]].c;
    let inked = |r: Range<usize>| r.filter(|&i| !ch(i).is_whitespace()).count();
    let (math, all) = (spans.iter().map(|s| inked(s.clone())).sum::<usize>(), inked(0..line.len()));
    // 识别出来的文字没有字体可看：有等号、又没有一个像样的单词，也是公式。
    let equation = (0..line.len()).any(|i| ch(i) == '=');
    if all == 0 || (math * 2 < all && !equation) {
        return false;
    }
    // 三个字母以上、带元音的才算单词：识别出来的 “Wsx” 是 W 带下标 s 乘 x。
    let (mut words, mut run) = (0, String::new());
    for i in 0..=line.len() {
        if i < line.len() && ch(i).is_alphabetic() && !spans.iter().any(|s| s.contains(&i)) {
            run.push(ch(i).to_ascii_lowercase());
        } else {
            words += usize::from(run.chars().count() >= 3 && run.contains(['a', 'e', 'i', 'o', 'u', 'y']));
            run.clear();
        }
    }
    words <= usize::from(math * 2 >= all)
}

/// 伪代码的一行（`Require:`、`while … do`、`x ← …`），和独立公式一样原样保留。
pub fn pseudocode(tp: &TextPage, line: &[usize]) -> bool {
    let text: String = line.iter().map(|&i| tp.chars[i].c).collect();
    let text = text.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == ':' || c == ' ');
    if ["Require:", "Ensure:", "Input:", "Output:", "Require ", "Ensure ", "end while", "end for", "end if", "end function", "end procedure"].iter().any(|w| text.starts_with(w)) {
        return true;
    }
    let words = text.split_whitespace().count();
    let first = text.split_whitespace().next().unwrap_or("");
    if ["while", "for", "if", "else", "repeat", "until", "return", "function", "procedure"].contains(&first)
        && (words <= 4 || text.ends_with(" do") || text.ends_with(" then"))
        && !text.ends_with(['.', ','])
    {
        return true;
    }
    // 赋值语句：箭头左边很短，不会是正文里的一句话。
    text.split_once(['←', '⟵']).is_some_and(|(left, _)| left.split_whitespace().count() <= 3)
}
