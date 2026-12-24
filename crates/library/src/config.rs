//! 设置、最近打开，存在 `%APPDATA%/<ID>/config.json`；译文缓存在 `%LOCALAPPDATA%/<ID>/cache`。
//!
//! API 密钥用 Windows DPAPI 按当前用户加密后再写盘，拷走配置文件的人解不开。

use crate::brand;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use transpaper_engine::provider::Provider;

const RECENT: usize = 20;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub provider: Provider,
    /// DPAPI 加密后的密钥，十六进制。
    sealed_key: String,
    pub recent: Vec<PathBuf>,
    /// 标签放在左侧栏；关着时在标题栏横排。
    pub side_tabs: bool,
    /// 侧栏收成一列小方标。
    pub side_folded: bool,
    /// 侧栏收起时，指针停上去就浮出来；关着时只能点按钮展开。
    pub side_hover: bool,
    /// 打开英文 PDF 时自动双栏翻译；关着时只显示原文。
    pub auto_translate: bool,
    /// 双栏对照时原文在上、译文在下，适合竖屏；关着时左右排。
    pub stacked: bool,
    /// 悬停句子的底色（0xRRGGBB，白纸上看到的颜色）；没选过用默认的。
    pub sentence_color: Option<u32>,
    /// 悬停句子时不加底色。
    pub plain_hover: bool,
    /// 文献信息只从 PDF 里认，不联网核对编号。
    pub local_meta: bool,
}

fn dir(var: &str) -> PathBuf {
    // 验证时用 TRANSPAPER_HOME 指到临时目录，不碰真实配置。
    std::env::var_os("TRANSPAPER_HOME").or_else(|| std::env::var_os(var)).map_or_else(std::env::temp_dir, PathBuf::from).join(brand::ID)
}

/// 批注和生词本。
pub fn data_dir() -> PathBuf {
    dir("APPDATA")
}

pub fn cache_dir() -> PathBuf {
    transpaper_engine::session::cache_root(dir("LOCALAPPDATA"))
}

fn file() -> PathBuf {
    data_dir().join("config.json")
}

impl Config {
    pub fn load() -> Config {
        let mut c: Config = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        c.provider.api_key = open(&c.sealed_key).unwrap_or_default();
        c
    }

    pub fn save(&mut self) {
        self.sealed_key = if self.provider.api_key.is_empty() { String::new() } else { seal(&self.provider.api_key).unwrap_or_default() };
        let path = file();
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
            // 先写临时文件再替换：中途断电不会留下半个配置。
            let part = path.with_extension("part");
            std::fs::write(&part, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(&part, &path)
        };
        if let Err(e) = write() {
            tracing::warn!("保存设置失败 {}：{e}", path.display());
        }
    }

    pub fn opened(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(RECENT);
        self.save();
    }

    pub fn forget(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.save();
    }
}

#[cfg(windows)]
fn crypt(input: &[u8], protect: bool) -> Option<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    let data = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: `data` 在调用期间有效且只读；`out` 由系统分配，复制后用 LocalFree 释放。
    unsafe {
        let ok = if protect {
            CryptProtectData(&data, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&data, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(bytes)
    }
}

/// 首版只做 Windows；别的系统上不落盘，每次启动重新输入。
#[cfg(not(windows))]
fn crypt(_: &[u8], _: bool) -> Option<Vec<u8>> {
    None
}

fn seal(key: &str) -> Option<String> {
    Some(crypt(key.as_bytes(), true)?.iter().map(|b| format!("{b:02x}")).collect())
}

fn open(sealed: &str) -> Option<String> {
    let bytes: Vec<u8> = (0..sealed.len() / 2).map(|i| u8::from_str_radix(sealed.get(i * 2..i * 2 + 2)?, 16).ok()).collect::<Option<_>>()?;
    if bytes.is_empty() {
        return None;
    }
    String::from_utf8(crypt(&bytes, false)?).ok()
}
