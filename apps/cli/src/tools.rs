//! 给 agent 和脚本的功能，一张表：名字、说明、参数、实现。命令行和 MCP 都从这里取。
//!
//! 数据和窗口共用同一份文件；改完通知窗口重读，正开着的界面会立刻更新。

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use transpaper_engine::align;
use transpaper_engine::cache::file_hash;
use transpaper_engine::provider::Provider;
use transpaper_engine::session::{Session, Status};
use transpaper_library::config::{self, Config};
use transpaper_library::export::{self, Format};
use transpaper_library::log::Record;
use transpaper_library::meta::{Metas, State};
use transpaper_library::notebook::{Annotation, Color, Example, Notebook, Source, Word, key};
use transpaper_library::papers::Papers;
use transpaper_library::{app, now};

/// 一次最多读几页：再多，结果会把 agent 的上下文塞满。
const PAGES: usize = 10;

/// 对用户数据做什么；agent 据此决定要不要先问用户。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Reads,
    /// 只添加，不动已有的内容。
    Adds,
    /// 会改掉、删掉或覆盖已有的内容。
    Changes,
}

pub struct Tool {
    pub name: &'static str,
    pub about: &'static str,
    pub schema: Value,
    pub effect: Effect,
    /// 会请求翻译模型。
    pub online: bool,
    run: fn(Value) -> Result<Value, String>,
}

impl Tool {
    pub fn call(&self, args: Map<String, Value>) -> Result<Value, String> {
        (self.run)(Value::Object(args))
    }
}

