//! 译文和查词结果的本地缓存：按文件哈希分目录，只追加的 JSONL。
//!
//! 键包含模型和提示词版本，换模型不会读到旧译文，换回来还在。写到一半断电最多坏最后一行，
//! 读取时跳过。

use crate::segment::Unit;
use crate::translate::{self, lookup::Card};
use crate::typeset::Target;
use serde::{Serialize, de::DeserializeOwned};
use std::collections::HashMap;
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

pub struct Cache {
    units: Table<Vec<Target>>,
    cards: Table<Card>,
}

impl Cache {
    /// `file` 是 PDF 内容的哈希（`file_hash`），改名、移动都认得。
    pub fn open(root: &Path, file: &str) -> Cache {
        let dir = root.join(file);
        Cache { units: Table::open(dir.join("translations.jsonl")), cards: Table::open(dir.join("lookups.jsonl")) }
    }
    pub fn unit(&self, model: &str, u: &Unit) -> Option<Vec<Target>> {
        self.units.get(&unit_key(model, u))
    }
    pub fn put_unit(&self, model: &str, u: &Unit, targets: &[Target]) {
        self.units.put(unit_key(model, u), targets.to_vec());
    }
    pub fn card(&self, key: &str) -> Option<Card> {
        self.cards.get(key)
    }
    pub fn put_card(&self, key: String, card: &Card) {
        self.cards.put(key, card.clone());
    }
}

fn unit_key(model: &str, u: &Unit) -> String {
    let mut h = blake3::Hasher::new();
    h.update(format!("unit/{}/zh-CN/{model}", translate::VERSION).as_bytes());
    for s in &u.sentences {
        h.update(b"\n");
        h.update(s.text.as_bytes());
    }
    short(&h)
}

/// `paired` 表示查的时候有对应的译句；没有译句时答案里的“对应”是模型自拟的，两种不能混用。
pub fn card_key(model: &str, source: &str, picked: &str, picked_is_source: bool, paired: bool) -> String {
    let kind = if paired { "card" } else { "gloss" };
    let mut h = blake3::Hasher::new();
    h.update(format!("{kind}/{}/zh-CN/{model}/{picked_is_source}\n{source}\n{picked}", translate::VERSION).as_bytes());
    short(&h)
}

fn short(h: &blake3::Hasher) -> String {
    h.finalize().to_hex()[..32].to_string()
}

pub fn file_hash(bytes: &[u8]) -> String {
    short(blake3::Hasher::new().update(bytes))
}
