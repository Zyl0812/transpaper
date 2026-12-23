//! 译文和查词结果的本地缓存：按文件哈希分目录，只追加的 JSONL。
//!
//! 键包含模型和提示词版本，换模型不会读到旧译文，换回来还在。写到一半断电最多坏最后一行，
//! 读取时跳过。

use crate::segment::Unit;
use crate::translate::{self, lookup::Card};
use crate::typeset::Target;
use serde::Serialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct Table<V> {
    path: PathBuf,
    rows: Mutex<HashMap<String, V>>,
}

impl<V: Serialize + DeserializeOwned + Clone> Table<V> {
    fn open(path: PathBuf) -> Self {
        let rows = std::fs::read_to_string(&path).unwrap_or_default().lines().filter_map(|l| serde_json::from_str::<(String, V)>(l).ok()).collect();
        Table { path, rows: Mutex::new(rows) }
    }
    fn get(&self, key: &str) -> Option<V> {
        self.rows.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned()
    }
    fn put(&self, key: String, value: V) {
        // 持锁写文件：几个翻译线程的行不会交错。
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut line) = serde_json::to_string(&(&key, &value)) {
            line.push('\n');
            let done = self
                .path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?.write_all(line.as_bytes()));
            if let Err(e) = done {
                tracing::warn!("写缓存失败 {}：{e}", self.path.display());
            }
        }
        rows.insert(key, value);
    }
}

/// 切分规则改动后加一：旧的页面记录里的段落对不上了。
const CUT: u32 = 1;

pub struct Cache {
    units: Table<Vec<Target>>,
    cards: Table<Card>,
    /// 每页有哪些要译的段落（`digest`），用来算翻译进度。
    cuts: Table<Vec<String>>,
}

impl Cache {
    /// `file` 是 PDF 内容的哈希（`file_hash`），改名、移动都认得。
    pub fn open(root: &Path, file: &str) -> Cache {
        let dir = root.join(file);
        Cache { units: Table::open(dir.join("translations.jsonl")), cards: Table::open(dir.join("lookups.jsonl")), cuts: Table::open(dir.join("pages.jsonl")) }
    }
    pub fn unit(&self, model: &str, u: &Unit) -> Option<Vec<Target>> {
        self.units.get(&unit_key(model, &digest(u)))
    }
    pub fn put_unit(&self, model: &str, u: &Unit, targets: &[Target]) {
        self.units.put(unit_key(model, &digest(u)), targets.to_vec());
    }
    /// 这一页切分过，记下它的段落了没有。
    pub fn counted(&self, page: usize) -> bool {
        self.cuts.get(&cut_key(page)).is_some()
    }
    pub fn count(&self, page: usize, units: &[Unit]) {
        let units: Vec<String> = units.iter().map(digest).collect();
        if self.cuts.get(&cut_key(page)).as_ref() != Some(&units) {
            self.cuts.put(cut_key(page), units);
        }
    }
    pub fn card(&self, key: &str) -> Option<Card> {
        self.cards.get(key)
    }
    pub fn put_card(&self, key: String, card: &Card) {
        self.cards.put(key, card.clone());
    }
}

/// 不经过 `Cache` 直接看一份文档：译好的段落（`unit_key`）和每页的段落。
pub(crate) fn survey(root: &Path, file: &str) -> (HashSet<String>, HashMap<String, Vec<String>>) {
    let read = |name: &str| std::fs::read_to_string(root.join(file).join(name)).unwrap_or_default();
    let done = read("translations.jsonl").lines().filter_map(|l| serde_json::from_str::<(String, IgnoredAny)>(l).ok()).map(|r| r.0).collect();
    let cuts = read("pages.jsonl").lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    (done, cuts)
}

pub(crate) fn cut_key(page: usize) -> String {
    format!("{CUT}/{page}")
}

/// 一段原文的指纹，和模型无关。
fn digest(u: &Unit) -> String {
    let mut h = blake3::Hasher::new();
    for s in &u.sentences {
        h.update(b"\n");
        h.update(s.text.as_bytes());
    }
    short(&h)
}

pub(crate) fn unit_key(model: &str, digest: &str) -> String {
    short(blake3::Hasher::new().update(format!("unit/{}/zh-CN/{model}\n{digest}", translate::VERSION).as_bytes()))
}

/// `paired` 表示查的时候有对应的译句；没有译句时答案里的“对应”是模型自拟的，两种不能混用。
pub fn card_key(model: &str, source: &str, picked: &str, picked_is_source: bool, paired: bool) -> String {
    let kind = if paired { "card" } else { "gloss" };
    let mut h = blake3::Hasher::new();
    h.update(format!("{kind}/{}/zh-CN/{model}/{picked_is_source}\n{source}\n{picked}", translate::lookup::VERSION).as_bytes());
    short(&h)
}

fn short(h: &blake3::Hasher) -> String {
    h.finalize().to_hex()[..32].to_string()
}

pub fn file_hash(bytes: &[u8]) -> String {
    short(blake3::Hasher::new().update(bytes))
}
