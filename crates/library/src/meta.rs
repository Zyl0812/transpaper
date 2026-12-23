//! 文献信息：标题、作者、刊物、年份和编号。
//!
//! 先在本地从首页找编号和“引用格式”（`sheet`），有编号就向登记机构查一次（`online`），两边核对后
//! 合并。查到的标题在首页上找不到的一律不用：首页上的编号也可能属于别的文献。用户改过的不再自动覆盖。

pub mod online;
pub mod sheet;

use crate::log::{Log, Record};
use crate::{config, now};
use online::Miss;
use serde::{Deserialize, Serialize};
use sheet::Sheet;
use transpaper_engine::session::Session;

/// 一篇最多查几个编号：首页上排在后面的多半是引用的文献。
const TRIES: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// 不像论文，或者什么都没认出来。
    #[default]
    Unknown,
    /// 只有 PDF 自己的说法，或者和查到的对不上、不全。
    Pending,
    /// 登记机构的记录和首页一致。
    Verified,
    /// 用户填写或确认过。
    Manual,
}

/// 认文件只看 `hash`（内容哈希），和批注一样。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub hash: String,
    pub state: State,
    /// 登记机构给的类型，如 `article-journal`。
    pub kind: String,
    pub title: String,
    /// 西文名写作“姓, 名”，中文名照写。
    pub authors: Vec<String>,
    /// 期刊、会议或出版者。
    pub venue: String,
    pub year: String,
    pub volume: String,
    pub issue: String,
    pub pages: String,
    pub doi: String,
    pub arxiv: String,
    /// 没查成（断网、对方限流），下次打开再查。
    pub retry: bool,
    pub updated: String,
}

impl Record for Meta {
    fn id(&self) -> String {
        self.hash.clone()
    }
}

impl Meta {
    /// 列表里的一行，如“He 等 · 2016 · CVPR”。
    pub fn brief(&self) -> String {
        let who = self.authors.first().map(|a| if self.authors.len() > 1 { format!("{} 等", family(a)) } else { family(a).to_string() });
        [who.unwrap_or_default(), self.year.clone(), self.venue.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// 首页的搜索框也找这些。`query` 已经是小写。
    pub fn mentions(&self, query: &str) -> bool {
        self.authors.iter().chain([&self.title, &self.venue, &self.year, &self.doi, &self.arxiv]).any(|t| t.to_lowercase().contains(query))
    }

    fn complete(&self) -> bool {
        !self.title.is_empty() && !self.authors.is_empty() && !self.year.is_empty()
    }
}

/// “He, Kaiming” 和 “Kaiming He” 都取 He；中文名整个用。
fn family(name: &str) -> &str {
    match name.split_once(',') {
        Some((family, _)) => family.trim(),
        None if han(name) => name,
        None => name.rsplit(' ').next().unwrap_or(name),
    }
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0x20000..=0x3ffff)
}

pub(crate) fn han(s: &str) -> bool {
    s.chars().any(is_han)
}

/// 文献的编号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Id {
    Doi(String),
    Arxiv(String),
}

impl Id {
    /// 用户粘贴的编号或网址。
    pub fn parse(text: &str) -> Option<Id> {
        let text = sheet::tidy(text);
        sheet::arxiv(&text).map(Id::Arxiv).or_else(|| sheet::dois(&text).into_iter().next().map(Id::Doi))
    }

    fn note(&self, m: &mut Meta) {
        match self {
            Id::Doi(d) => m.doi = d.clone(),
            Id::Arxiv(a) => m.arxiv = a.clone(),
        }
    }
}