pub fn all() -> Vec<Tool> {
    let text = |d: &str| json!({"type": "string", "description": d});
    let texts = |d: &str| json!({"type": "array", "items": {"type": "string"}, "description": d});
    let flag = |d: &str| json!({"type": "boolean", "description": d});
    let page = || json!({"type": "integer", "minimum": 1, "description": "页码，从 1 开始"});
    let color = || json!({"type": "string", "enum": ["yellow", "green", "blue", "pink"], "description": "高亮颜色"});
    let object = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required, "additionalProperties": false});
    let document = "PDF 的路径；已经打开过的也可以写标题的一部分";
    let word_filters = || json!({"document": text("只要出自这份 PDF 的"), "tag": text("只要带这个标签的"), "query": text("在单词、释义、例句、备注里找"), "since": text("只要这一天及以后加入的，如 2026-12-01")});
    let note_filters =
        || json!({"document": text("只要这份 PDF 的"), "query": text("在原文、译文、批注里找"), "color": color(), "since": text("只要这一天及以后加的，如 2026-12-01")});
    let with = |mut a: Value, b: Value| {
        if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
            a.extend(b);
        }
        a
    };
    let output = |formats: &str| json!({"path": text(&format!("写到哪个文件，按扩展名定格式：{formats}。不给就把内容直接返回")), "format": text("不给 path 时用的格式，默认 md"), "overwrite": flag("文件已存在时覆盖，默认不覆盖")});
    let example = object(
        json!({"sentence": text("例句（英文）"), "translation": text("例句的译文"), "context": text("这个词在这句话里的意思"), "document": text(document), "page": page()}),
        &["sentence"],
    );
    let word = object(
        json!({
            "word": text("单词或短语；已在生词本里的（不分大小写）就是修改它"),
            "rename": text("把词条改成这个写法"),
            "phonetic": text("音标"), "class": text("词性"), "meaning": text("中文释义"), "note": text("备注"),
            "tags": texts("标签，整个替换；给空数组就是清空"),
            "example": example,
        }),
        &["word"],
    );
    let edit = object(json!({"id": text("批注的 id"), "note": text("批注文字，整个替换"), "color": color()}), &["id"]);
    vec![
        Tool {
            name: "list_documents",
            about: "最近打开的、以及有批注或生词的 PDF：路径、标题、文献信息（作者、刊物、年份、编号）、批注数和生词数。",
            schema: object(json!({}), &[]),
            effect: Effect::Reads,
            online: false,
            run: documents,
        },
        Tool {
            name: "read_pages",
            about: "逐句读 PDF 的原文和译文。默认只给已经翻译过的译文，不联网；translate 为真时把没翻译的翻出来（花用户的模型额度）。",
            schema: object(
                json!({"document": text(document), "pages": text(&format!("如 3 或 1-5，默认第 1 页，一次最多 {PAGES} 页")), "translate": flag("没有译文的页现在就翻译，默认否")}),
                &["document"],
            ),
            effect: Effect::Reads,
            online: true,
            run: read,
        },
        Tool {
            name: "list_words",
            about: "列出生词本：释义、标签、备注、例句和出处。",
            schema: object(word_filters(), &[]),
            effect: Effect::Reads,
            online: false,
            run: |a| {
                let list = Library::open();
                let list = list.words(&args(a)?)?;
                Ok(json!({"count": list.len(), "words": list}))
            },
        },
        Tool {
            name: "save_words",
            about: "批量加入或修改生词：没有的加入，已有的只改给出的字段。整理生词本（分类打标签、补释义、写备注）用它。",
            schema: object(json!({"words": {"type": "array", "items": word, "description": "要加入或修改的词"}}), &["words"]),
            effect: Effect::Changes,
            online: false,
            run: save_words,
        },
        Tool {
            name: "remove_words",
            about: "从生词本删除。",
            schema: object(json!({"words": texts("要删除的单词")}), &["words"]),
            effect: Effect::Changes,
            online: false,
            run: remove_words,
        },
        Tool {
            name: "export_words",
            about: "导出生词本：csv 用 Excel 打开，md 放进笔记，txt 导入 Anki，json 给程序。可以只导出一部分。",
            schema: object(with(word_filters(), output(".csv、.md、.txt（Anki）、.json")), &[]),
            effect: Effect::Changes,
            online: false,
            run: |a| {
                let (list, out): (_, Output) = (Library::open(), args(a.clone())?);
                let words = list.words(&args(a)?)?;
                out.write(words.len(), |f| Ok(export::words(&words, f)))
            },
        },
        Tool {
            name: "look_up",
            about: "结合所在句子查一个词的意思（查过的直接用缓存，否则请求模型）。这一页还没翻译时会先翻译。",
            schema: object(
                json!({"document": text(document), "page": page(), "text": text("要查的英文，或译文里的中文"), "save": flag("顺便加入生词本（收词典原形），默认否")}),
                &["document", "page", "text"],
            ),
            effect: Effect::Adds,
            online: true,
            run: look_up,
        },
        Tool {
            name: "list_annotations",
            about: "列出高亮和批注：原文、译文、批注文字、页码、颜色。",
            schema: object(note_filters(), &[]),
            effect: Effect::Reads,
            online: false,
            run: |a| {
                let list = Library::open();
                let list = list.notes(&args(a)?)?;
                let brief = |a: &&Annotation| json!({"id": a.id, "document": a.source.title, "path": a.source.path, "page": a.page, "quote": a.quote, "translation": a.translation, "note": a.note, "color": a.color, "created": a.created});
                Ok(json!({"count": list.len(), "annotations": list.iter().map(brief).collect::<Vec<_>>()}))
            },
        },
        Tool {
            name: "annotate",
            about: "在 PDF 上加一处高亮，可以附批注。按引用的文字定位，不改动 PDF 文件本身。",
            schema: object(
                json!({"document": text(document), "page": page(), "quote": text("要高亮的原文，照抄；也可以是译文里的一段"), "note": text("批注"), "color": color()}),
                &["document", "page", "quote"],
            ),
            effect: Effect::Adds,
            online: false,
            run: annotate,
        },
        Tool {
            name: "edit_annotations",
            about: "批量修改批注文字或颜色。",
            schema: object(json!({"annotations": {"type": "array", "items": edit, "description": "要修改的批注"}}), &["annotations"]),
            effect: Effect::Changes,
            online: false,
            run: edit_annotations,
        },
        Tool {
            name: "remove_annotations",
            about: "删除高亮和批注。",
            schema: object(json!({"ids": texts("批注的 id")}), &["ids"]),
            effect: Effect::Changes,
            online: false,
            run: remove_annotations,
        },
        Tool {
            name: "export_annotations",
            about: "导出高亮和批注，按文档和页码排好。",
            schema: object(with(note_filters(), output(".md、.csv、.json")), &[]),
            effect: Effect::Changes,
            online: false,
            run: |a| {
                let (list, out): (_, Output) = (Library::open(), args(a.clone())?);
                let notes = list.notes(&args(a)?)?;
                out.write(notes.len(), |f| export::notes(&notes, f))
            },
        },
        Tool {
            name: "open_document",
            about: "在阅读器窗口里打开 PDF，可以指定页码。",
            schema: object(json!({"document": text(document), "page": page()}), &["document"]),
            effect: Effect::Reads,
            online: false,
            run: |a| {
                #[derive(Deserialize)]
                struct Args {
                    document: String,
                    page: Option<usize>,
                }
                let a: Args = args(a)?;
                let path = Library::open().locate(&a.document)?;
                app::open(&path, a.page)?;
                Ok(json!({"opened": path, "page": a.page}))
            },
        },
    ]
}

