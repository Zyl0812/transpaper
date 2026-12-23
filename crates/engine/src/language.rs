//! 判断一份文档是不是英文：只看打开后有没有必要自动翻译，不求认出具体是哪种语言。

use reader_core::Document;

/// 最多看几页、看够多少个词就下结论。封面和目录常常没几个词，所以不能只看第一页。
const PAGES: usize = 10;
const ENOUGH: usize = 600;
/// 词数比这还少就先不下结论（扫描件识别之前、整页是图的封面）。
const LEAST: usize = 20;

/// 英文里到处都是、别的拉丁字母语言里几乎没有的词。
const COMMON: [&str; 12] = ["the", "of", "and", "to", "is", "that", "for", "with", "are", "this", "by", "from"];

/// 从 `from` 页起往后看几页；文字太少、看不出来时返回 `None`。
pub fn english(doc: &Document, from: usize) -> Option<bool> {
    let mut t = Tally::default();
    for page in (from..doc.page_count()).take(PAGES) {
        if let Ok(tp) = doc.text_page(page) {
            t.add(&tp.text());
        }
        if t.words + t.wide >= ENOUGH {
            break;
        }
    }
    t.verdict()
}

#[derive(Default)]
struct Tally {
    /// 拉丁字母的词，以及其中的英文常用词。
    words: usize,
    common: usize,
    /// 汉字、假名、谚文，一个字算一个词。
    wide: usize,
}

impl Tally {
    fn add(&mut self, text: &str) {
        self.wide += text.chars().filter(|c| wide(*c)).count();
        for w in text.split(|c: char| !c.is_alphabetic() || wide(c)).filter(|w| w.chars().count() > 1) {
            self.words += 1;
            self.common += usize::from(COMMON.iter().any(|c| w.eq_ignore_ascii_case(c)));
        }
    }

    fn verdict(&self) -> Option<bool> {
        // 英文正文里常用词约占四分之一；公式、表格多的论文和幻灯片会低一些。
        (self.words + self.wide >= LEAST).then_some(self.wide * 4 < self.words && self.common * 20 >= self.words)
    }
}

fn wide(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}')
}

/// 这段文字以汉字、假名、谚文为主：不是要查的外语。
pub fn mostly_wide(text: &str) -> bool {
    let mut t = Tally::default();
    t.add(text);
    t.wide > t.words
}