/// 读首页并识别；会切分首页、可能识别扫描图和联网，放在后台线程调用。`online` 为假时只看 PDF 自己。
pub fn identify(s: &Session, online: bool) -> Meta {
    let sheet = Sheet::read(s);
    let mut own = sheet.own();
    // 一个字都没有的多半是扫描件，这次没能识别；以后装上识别模型再试。
    let mut retry = sheet.blank();
    // 首页印着、但没能核对的编号：留给用户看。
    let mut printed = None;
    for id in sheet.ids().into_iter().take(TRIES) {
        if !online {
            printed.get_or_insert(id);
            // 以后允许联网了再查。
            retry = true;
            break;
        }
        match online::fetch(&id) {
            Ok(got) if sheet.shows(&got.title) => return finish(s, merge(own, got, &id)),
            Ok(got) => tracing::info!("{id:?} 是另一篇：{}", got.title),
            Err(Miss::Unknown) => {}
            Err(Miss::Unsupported) => drop(printed.get_or_insert(id)),
            Err(Miss::Offline(e)) => {
                tracing::info!("查不了 {id:?}：{e}");
                printed.get_or_insert(id);
                retry = true;
            }
        }
    }
    if let Some(id) = printed {
        id.note(&mut own);
    }
    own.state = if !sheet.paper() && own.doi.is_empty() && own.arxiv.is_empty() { State::Unknown } else { State::Pending };
    finish(s, Meta { retry, ..own })
}

/// 按用户给的编号查。第二个值：查到的标题和这份 PDF 对得上。
pub fn look_up(s: &Session, id: &Id) -> Result<(Meta, bool), String> {
    let got = online::fetch(id).map_err(|e| e.to_string())?;
    let sheet = Sheet::read(s);
    // 对不上时不掺进首页的内容：那可能是另一篇。
    let same = sheet.shows(&got.title);
    let own = if same { sheet.own() } else { Meta::default() };
    Ok((finish(s, merge(own, got, id)), same))
}

fn finish(s: &Session, m: Meta) -> Meta {
    Meta { hash: s.hash().into(), updated: now(), ..m }
}

/// `got` 来自登记机构，`own` 来自首页。中文期刊在登记机构那里常常只有英文，或者作者不全，用首页的补。
fn merge(own: Meta, got: Meta, id: &Id) -> Meta {
    let mut m = got.clone();
    let better = |own: &str, got: &str| !own.is_empty() && (got.is_empty() || han(own) && !han(got));
    if better(&own.title, &got.title) {
        m.title = own.title;
    }
    if better(&own.venue, &got.venue) {
        m.venue = own.venue;
    }
    let latin = !got.authors.iter().any(|a| han(a));
    let mut agree = true;
    if got.authors.is_empty() || own.authors.iter().any(|a| han(a)) && (latin || own.authors.len() > got.authors.len()) {
        // 首页的作者是按版面认的，和登记的对一下：中文比名字，拼音比人数；只登记了一个人时人数说明不了什么。
        agree = if latin { got.authors.len() < 2 || got.authors.len() == own.authors.len() } else { got.authors.iter().all(|a| own.authors.contains(a)) };
        m.authors = own.authors;
    }
    agree &= own.year.is_empty() || got.year.is_empty() || own.year == got.year;
    for (mine, theirs) in [(&mut m.year, own.year), (&mut m.volume, own.volume), (&mut m.issue, own.issue)] {
        if mine.is_empty() {
            *mine = theirs;
        }
    }
    // 中信所只登记起始页。
    if m.pages.is_empty() || own.pages.split('-').next() == Some(&m.pages) {
        m.pages = if own.pages.is_empty() { m.pages } else { own.pages };
    }
    // 正式发表的编号和预印本的编号可以都有。
    m.arxiv = own.arxiv;
    id.note(&mut m);
    m.state = if agree && m.complete() { State::Verified } else { State::Pending };
    m
}

pub struct Metas(Log<Meta>);

impl Metas {
    pub fn open() -> Metas {
        Metas(Log::open(config::data_dir().join("metadata.jsonl")))
    }

    pub fn get(&self, hash: &str) -> Option<&Meta> {
        self.0.get(hash)
    }

    /// 要不要识别：没认过，或者上次没查成。
    pub fn wanted(&self, hash: &str) -> bool {
        self.get(hash).is_none_or(|m| m.retry && m.state != State::Manual)
    }

    /// 存自动识别的结果。识别期间用户可能已经自己填好了，那就不动。
    pub fn found(&mut self, m: Meta) -> std::io::Result<()> {
        self.0.refresh();
        if self.wanted(&m.hash) { self.0.put(m) } else { Ok(()) }
    }

    /// 存用户确认过的内容。
    pub fn confirm(&mut self, m: Meta) -> std::io::Result<()> {
        self.0.put(Meta { state: State::Manual, retry: false, updated: now(), ..m })
    }
}