fn args<T: DeserializeOwned>(a: Value) -> Result<T, String> {
    serde_json::from_value(a).map_err(|e| format!("参数不对：{e}"))
}

fn disk(e: std::io::Error) -> String {
    format!("保存失败：{e}")
}

#[derive(Deserialize)]
struct Filter {
    document: Option<String>,
    tag: Option<String>,
    query: Option<String>,
    color: Option<Color>,
    since: Option<String>,
}

impl Filter {
    fn recent(&self, created: &str) -> bool {
        self.since.as_ref().is_none_or(|s| created >= s.as_str())
    }
    fn mentions(&self, texts: &[&str]) -> bool {
        self.query.as_ref().is_none_or(|q| texts.iter().any(|t| t.to_lowercase().contains(&q.trim().to_lowercase())))
    }
}

#[derive(Deserialize)]
struct Output {
    path: Option<PathBuf>,
    format: Option<String>,
    #[serde(default)]
    overwrite: bool,
}

impl Output {
    fn write(self, count: usize, text: impl FnOnce(Format) -> Result<String, String>) -> Result<Value, String> {
        let named = self.format.as_deref().map(|f| Format::parse(f).ok_or_else(|| format!("不认识的格式：{f}"))).transpose()?;
        let Some(path) = self.path else {
            return Ok(json!({"count": count, "content": text(named.unwrap_or(Format::Markdown))?}));
        };
        let format = named.or_else(|| Format::of(&path)).ok_or("看不出格式：文件名要以 .csv、.md、.txt 或 .json 结尾，或者给出 format")?;
        let path = export::write(&path, &text(format)?, self.overwrite)?;
        Ok(json!({"count": count, "path": path}))
    }
}

struct Library {
    book: Notebook,
    recent: Vec<PathBuf>,
}

impl Library {
    fn open() -> Library {
        Library { book: Notebook::open(), recent: Config::load().recent }
    }

    /// 由路径或标题找到文件。
    fn locate(&self, name: &str) -> Result<PathBuf, String> {
        let path = PathBuf::from(name.trim().trim_matches('"'));
        if path.is_file() {
            return std::path::absolute(&path).map_err(|e| e.to_string());
        }
        let mut found = self.known();
        found.retain(|s| s.hash == name || matches(s, name));
        found.dedup_by(|a, b| a.path == b.path);
        match found.as_slice() {
            [] => Err(format!("找不到 {name}：给出 PDF 的完整路径，或用 list_documents 看打开过哪些")),
            [s] if s.path.is_file() => Ok(s.path.clone()),
            [s] => Err(format!("文件不在了：{}", s.path.display())),
            many => Err(format!("有多份符合，请给完整路径：{}", many.iter().map(|s| s.path.display().to_string()).collect::<Vec<_>>().join("、"))),
        }
    }

    /// 见过的文件，最近打开的在前。最近列表里没有哈希，算起来要读整个文件，只在比对时才算。
    fn known(&self) -> Vec<Source> {
        let mut out: Vec<Source> = self.recent.iter().map(|p| Source::new(p, "")).collect();
        let noted = self.book.notes.rows().iter().map(|a| &a.source).chain(self.book.words.rows().iter().flat_map(|w| w.examples.iter().filter_map(|e| e.source.as_ref())));
        for s in noted {
            match out.iter_mut().find(|o| o.path == s.path || o.hash == s.hash) {
                Some(o) => o.hash = s.hash.clone(),
                None => out.push(s.clone()),
            }
        }
        out
    }

    /// 筛选条件里的文件：写的是路径就按内容比，写的是标题就按标题比。
    fn belongs(&self, name: Option<&str>) -> Result<impl Fn(&Source) -> bool + use<>, String> {
        let wanted = match name {
            None => None,
            Some(n) if Path::new(n).is_file() => Some((file_hash(&std::fs::read(n).map_err(|e| format!("读不了 {n}：{e}"))?), String::new())),
            Some(n) => Some((n.to_string(), n.to_string())),
        };
        Ok(move |s: &Source| wanted.as_ref().is_none_or(|(hash, title)| s.hash == *hash || (!title.is_empty() && matches(s, title))))
    }

