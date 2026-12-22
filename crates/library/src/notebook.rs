//! 批注和生词本。和译文缓存不同，这是用户自己攒下的东西，放在 `%APPDATA%`，清缓存不会丢。
//!
//! 批注记的是原文在左栏的矩形：文件内容不变它就不变，换模型、换排版都不影响；右栏的位置每次由
//! 对应关系现算。记录里的页码都从 1 开始，和界面、导出的一致。

use crate::log::{Log, Record};
use reader_core::Rect;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use transpaper_engine::cache;
use transpaper_engine::translate::lookup::Card;

/// 来自哪份 PDF。认文件只看 `hash`（内容哈希），标题和路径是给人看的。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub hash: String,
    pub title: String,
    pub path: PathBuf,
}

impl Source {
    pub fn new(path: &Path, hash: &str) -> Source {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
        Source { hash: hash.into(), title: path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), path }
    }
}

/// 生词的一处出现。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Example {
    pub sentence: String,
    pub translation: String,
    /// 这个词在这句话里的意思。
    pub context: String,
    pub source: Option<Source>,
    pub page: Option<usize>,
}

/// 一个词一条，在不同地方遇到就多一个例句。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Word {
    pub word: String,
    pub phonetic: String,
    pub class: String,
    pub meaning: String,
    pub note: String,
    pub tags: Vec<String>,
    pub examples: Vec<Example>,
    pub created: String,
    pub updated: String,
}

/// 大小写、空白不同算同一个词。
pub fn key(word: &str) -> String {
    word.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

impl Record for Word {
    fn id(&self) -> String {
        key(&self.word)
    }
}

impl Word {
    /// 由查词结果生成。`left` 表示划的是英文；划中文时词条用模型对上的英文。
    pub fn looked_up(picked: &str, left: bool, card: &Card, example: Example) -> Word {
        let word = if left || card.counterpart.is_empty() { picked } else { &card.counterpart };
        Word {
            word: word.trim().into(),
            phonetic: card.phonetic.clone(),
            class: card.class.clone(),
            meaning: if card.meaning.is_empty() && !left { picked.into() } else { card.meaning.clone() },
            examples: vec![Example { context: card.context.clone(), ..example }],
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
}

impl Color {
    pub const ALL: [Color; 4] = [Color::Yellow, Color::Green, Color::Blue, Color::Pink];

    pub fn name(self) -> &'static str {
        ["黄", "绿", "蓝", "粉"][self as usize]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: String,
    pub source: Source,
    pub page: usize,
    pub rects: Vec<Rect>,
    /// 原文；`translation` 是对应的译文，只选了一个短语时就是那个短语。
    pub quote: String,
    pub translation: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub color: Color,
    pub created: String,
    pub updated: String,
}

impl Record for Annotation {
    fn id(&self) -> String {
        self.id.clone()
    }
}

impl Annotation {
    pub fn new(source: Source, page: usize, rects: Vec<Rect>, quote: String, translation: String, color: Color) -> Annotation {
        let now = crate::now();
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let id = cache::file_hash(format!("{}/{page}/{rects:?}/{nanos}", source.hash).as_bytes())[..12].to_string();
        Annotation { id, source, page, rects, quote, translation, note: String::new(), color, created: now.clone(), updated: now }
    }
}

pub struct Notebook {
    pub words: Log<Word>,
    pub notes: Log<Annotation>,
}

impl Notebook {
    pub fn open() -> Notebook {
        let dir = crate::config::data_dir();
        Notebook { words: Log::open(dir.join("vocabulary.jsonl")), notes: Log::open(dir.join("annotations.jsonl")) }
    }

    /// 读入别的进程写的改动。
    pub fn refresh(&mut self) -> bool {
        self.words.refresh() | self.notes.refresh()
    }

    /// 收一个词。已经有的保留原来的释义、标签和备注，只补空缺、加例句。
    pub fn collect(&mut self, new: Word) -> std::io::Result<()> {
        self.words.refresh();
        let now = crate::now();
        let word = match self.words.get(&new.id()) {
            None => Word { created: now.clone(), updated: now, ..new },
            Some(old) => {
                let mut w = old.clone();
                for (slot, value) in [(&mut w.phonetic, new.phonetic), (&mut w.class, new.class), (&mut w.meaning, new.meaning), (&mut w.note, new.note)] {
                    if slot.is_empty() {
                        *slot = value;
                    }
                }
                for t in new.tags {
                    if !w.tags.contains(&t) {
                        w.tags.push(t);
                    }
                }
                for e in new.examples {
                    if !w.examples.iter().any(|x| x.sentence == e.sentence) {
                        w.examples.push(e);
                    }
                }
                w.updated = now;
                w
            }
        };
        self.words.put(word)
    }
}
