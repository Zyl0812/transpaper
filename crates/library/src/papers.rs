//! 打开过的论文，首页列的就是它。和批注、生词本一样只追加，不受缓存清理影响。

use crate::log::{Log, Record};
use crate::{config, now};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// 认文件只看 `hash`（内容哈希）：移动、改名后再打开还是同一条。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paper {
    pub hash: String,
    pub path: PathBuf,
    /// 文献名；认不出来时为空，用文件名代替。
    pub title: String,
    pub pages: usize,
    /// 上次打开的时间；从旧版的最近列表导入的没有。
    pub opened: String,
    /// 上次读到的位置：第几页（从 1 开始，0 表示没读过），视口上沿在这页的几分之几。
    pub page: usize,
    pub offset: f32,
    /// 读过的页，如 `1-5,8`。
    pub seen: String,
}

impl Record for Paper {
    fn id(&self) -> String {
        self.hash.clone()
    }
}

impl Paper {
    pub fn file_name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// 显示用的名字。
    pub fn name(&self) -> String {
        if self.title.is_empty() { self.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { self.title.clone() }
    }

    /// 读过的页，从 0 开始。
    pub fn seen(&self) -> BTreeSet<usize> {
        let range = |r: &str| {
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            Some(a.parse::<usize>().ok()?.checked_sub(1)?..b.parse::<usize>().ok()?.min(self.pages))
        };
        self.seen.split(',').filter_map(range).flatten().collect()
    }

    /// 已阅读百分之几；读过一页就不会是 0，没读完不会是 100。
    pub fn read(&self) -> u8 {
        match (self.seen().len(), self.pages) {
            (0, _) | (_, 0) => 0,
            (n, all) if n >= all => 100,
            (n, all) => (n * 100 / all).clamp(1, 99) as u8,
        }
    }

    /// 上次打开的时间，写成“今天 15:04”这样；没有时间时返回空。
    pub fn when(&self) -> String {
        let (Some(day), Some(time)) = (self.opened.get(..10), self.opened.get(11..16)) else { return String::new() };
        let today = jiff::ZonedDateTime::now();
        let is = |d: &jiff::ZonedDateTime| d.strftime("%Y-%m-%d").to_string() == day;
        if is(&today) {
            format!("今天 {time}")
        } else if today.yesterday().is_ok_and(|d| is(&d)) {
            format!("昨天 {time}")
        } else if day.get(..4) == Some(&*today.strftime("%Y").to_string()) {
            day[5..].to_string()
        } else {
            day.to_string()
        }
    }
}

pub struct Papers(Log<Paper>);

impl Papers {
    pub fn open() -> Papers {
        Papers(Log::open(file()))
    }

    /// 还没有这份列表：第一次用带首页列表的版本。
    pub fn fresh() -> bool {
        !file().exists()
    }

    /// 最近打开的在前。
    pub fn list(&self) -> Vec<Paper> {
        let mut out: Vec<Paper> = self.0.rows().iter().rev().cloned().collect();
        out.sort_by(|a, b| b.opened.cmp(&a.opened));
        out
    }

    pub fn get(&self, hash: &str) -> Option<&Paper> {
        self.0.get(hash)
    }

    pub fn opened(&mut self, hash: &str, path: &Path, pages: usize) -> std::io::Result<()> {
        self.0.refresh();
        // 同一个文件内容变了（重新编译过的论文）：旧的那条不再有对应的文件。
        let stale: Vec<String> = self.0.rows().iter().filter(|p| p.path == path && p.hash != hash).map(|p| p.hash.clone()).collect();
        for old in stale {
            self.0.remove(&old)?;
        }
        let known = self.get(hash).cloned().unwrap_or_default();
        self.0.put(Paper { hash: hash.into(), path: path.into(), pages, opened: now(), ..known })
    }

    pub fn named(&mut self, hash: &str, title: &str) -> std::io::Result<()> {
        match self.get(hash).cloned() {
            Some(p) if p.title != title => self.0.put(Paper { title: title.into(), ..p }),
            _ => Ok(()),
        }
    }

    /// 记下读到哪了。已经从列表里移除的不再加回来。
    pub fn reading(&mut self, hash: &str, (page, offset): (usize, f32), seen: &BTreeSet<usize>) -> std::io::Result<()> {
        let Some(old) = self.get(hash).cloned() else { return Ok(()) };
        let new = Paper { page: page + 1, offset, seen: ranges(seen), ..old.clone() };
        if new == old { Ok(()) } else { self.0.put(new) }
    }

    /// 导入旧版的最近列表；已有的不动。
    pub fn import(&mut self, paper: Paper) -> std::io::Result<()> {
        self.0.refresh();
        let known = self.0.rows().iter().any(|p| p.hash == paper.hash || p.path == paper.path);
        if known { Ok(()) } else { self.0.put(paper) }
    }

    /// 只从列表里去掉，不删文件、批注和译文。
    pub fn remove(&mut self, hash: &str) -> std::io::Result<()> {
        self.0.remove(hash).map(drop)
    }
}

fn ranges(pages: &BTreeSet<usize>) -> String {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for p in pages.iter().map(|p| p + 1) {
        match out.last_mut() {
            Some(r) if r.1 + 1 == p => r.1 = p,
            _ => out.push((p, p)),
        }
    }
    out.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") }).collect::<Vec<_>>().join(",")
}

fn file() -> PathBuf {
    config::data_dir().join("papers.jsonl")
}