    fn words(&self, f: &Filter) -> Result<Vec<&Word>, String> {
        let here = self.belongs(f.document.as_deref())?;
        let keep = |w: &&Word| {
            let examples = || w.examples.iter().flat_map(|e| [e.sentence.as_str(), &e.translation, &e.context]);
            f.recent(&w.created)
                && (f.document.is_none() || w.examples.iter().filter_map(|e| e.source.as_ref()).any(&here))
                && f.tag.as_ref().is_none_or(|t| w.tags.iter().any(|x| x.eq_ignore_ascii_case(t)))
                && f.mentions(&[w.word.as_str(), &w.meaning, &w.note].into_iter().chain(examples()).collect::<Vec<_>>())
        };
        Ok(self.book.words.rows().iter().filter(keep).collect())
    }

    fn notes(&self, f: &Filter) -> Result<Vec<&Annotation>, String> {
        let here = self.belongs(f.document.as_deref())?;
        let keep = |a: &&Annotation| f.recent(&a.created) && here(&a.source) && f.color.is_none_or(|c| c == a.color) && f.mentions(&[&a.quote, &a.translation, &a.note]);
        Ok(self.book.notes.rows().iter().filter(keep).collect())
    }
}

fn matches(s: &Source, name: &str) -> bool {
    s.title.to_lowercase().contains(&name.trim().to_lowercase())
}

/// 打开文件；`online` 为假时不给接口地址，只会用到缓存里的译文。
fn session(path: &Path, online: bool) -> Result<Session, String> {
    let mut provider = Provider { ..Config::load().provider };
    if !online {
        provider.base_url.clear();
    }
    Session::open(path, None, &config::cache_dir(), provider).map_err(|e| format!("打不开 {}：{e}", path.display()))
}

fn index(page: usize, count: usize) -> Result<usize, String> {
    page.checked_sub(1).filter(|p| *p < count).ok_or_else(|| format!("没有第 {page} 页，共 {count} 页"))
}

fn documents(_: Value) -> Result<Value, String> {
    let (list, papers, metas) = (Library::open(), Papers::open().list(), Metas::open());
    let rows = list.known().into_iter().map(|s| {
        let mine = |x: &Source| !s.hash.is_empty() && x.hash == s.hash;
        let notes = list.book.notes.rows().iter().filter(|a| mine(&a.source)).count();
        let words = list.book.words.rows().iter().filter(|w| w.examples.iter().filter_map(|e| e.source.as_ref()).any(mine)).count();
        // 最近列表里只有路径，哈希从打开过的论文里找。
        let hash = if s.hash.is_empty() { papers.iter().find(|p| p.path == s.path).map_or("", |p| &p.hash) } else { &s.hash };
        let mut out = json!({"title": s.title, "path": s.path, "exists": s.path.is_file(), "annotations": notes, "words": words});
        if let Some(m) = metas.get(hash).filter(|m| m.state != State::Unknown) {
            out["paper"] = json!({"title": m.title, "authors": m.authors, "venue": m.venue, "year": m.year, "volume": m.volume, "issue": m.issue, "pages": m.pages, "doi": m.doi, "arxiv": m.arxiv, "confirmed": m.state != State::Pending});
        }
        out
    });
    Ok(json!({"documents": rows.collect::<Vec<_>>()}))
}

