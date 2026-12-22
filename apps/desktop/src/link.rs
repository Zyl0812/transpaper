//! 浏览器唤起：`transpaper://open?url=https%3A%2F%2F…`，下载后打开。
//!
//! 任何网页都能发起这个链接，所以这里只认 `open`、只下载 https、限制大小，并且确认内容真是 PDF。

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;
use transpaper_library::{brand, config};

const LIMIT: u64 = 200 << 20;

/// 从深链接里取出要下载的地址；不合规的返回 `None`。
pub fn parse(link: &str) -> Option<String> {
    let rest = link.strip_prefix(brand::ID)?.strip_prefix("://")?;
    let query = rest.strip_prefix("open?").or_else(|| rest.strip_prefix("open/?"))?;
    let url = decode(query.split('&').find_map(|p| p.strip_prefix("url="))?)?;
    (url.starts_with("https://") && !url.chars().any(char::is_control)).then_some(url)
}

fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// 下载到缓存目录，返回文件路径。同一地址下载过就直接用。
pub fn fetch(url: &str) -> Result<PathBuf, String> {
    let dir = config::cache_dir().join("downloads");
    // 文件名就是标签页标题，区分不同地址的哈希放在目录名里。
    let dir = dir.join(&transpaper_engine::cache::file_hash(url.as_bytes())[..12]);
    let path = dir.join(format!("{}.pdf", stem(url)));
    if path.is_file() {
        return Ok(path);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().https_only(true).timeout_global(Some(Duration::from_secs(120))).build().into();
    let mut res = agent.get(url).header("Accept", "application/pdf").call().map_err(|e| format!("下载失败：{e}"))?;
    let mut bytes = Vec::new();
    res.body_mut().as_reader().take(LIMIT + 1).read_to_end(&mut bytes).map_err(|e| format!("下载失败：{e}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("文件超过 200 MB，请先在浏览器里下载".into());
    }
    if !bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
        return Err("这个地址返回的不是 PDF，可能需要登录；请在浏览器里下载后打开".into());
    }
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let part = path.with_extension("part");
        std::fs::write(&part, &bytes)?;
        std::fs::rename(&part, &path)
    };
    write().map_err(|e| format!("保存失败：{e}"))?;
    Ok(path)
}

/// 地址最后一段作文件名，只留安全字符。
fn stem(url: &str) -> String {
    let last = url.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let last = last.strip_suffix(".pdf").unwrap_or(last);
    let safe: String = last.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).take(60).collect();
    let safe = safe.trim_matches('.');
    if safe.is_empty() { "paper".into() } else { safe.into() }
}

#[cfg(windows)]
const KEY: &str = r"Software\Classes\";

/// 在当前用户的注册表里登记协议；不需要管理员权限。
#[cfg(windows)]
pub fn register() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = format!("{KEY}{}", brand::ID);
    set(&root, None, &format!("URL:{}", brand::NAME))?;
    set(&root, Some("URL Protocol"), "")?;
    // `--` 之后才是参数，链接里的内容不会被当成选项。
    set(&format!(r"{root}\shell\open\command"), None, &format!("\"{}\" -- \"%1\"", exe.display()))
}

/// 写当前用户注册表里的一个字符串值；`name` 为空是默认值。
#[cfg(windows)]
pub fn set(key: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name, value) = (wide(key), name.map(wide), wide(value));
    // SAFETY: 三个缓冲区都以 0 结尾，且在调用期间有效；长度按字节给出。
    let code = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32)
    };
    if code == 0 { Ok(()) } else { Err(format!("写注册表失败（错误 {code}）")) }
}

#[cfg(not(windows))]
pub fn register() -> Result<(), String> {
    Err("只支持 Windows".into())
}
