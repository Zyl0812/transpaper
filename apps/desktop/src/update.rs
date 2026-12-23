//! 作者、项目主页和检查更新：问一下 GitHub 上最新的发布版本。只在用户点按钮时联网，不自动下载。

use std::time::Duration;
use transpaper_library::brand;

pub const AUTHOR: &str = "Zyl0812";
pub const AUTHOR_PAGE: &str = "https://github.com/Zyl0812";
/// GitHub 上的仓库和主页。
pub const REPO: &str = "Zyl0812/transpaper";
pub const HOME: &str = "https://github.com/Zyl0812/transpaper";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// 有新版时返回它的版本号，已经是最新时返回 `None`。阻塞，放在后台线程调用。
pub fn check() -> Result<Option<String>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().https_only(true).timeout_global(Some(Duration::from_secs(15))).user_agent(brand::NAME).build().into();
    let url = format!("https://api.github.com/repos/{}/releases/latest", REPO);
    let mut res = agent.get(&url).header("Accept", "application/vnd.github+json").call().map_err(|e| match e {
        ureq::Error::StatusCode(403 | 429) => "GitHub 暂时限制了查询次数，请过一会儿再试".to_string(),
        ureq::Error::StatusCode(code) => format!("GitHub 返回 {code}，请稍后再试"),
        e => format!("连不上 GitHub：{e}"),
    })?;
    let text = res.body_mut().read_to_string().map_err(|e| format!("读取失败：{e}"))?;
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let latest = json["tag_name"].as_str().map(|t| t.trim_start_matches('v')).filter(|t| parts(t).is_some()).ok_or("没有找到发布版本")?;
    Ok((parts(latest) > parts(CURRENT)).then(|| latest.to_string()))
}

/// 某个版本的发布页，里面有说明和安装程序。
pub fn page(version: &str) -> String {
    format!("{}/releases/tag/v{version}", HOME)
}

/// `0.1.10` 比 `0.1.9` 新，所以按数字比。
fn parts(version: &str) -> Option<[u32; 3]> {
    let mut n = version.split('.').map(|p| p.parse().ok());
    let out = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(out)
}