fn read(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        document: String,
        pages: Option<String>,
        #[serde(default)]
        translate: bool,
    }
    let a: Args = args(a)?;
    let path = Library::open().locate(&a.document)?;
    let s = session(&path, a.translate)?;
    let count = s.left().page_count();
    let spec = a.pages.unwrap_or_else(|| "1".into());
    let (from, to) = spec.split_once('-').unwrap_or((&spec, &spec));
    let number = |t: &str| t.trim().parse::<usize>().map_err(|_| format!("页码写作 3 或 1-5，不是 {spec}"));
    let (from, to) = (index(number(from)?, count)?, number(to)?.min(count));
    if to <= from {
        return Err(format!("页码范围不对：{spec}"));
    }
    if to - from > PAGES {
        return Err(format!("一次最多读 {PAGES} 页，请分几次"));
    }
    let pages: Vec<usize> = (from..to).collect();
    s.want(pages.clone(), true);
    s.wait(&pages);
    let rows = pages.iter().map(|&n| {
        let status = match s.status(n) {
            Some(Status::Done) => "已翻译".into(),
            Some(Status::Empty { scan: true }) => "扫描页，没有认出文字；没装识别模型的，在窗口的「设置 → 系统与浏览器」里下载后再试".into(),
            Some(Status::Empty { scan: false }) => "没有需要翻译的正文".into(),
            Some(Status::Failed(f)) if a.translate => format!("翻译没有完成：{f}"),
            _ if s.page(n).is_some() => "只翻译了一部分".into(),
            _ => "还没有译文".to_string(),
        };
        let mut out = json!({"page": n + 1, "status": status});
        match s.cut(n).filter(|p| !p.units.is_empty()) {
            Some(p) => {
                let done = s.page(n).map(|x| x.1);
                let units = p.units.iter().enumerate().map(|(i, u)| {
                    let block = done.as_ref().and_then(|c| c.blocks.iter().find(|b| b.unit == i));
                    let sentences: Vec<Value> = match block {
                        Some(b) => b
                            .targets
                            .iter()
                            .map(|t| {
                                let source: Vec<&str> = t.from.iter().filter_map(|&k| u.sentences.get(k)).map(|x| x.text.as_str()).collect();
                                json!([p.readable(u, &source.join(" ")), p.readable(u, &t.text)])
                            })
                            .collect(),
                        None => u.sentences.iter().map(|x| json!([p.readable(u, &x.text)])).collect(),
                    };
                    json!({"kind": format!("{:?}", u.kind).to_lowercase(), "sentences": sentences})
                });
                out["paragraphs"] = units.collect();
            }
            None => out["text"] = json!(s.left().text_page(n).map(|t| t.text()).unwrap_or_default()),
        }
        out
    });
    Ok(json!({"path": path, "page_count": count, "sentence_format": "[原文, 译文]，没有译文时只有原文", "pages": rows.collect::<Vec<_>>()}))
}

fn save_words(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        words: Vec<Patch>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Patch {
        word: String,
        rename: Option<String>,
        phonetic: Option<String>,
        class: Option<String>,
        meaning: Option<String>,
        note: Option<String>,
        tags: Option<Vec<String>>,
        example: Option<Sample>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Sample {
        sentence: String,
        #[serde(default)]
        translation: String,
        #[serde(default)]
        context: String,
        document: Option<String>,
        page: Option<usize>,
    }
    let a: Args = args(a)?;
    let mut list = Library::open();
    if let Some(p) = a.words.iter().find(|p| key(&p.word).is_empty() || p.rename.as_ref().is_some_and(|r| key(r).is_empty())) {
        return Err(format!("单词不能为空：{:?}", p.word));
    }
    let (mut added, mut changed) = (Vec::new(), Vec::new());
    for p in a.words {
        let old = list.book.words.get(&key(&p.word)).cloned();
        let new = old.is_none();
        let mut w = old.unwrap_or_else(|| Word { word: p.word.trim().into(), created: now(), ..Default::default() });
        for (slot, value) in [(&mut w.phonetic, p.phonetic), (&mut w.class, p.class), (&mut w.meaning, p.meaning), (&mut w.note, p.note)] {
            if let Some(v) = value {
                *slot = v;
            }
        }
        if let Some(tags) = p.tags {
            w.tags = tags;
        }
        if let Some(e) = p.example {
            let source = match e.document {
                Some(d) => {
                    let path = list.locate(&d)?;
                    Some(Source::new(&path, &file_hash(&std::fs::read(&path).map_err(|e| e.to_string())?)))
                }
                None => None,
            };
            if !w.examples.iter().any(|x| x.sentence == e.sentence) {
                w.examples.push(Example { sentence: e.sentence, translation: e.translation, context: e.context, source, page: e.page });
            }
        }
        w.updated = now();
        let before = w.id();
        if let Some(r) = p.rename {
            w.word = r.trim().into();
            if w.id() != before && list.book.words.get(&w.id()).is_some() {
                return Err(format!("生词本里已经有 {}，没有把 {} 改成它", w.word, p.word));
            }
        }
        (if new { &mut added } else { &mut changed }).push(w.word.clone());
        let id = w.id();
        // 先写新的再删旧的：中途断电最多多一条，不会丢。
        list.book.words.put(w).map_err(disk)?;
        if id != before {
            list.book.words.remove(&before).map_err(disk)?;
        }
    }
    app::reload();
    Ok(json!({"added": added, "changed": changed, "total": list.book.words.rows().len()}))
}

fn remove_words(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        words: Vec<String>,
    }
    let a: Args = args(a)?;
    let mut words = Notebook::open().words;
    let (removed, missing) = remove(a.words, |w| words.remove(&key(w)))?;
    Ok(json!({"removed": removed, "not_found": missing}))
}

