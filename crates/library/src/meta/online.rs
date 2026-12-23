//! 向登记机构查一个编号。
//!
//! 统一问 doi.org，由它转给 Crossref、DataCite（arXiv 在这里）或中信所，答复是同一种 CSL JSON。
//! 发出去的只有编号本身。

use super::{Id, Meta, han};
use serde_json::Value;
use std::fmt;
use std::sync::Mutex;
use std::time::Duration;

const LIMIT: u64 = 4 << 20;

#[derive(Debug)]
pub enum Miss {
    /// 没有这个编号。
    Unknown,
    /// 登记机构不提供数据，只有网页（知网）。
    Unsupported,
    /// 这次没查成，以后可能行。
    Offline(String),
}

impl fmt::Display for Miss {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Miss::Unknown => write!(f, "没有登记过这个编号，请检查有没有抄错"),
            Miss::Unsupported => write!(f, "这个编号的登记机构不提供数据（知网登记的多是这样），请手动填写"),
            Miss::Offline(e) => write!(f, "没有查成，请稍后再试：{e}"),
        }
    }
}

pub fn fetch(id: &Id) -> Result<Meta, Miss> {
    // 一次只查一个：同时打开很多篇时，请求太密会被限流。
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    // 不限定 https：中信所的数据只在 http 上。发出的只有编号，答复要和首页核对后才用。
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).max_redirects(5).user_agent(crate::brand::NAME).build().into();
    let doi = match id {
        Id::Doi(d) => d.clone(),
        Id::Arxiv(a) => format!("10.48550/arXiv.{a}"),
    };
    let ask = agent.get(format!("https://doi.org/{}", encode(&doi))).header("Accept", "application/vnd.citationstyles.csl+json").call();
    let mut res = ask.map_err(|e| match e {
        // 刚贴出来的 arXiv 论文要过一阵才登记，以后再查。
        ureq::Error::StatusCode(404) if matches!(id, Id::Arxiv(_)) => Miss::Offline("arXiv 还没有登记这个编号".into()),
        ureq::Error::StatusCode(404) => Miss::Unknown,
        ureq::Error::StatusCode(406) => Miss::Unsupported,
        ureq::Error::StatusCode(429) => Miss::Offline("查询太频繁".into()),
        e => Miss::Offline(e.to_string()),
    })?;
    let text = res.body_mut().with_config().limit(LIMIT).read_to_string().map_err(|e| Miss::Offline(e.to_string()))?;
    let json: Value = serde_json::from_str(&text).map_err(|_| Miss::Unsupported)?;
    Some(read(&json)).filter(|m| !m.title.is_empty()).ok_or(Miss::Unsupported)
}

fn encode(doi: &str) -> String {
    doi.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/:;()".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn read(v: &Value) -> Meta {
    // 有的登记机构给字符串，有的给数组。
    let text = |v: &Value| plain(v.as_str().or_else(|| v[0].as_str()).unwrap_or_default());
    let number = |v: &Value| v.as_str().map(plain).or_else(|| v.as_i64().map(|n| n.to_string())).unwrap_or_default();
    let venue = Some(text(&v["container-title"])).filter(|t| !t.is_empty()).unwrap_or_else(|| text(&v["publisher"]));
    Meta {
        kind: if venue == "arXiv" { "preprint".into() } else { text(&v["type"]) },
        title: text(&v["title"]),
        authors: v["author"].as_array().into_iter().flatten().flat_map(author).collect(),
        venue,
        year: number(&v["issued"]["date-parts"][0][0]),
        volume: number(&v["volume"]),
        issue: number(&v["issue"]),
        pages: Some(number(&v["page"])).filter(|p| !p.is_empty()).unwrap_or_else(|| number(&v["article-number"])).replace(['–', '−'], "-"),
        ..Default::default()
    }
}

fn author(a: &Value) -> Vec<String> {
    let part = |k: &str| plain(a[k].as_str().unwrap_or_default());
    match (part("family"), part("given")) {
        (f, g) if f.is_empty() && g.is_empty() => [part("literal"), part("name")].into_iter().find(|n| !n.is_empty()).into_iter().collect(),
        // 中信所把几个人写在一个 given 里。
        (f, g) if f.is_empty() => g.split([',', '，', ';', '；', '、']).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect(),
        (f, g) if g.is_empty() => vec![f],
        (f, g) if han(&f) => vec![f + &g],
        (f, g) => vec![format!("{f}, {g}")],
    }
}

/// 标题里可能有 `<i>`、`&amp;` 这样的标记。
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    // 只去掉像标签的，`p < 0.05` 留着。
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tag = rest[at + 1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic());
        match rest[at..].find('>').filter(|_| tag) {
            Some(end) => rest = &rest[at + end + 1..],
            None => {
                out.push('<');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    for (from, to) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&apos;", "'"), ("&amp;", "&")] {
        out = out.replace(from, to);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
