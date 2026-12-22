//! 双击 PDF 就用本软件打开。
//!
//! Windows 不许程序自己改默认应用，只能登记成候选，再请用户在系统设置里选。只写当前用户的注册表，
//! 而且只在用户点了按钮之后才写。

use transpaper_library::brand;

/// 系统设置里本软件的那一页。
pub fn settings_page() -> String {
    format!("ms-settings:defaultapps?registeredAppUser={}", brand::NAME)
}

/// PDF 文件在注册表里的类型名。
#[cfg(windows)]
fn kind() -> String {
    format!("{}.pdf", brand::ID)
}

/// 现在双击 PDF 是不是用本软件打开。
#[cfg(windows)]
pub fn is_default() -> bool {
    let root = r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.pdf";
    // Windows 11 24H2 起记在 UserChoiceLatest，之前在 UserChoice。
    let chosen = [r"UserChoiceLatest\ProgId", "UserChoice"].iter().find_map(|k| read(&format!(r"{root}\{k}"), "ProgId"));
    chosen.is_some_and(|c| c == kind())
}

/// 登记到“打开方式”和系统设置的“默认应用”。程序挪了位置，再登记一次即可。
#[cfg(windows)]
pub fn register() -> Result<(), String> {
    use crate::link::set;
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (kind, exe) = (kind(), exe.display());
    let class = format!(r"Software\Classes\{kind}");
    set(&class, None, "PDF 文档")?;
    set(&format!(r"{class}\DefaultIcon"), None, &format!("\"{exe}\",0"))?;
    set(&format!(r"{class}\shell\open\command"), None, &format!("\"{exe}\" \"%1\""))?;
    set(r"Software\Classes\.pdf\OpenWithProgids", Some(&kind), "")?;
    let about = format!(r"Software\{}\Capabilities", brand::ID);
    set(&about, Some("ApplicationName"), brand::NAME)?;
    set(&about, Some("ApplicationDescription"), "双栏对照阅读英文 PDF")?;
    set(&format!(r"{about}\FileAssociations"), Some(".pdf"), &kind)?;
    set(r"Software\RegisteredApplications", Some(brand::NAME), &about)?;
    // SAFETY: 只是通知资源管理器关联变了，不带指针。
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    Ok(())
}

#[cfg(windows)]
fn read(key: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide(name));
    let mut text = [0u16; 256];
    let mut size = std::mem::size_of_val(&text) as u32;
    // SAFETY: 名字都以 0 结尾；`size` 是缓冲区的字节数，返回后是实际写入的字节数。
    let code = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut size) };
    (code == 0).then(|| String::from_utf16_lossy(&text[..size as usize / 2]).trim_end_matches('\0').to_string())
}

#[cfg(not(windows))]
pub fn is_default() -> bool {
    false
}

#[cfg(not(windows))]
pub fn register() -> Result<(), String> {
    Err("只支持 Windows".into())
}