fn remove_annotations(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        ids: Vec<String>,
    }
    let a: Args = args(a)?;
    let mut notes = Notebook::open().notes;
    let (removed, missing) = remove(a.ids, |id| notes.remove(id))?;
    Ok(json!({"removed": removed, "not_found": missing}))
}

fn remove(ids: Vec<String>, mut f: impl FnMut(&str) -> std::io::Result<bool>) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut removed, mut missing) = (Vec::new(), Vec::new());
    for id in ids {
        (if f(&id).map_err(disk)? { &mut removed } else { &mut missing }).push(id);
    }
    app::reload();
    Ok((removed, missing))
}

fn look_up(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        document: String,
        page: usize,
        text: String,
        #[serde(default)]
        save: bool,
    }
    let a: Args = args(a)?;
    let path = Library::open().locate(&a.document)?;
    let s = session(&path, true)?;
    let n = index(a.page, s.left().page_count())?;
    s.want(vec![n], true);
    s.wait(&[n]);
    let Some((p, c)) = s.page(n) else {
        return Err(match s.status(n) {
            Some(Status::Failed(f)) => f.to_string(),
            _ => format!("第 {} 页没有可以翻译的正文", a.page),
        });
    };
    let (spot, left) = align::mention(&p, &c, &a.text).ok_or_else(|| format!("第 {} 页的正文里没有 {}", a.page, a.text))?;
    let card = s.lookup(n, spot, &a.text, left).map_err(|e| e.to_string())?;
    let (sentence, translation) = align::plain(&p, &c, spot);
    let example = Example { sentence, translation, source: Some(Source::new(&path, s.hash())), page: Some(a.page), ..Default::default() };
    let word = Word::looked_up(&a.text, left, &card, example);
    let out = json!({"word": word, "saved": a.save});
    if a.save {
        Notebook::open().collect(word).map_err(disk)?;
        app::reload();
    }
    Ok(out)
}

fn annotate(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        document: String,
        page: usize,
        quote: String,
        #[serde(default)]
        note: String,
        #[serde(default)]
        color: Color,
    }
    let a: Args = args(a)?;
    let path = Library::open().locate(&a.document)?;
    let s = session(&path, false)?;
    let n = index(a.page, s.left().page_count())?;
    s.want(vec![n], true);
    s.wait(&[n]);
    let tp = s.left().text_page(n).map_err(|e| e.to_string())?;
    let done = s.page(n);
    let (rects, quote, translation) = match (align::quoted(&tp, &a.quote), &done) {
        (Some(r), done) => {
            let rects = tp.range_rects(r.clone());
            let target = done.as_ref().map(|(p, c)| align::spots(p, c, &rects).into_iter().map(|x| align::plain(p, c, x).1).collect::<String>());
            (rects, align::flowing(&tp.text_range(r)), target.unwrap_or_default())
        }
        (None, Some((p, c))) => {
            let (spot, _) = align::mention(p, c, &a.quote).ok_or_else(|| absent(a.page))?;
            let (source, target) = align::plain(p, c, spot);
            (align::source_rects(p, c, spot), source, target)
        }
        (None, None) => return Err(absent(a.page)),
    };
    let row = Annotation { note: a.note, ..Annotation::new(Source::new(&path, s.hash()), a.page, rects, quote, translation, a.color) };
    let out = json!({"id": row.id, "page": row.page, "quote": row.quote, "translation": row.translation, "note": row.note, "color": row.color});
    Notebook::open().notes.put(row).map_err(disk)?;
    app::reload();
    Ok(out)
}

fn absent(page: usize) -> String {
    format!("第 {page} 页没有找到这段文字；可以先用 read_pages 看这一页，再照抄其中的一段")
}

fn edit_annotations(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        annotations: Vec<Patch>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Patch {
        id: String,
        note: Option<String>,
        color: Option<Color>,
    }
    let a: Args = args(a)?;
    let mut notes = Notebook::open().notes;
    let (mut changed, mut missing) = (Vec::new(), Vec::new());
    for p in a.annotations {
        let Some(old) = notes.get(&p.id).cloned() else {
            missing.push(p.id);
            continue;
        };
        let row = Annotation { note: p.note.unwrap_or(old.note), color: p.color.unwrap_or(old.color), updated: now(), ..old };
        notes.put(row).map_err(disk)?;
        changed.push(p.id);
    }
    app::reload();
    Ok(json!({"changed": changed, "not_found": missing}))
}
