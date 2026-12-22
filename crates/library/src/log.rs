//! 只追加的 JSONL 表：每行是一次写入（`{"id":…,"row":…}`），`row` 为空表示删除，后写的算数。
//!
//! 窗口和命令行可能同时在写。追加写一整行由系统保证不交错，所以不用锁；各自按已读到的位置
//! 往后补读，就能看到对方的改动。误删也能从文件里找回。

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

pub trait Record: Serialize + DeserializeOwned {
    fn id(&self) -> String;
}

#[derive(Serialize, Deserialize)]
struct Line<T> {
    id: String,
    row: Option<T>,
}

pub struct Log<T> {
    path: PathBuf,
    /// 按首次加入的先后。
    rows: Vec<T>,
    /// 已经读进来的字节数，总停在行尾。
    read: u64,
}

impl<T: Record> Log<T> {
    pub fn open(path: PathBuf) -> Log<T> {
        let mut log = Log { path, rows: Vec::new(), read: 0 };
        log.refresh();
        log
    }

    pub fn rows(&self) -> &[T] {
        &self.rows
    }

    pub fn get(&self, id: &str) -> Option<&T> {
        self.rows.iter().find(|r| r.id() == id)
    }

    /// 读入上次之后追加的行；有变化时返回 `true`。
    pub fn refresh(&mut self) -> bool {
        let Ok(mut file) = std::fs::File::open(&self.path) else {
            let had = !self.rows.is_empty();
            (self.rows, self.read) = (Vec::new(), 0);
            return had;
        };
        let len = file.metadata().map_or(0, |m| m.len());
        if len < self.read {
            // 文件被换掉或清空了，从头读。
            (self.rows, self.read) = (Vec::new(), 0);
        }
        let mut new = Vec::new();
        if len == self.read || file.seek(SeekFrom::Start(self.read)).is_err() || file.read_to_end(&mut new).is_err() {
            return false;
        }
        // 最后半行可能还没写完，留到下次。
        let Some(end) = new.iter().rposition(|b| *b == b'\n') else { return false };
        self.read += end as u64 + 1;
        for line in new[..end].split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            match serde_json::from_slice::<Line<T>>(line) {
                Ok(l) => self.apply(l),
                Err(e) => tracing::warn!("{} 有一行读不懂，跳过：{e}", self.path.display()),
            }
        }
        true
    }

    fn apply(&mut self, l: Line<T>) {
        let at = self.rows.iter().position(|r| r.id() == l.id);
        match (at, l.row) {
            (Some(i), Some(row)) => self.rows[i] = row,
            (None, Some(row)) => self.rows.push(row),
            (Some(i), None) => drop(self.rows.remove(i)),
            (None, None) => {}
        }
    }

    pub fn put(&mut self, row: T) -> std::io::Result<()> {
        self.append(Line { id: row.id(), row: Some(row) })
    }

    /// 没有这一条时返回 `false`。
    pub fn remove(&mut self, id: &str) -> std::io::Result<bool> {
        self.refresh();
        if self.get(id).is_none() {
            return Ok(false);
        }
        self.append(Line { id: id.into(), row: None }).map(|()| true)
    }

    fn append(&mut self, line: Line<T>) -> std::io::Result<()> {
        self.refresh();
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        let mut bytes = serde_json::to_vec(&line)?;
        // 上次断电留下的半行：先补一个换行，坏的只是那半行。
        if file.metadata()?.len() > self.read {
            bytes.insert(0, b'\n');
        }
        bytes.push(b'\n');
        file.write_all(&bytes)?;
        self.refresh();
        Ok(())
    }
}
