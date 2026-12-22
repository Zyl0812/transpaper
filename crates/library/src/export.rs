//! 导出成别的软件能直接用的文件：表格（CSV）、笔记（Markdown）、背单词（Anki 的制表符文本）、JSON。

use crate::notebook::{Annotation, Example, Word};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Csv,
    Markdown,
    Anki,
    Json,
}

impl Format {
    pub fn parse(name: &str) -> Option<Format> {
        Some(match name.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "csv" => Format::Csv,
            "md" | "markdown" => Format::Markdown,
            "txt" | "tsv" | "anki" => Format::Anki,
            "json" => Format::Json,
            _ => return None,
        })
    }
    pub fn of(path: &Path) -> Option<Format> {
        Self::parse(&path.extension()?.to_string_lossy())
    }
    pub fn extension(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Markdown => "md",
            Format::Anki => "txt",
            Format::Json => "json",
        }
    }
}

/// 表格的一行。句子来自 PDF，以 `=`、`+` 等开头时 Excel 会当公式执行，前面加撇号拦住。
fn csv(cells: &[&str]) -> String {
    let cell = |c: &&str| {
        let guard = if c.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
        format!("\"{guard}{}\"", c.replace('"', "\"\""))
    };
    cells.iter().map(cell).collect::<Vec<_>>().join(",") + "\r\n"
}

/// Excel 靠这个标记认出 UTF-8，否则中文是乱码。
const BOM: &str = "\u{feff}";

fn from(e: &Example) -> String {
    let title = e.source.as_ref().map_or("", |s| s.title.as_str());
    match (title, e.page) {
        ("", None) => String::new(),
        ("", Some(p)) => format!("第 {p} 页"),
        (t, None) => t.into(),
        (t, Some(p)) => format!("{t} 第 {p} 页"),
    }
}

pub fn words(list: &[&Word], format: Format) -> String {
    match format {
        Format::Json => serde_json::to_string_pretty(list).unwrap_or_default(),
        Format::Csv => {
            let head = csv(&["单词", "音标", "词性", "释义", "语境", "例句", "例句译文", "出处", "标签", "备注", "加入时间"]);
            let rows = list.iter().map(|w| {
                let each = |f: &dyn Fn(&Example) -> String| w.examples.iter().map(f).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
                csv(&[
                    &w.word,
                    &w.phonetic,
                    &w.class,
                    &w.meaning,
                    &each(&|e| e.context.clone()),
                    &each(&|e| e.sentence.clone()),
                    &each(&|e| e.translation.clone()),
                    &each(&from),
                    &w.tags.join("、"),
                    &w.note,
                    w.created.get(..10).unwrap_or(""),
                ])
            });
            BOM.to_string() + &head + &rows.collect::<String>()
        }
        Format::Markdown => {
            let mut out = format!("# 生词本\n\n共 {} 个词。\n", list.len());
            for w in list {
                out += &format!("\n## {}\n\n", line(&w.word));
                let sound = [w.phonetic.as_str(), w.class.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
                let tags = w.tags.iter().map(|t| format!("#{}", t.replace(' ', "-"))).collect::<Vec<_>>().join(" ");
                for part in [&sound, &w.meaning, &w.note, &tags].into_iter().filter(|s| !s.is_empty()) {
                    out += &format!("{}\n\n", line(part));
                }
                for e in &w.examples {
                    let from = from(e);
                    let from = if from.is_empty() { from } else { format!("—— {from}") };
                    out += &quote(&[&e.sentence, &e.translation, &e.context, &from]);
                    out.push('\n');
                }
            }
            out
        }
        Format::Anki => {
            // 开头三行是 Anki 认的文件头，导入时不用再选分隔符和标签列。
            let mut out = String::from("#separator:tab\n#html:true\n#tags column:3\n");
            for w in list {
                let html = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace(['\t', '\n', '\r'], " ");
                let mut back = vec![[&w.phonetic, &w.class].into_iter().filter(|s| !s.is_empty()).map(|s| html(s)).collect::<Vec<_>>().join(" "), html(&w.meaning), html(&w.note)];
                for e in &w.examples {
                    back.push([html(&e.sentence), html(&e.translation), html(&e.context), html(&from(e))].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("<br>"));
                }
                back.retain(|s| !s.is_empty());
                let tags = w.tags.iter().map(|t| html(t).replace(' ', "_")).collect::<Vec<_>>().join(" ");
                out += &format!("{}\t{}\t{tags}\n", html(&w.word), back.join("<br><br>"));
            }
            out
        }
    }
}

/// 批注按文档、页码、页内先后排好再写。
pub fn notes(list: &[&Annotation], format: Format) -> Result<String, String> {
    let mut list = list.to_vec();
    list.sort_by(|a, b| (&a.source.title, &a.source.hash, a.page).cmp(&(&b.source.title, &b.source.hash, b.page)).then_with(|| place(a, b)));
    Ok(match format {
        Format::Anki => return Err("批注可以导出为 .md、.csv 或 .json".into()),
        Format::Json => serde_json::to_string_pretty(&list).unwrap_or_default(),
        Format::Csv => {
            let head = csv(&["文档", "页码", "原文", "译文", "批注", "颜色", "时间"]);
            let rows = list.iter().map(|a| csv(&[&a.source.title, &a.page.to_string(), &a.quote, &a.translation, &a.note, a.color.name(), a.created.get(..10).unwrap_or("")]));
            BOM.to_string() + &head + &rows.collect::<String>()
        }
        Format::Markdown => {
            let mut out = String::from("# 批注\n");
            let mut last = "";
            for a in &list {
                if a.source.hash != last {
                    out += &format!("\n## {}\n", line(&a.source.title));
                    last = &a.source.hash;
                }
                out += &format!("\n**第 {} 页**（{}）\n\n", a.page, a.color.name());
                out += &quote(&[&a.quote, &a.translation]);
                if !a.note.is_empty() {
                    out += &format!("\n{}\n", a.note.trim());
                }
            }
            out
        }
    })
}

/// 同一页里的先后：先比上下，同一行再比左右。
pub fn place(a: &Annotation, b: &Annotation) -> std::cmp::Ordering {
    let at = |x: &Annotation| x.rects.first().map_or((0.0, 0.0), |r| (r.y0, r.x0));
    let (a, b) = (at(a), at(b));
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
}

/// 引用块，空的部分略去。
fn quote(parts: &[&str]) -> String {
    let parts: Vec<String> = parts.iter().filter(|s| !s.is_empty()).map(|s| format!("> {}\n", line(s))).collect();
    parts.join(">\n")
}

fn line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 写文件，返回绝对路径。默认不覆盖已有的文件。
pub fn write(path: &Path, text: &str, overwrite: bool) -> Result<PathBuf, String> {
    use std::io::Write;
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
    }
    let mut open = std::fs::OpenOptions::new();
    open.write(true);
    let file = if overwrite { open.create(true).truncate(true).open(&path) } else { open.create_new(true).open(&path) };
    file.and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("文件已存在，没有覆盖：{}", path.display()),
        _ => format!("写不了 {}：{e}", path.display()),
    })?;
    Ok(path)
}
